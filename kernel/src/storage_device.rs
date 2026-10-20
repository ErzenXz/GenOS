//! Bounded sector callbacks for the candidate growth provider. This does not
//! mount a filesystem, acknowledge a save, or provide process authority.

pub const SECTOR_BYTES: usize = 512;
pub const BLOCK_BYTES: usize = 4096;
pub const SECTORS_PER_BLOCK: u32 = (BLOCK_BYTES / SECTOR_BYTES) as u32;
pub const MAX_OPERATION_COMMANDS: u32 = 131_072;

/// A successful flush makes preceding writes durable under the device profile.
/// An error may occur after an operation took effect, including a partial read.
pub trait SectorIo {
    type Error;

    fn read(&mut self, lba: u32, output: &mut [u8; SECTOR_BYTES]) -> Result<(), Self::Error>;
    fn write(&mut self, lba: u32, data: &[u8; SECTOR_BYTES]) -> Result<(), Self::Error>;
    fn flush(&mut self) -> Result<(), Self::Error>;
}

impl<D: SectorIo + ?Sized> SectorIo for &mut D {
    type Error = D::Error;

    fn read(&mut self, lba: u32, output: &mut [u8; SECTOR_BYTES]) -> Result<(), Self::Error> {
        (**self).read(lba, output)
    }

    fn write(&mut self, lba: u32, data: &[u8; SECTOR_BYTES]) -> Result<(), Self::Error> {
        (**self).write(lba, data)
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        (**self).flush()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CallbackError<E> {
    InvalidRequest,
    ReadOnly,
    BudgetExhausted,
    Quarantined,
    Device(E),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CommandCounts {
    pub reads: u32,
    pub writes: u32,
    pub flushes: u32,
}

impl CommandCounts {
    pub fn total(self) -> u64 {
        u64::from(self.reads) + u64::from(self.writes) + u64::from(self.flushes)
    }
}

/// Exclusive device ownership, geometry and sticky quarantine outlive individual
/// provider calls. Only a fresh adapter may start a recovery attempt. Creation
/// does no I/O; the caller must independently discover/validate the partition.
pub struct BlockAdapter<D> {
    device: D,
    start_lba: u32,
    blocks: u32,
    read_only: bool,
    quarantined: bool,
}

impl<D: SectorIo> BlockAdapter<D> {
    pub fn new(device: D, start_lba: u32, sectors: u32, read_only: bool) -> Option<Self> {
        if sectors == 0
            || !sectors.is_multiple_of(SECTORS_PER_BLOCK)
            || u64::from(start_lba) + u64::from(sectors) > u64::from(u32::MAX) + 1
        {
            return None;
        }
        Some(Self {
            device,
            start_lba,
            blocks: sectors / SECTORS_PER_BLOCK,
            read_only,
            quarantined: false,
        })
    }

    pub fn blocks(&self) -> u32 {
        self.blocks
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }

    pub fn quarantined(&self) -> bool {
        self.quarantined
    }

    /// One guard spans a complete synchronous provider operation, never one
    /// callback. The budget includes failed attempts and flush commands. A
    /// lower caller budget is allowed; the ADR ceiling cannot be raised here.
    pub fn operation(
        &mut self,
        commands: u32,
    ) -> Result<BlockOperation<'_, D>, CallbackError<D::Error>> {
        if self.quarantined {
            return Err(CallbackError::Quarantined);
        }
        if commands == 0 || commands > MAX_OPERATION_COMMANDS {
            return Err(CallbackError::InvalidRequest);
        }
        Ok(BlockOperation {
            adapter: self,
            limit: commands,
            counts: CommandCounts::default(),
            dirty: false,
        })
    }
}

/// Dropping a guard never commits, flushes, retries or formats. Unsynced writes
/// quarantine the adapter, including unwinding/cancellation after admission.
/// A sync completes only device durability, not filesystem publication.
pub struct BlockOperation<'a, D: SectorIo> {
    adapter: &'a mut BlockAdapter<D>,
    limit: u32,
    counts: CommandCounts,
    dirty: bool,
}

impl<D: SectorIo> BlockOperation<'_, D> {
    pub fn counts(&self) -> CommandCounts {
        self.counts
    }

    fn admit(&mut self, commands: u32) -> Result<(), CallbackError<D::Error>> {
        if self.adapter.quarantined {
            return Err(CallbackError::Quarantined);
        }
        if u64::from(commands) > u64::from(self.limit) - self.counts.total() {
            self.adapter.quarantined = true;
            return Err(CallbackError::BudgetExhausted);
        }
        Ok(())
    }

    fn range(
        &self,
        block: u32,
        offset: u32,
        length: usize,
    ) -> Result<u32, CallbackError<D::Error>> {
        if self.adapter.quarantined {
            return Err(CallbackError::Quarantined);
        }
        if block >= self.adapter.blocks
            || length == 0
            || !length.is_multiple_of(SECTOR_BYTES)
            || !(offset as usize).is_multiple_of(SECTOR_BYTES)
            || (offset as usize)
                .checked_add(length)
                .is_none_or(|end| end > BLOCK_BYTES)
        {
            return Err(CallbackError::InvalidRequest);
        }
        // Constructor and range validation bound even the last sector to u32.
        let lba = u64::from(self.adapter.start_lba)
            + u64::from(block) * u64::from(SECTORS_PER_BLOCK)
            + u64::from(offset) / SECTOR_BYTES as u64;
        Ok(lba as u32)
    }

    fn device_result(
        &mut self,
        result: Result<(), D::Error>,
    ) -> Result<(), CallbackError<D::Error>> {
        result.map_err(|error| {
            self.adapter.quarantined = true;
            CallbackError::Device(error)
        })
    }

    /// A failed sector never publishes its partial bytes. Earlier successful
    /// sectors may have been copied; the caller must discard the failed buffer.
    pub fn read(
        &mut self,
        block: u32,
        offset: u32,
        output: &mut [u8],
    ) -> Result<(), CallbackError<D::Error>> {
        let lba = self.range(block, offset, output.len())?;
        self.admit((output.len() / SECTOR_BYTES) as u32)?;
        let mut sector = [0; SECTOR_BYTES];
        for (index, chunk) in output.chunks_exact_mut(SECTOR_BYTES).enumerate() {
            self.counts.reads += 1;
            let result = self.adapter.device.read(lba + index as u32, &mut sector);
            self.device_result(result)?;
            chunk.copy_from_slice(&sector);
        }
        Ok(())
    }

    pub fn program(
        &mut self,
        block: u32,
        offset: u32,
        data: &[u8],
    ) -> Result<(), CallbackError<D::Error>> {
        let lba = self.range(block, offset, data.len())?;
        if self.adapter.read_only {
            return Err(CallbackError::ReadOnly);
        }
        self.admit((data.len() / SECTOR_BYTES) as u32)?;
        for (index, chunk) in data.chunks_exact(SECTOR_BYTES).enumerate() {
            let sector = chunk.try_into().expect("validated sector chunk");
            self.counts.writes += 1;
            self.dirty = true;
            let result = self.adapter.device.write(lba + index as u32, sector);
            self.device_result(result)?;
        }
        Ok(())
    }

    /// The provider is responsible for proving this is a free block. Erasure
    /// explicitly writes all ones; no discard/TRIM semantics are assumed.
    pub fn erase(&mut self, block: u32) -> Result<(), CallbackError<D::Error>> {
        let lba = self.range(block, 0, BLOCK_BYTES)?;
        if self.adapter.read_only {
            return Err(CallbackError::ReadOnly);
        }
        self.admit(SECTORS_PER_BLOCK)?;
        for index in 0..SECTORS_PER_BLOCK {
            self.counts.writes += 1;
            self.dirty = true;
            let result = self
                .adapter
                .device
                .write(lba + index, &[0xff; SECTOR_BYTES]);
            self.device_result(result)?;
        }
        Ok(())
    }

    pub fn sync(&mut self) -> Result<(), CallbackError<D::Error>> {
        self.admit(u32::from(!self.adapter.read_only))?;
        if !self.adapter.read_only {
            self.counts.flushes += 1;
            let result = self.adapter.device.flush();
            self.device_result(result)?;
        }
        self.dirty = false;
        Ok(())
    }
}

impl<D: SectorIo> Drop for BlockOperation<'_, D> {
    fn drop(&mut self) {
        self.adapter.quarantined |= self.dirty;
    }
}

#[cfg(test)]
#[path = "storage_device_tests.rs"]
mod tests;
