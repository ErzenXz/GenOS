//! Optional, operator-prepared files on the loader's own ESP.
use alloc::vec::Vec;
use bootloader::{
    envelope::{self, BLOCK},
    selection::{self, Choice, Error, Record, Sector},
};
use uefi::{
    cstr16,
    proto::media::{
        file::{File, FileAttribute, FileMode, RegularFile},
        fs::SimpleFileSystem,
    },
    Status,
};

fn bounded(file: &mut RegularFile, limit: usize) -> Option<Vec<u8>> {
    file.set_position(RegularFile::END_OF_FILE).ok()?;
    let len = usize::try_from(file.get_position().ok()?).ok()?;
    if len == 0 || len > limit || !len.is_multiple_of(BLOCK) {
        return None;
    }
    file.set_position(0).ok()?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).ok()?;
    bytes.resize(len, 0);
    (file.read(&mut bytes).ok()? == len).then_some(bytes)
}

struct Journal(RegularFile);

impl selection::Journal for Journal {
    fn seek(&mut self, offset: u64) -> Result<(), Error> {
        self.0.set_position(offset).map_err(|_| Error::Publish)
    }

    fn write_sector(&mut self, sector: &Sector) -> Result<(), Error> {
        self.0.write(sector).map_err(|_| Error::Publish)
    }

    fn sync(&mut self) -> Result<(), Error> {
        self.0.flush().map_err(|_| Error::Publish)
    }

    fn read_sector(&mut self, sector: &mut Sector) -> Result<usize, Error> {
        self.0.read(sector).map_err(|_| Error::Publish)
    }
}

type Payload = (Vec<u8>, Vec<u8>);

pub fn load(fs: &mut SimpleFileSystem) -> Result<Option<Payload>, Status> {
    let mut root = fs.open_volume().map_err(|e| e.status())?;
    let path = cstr16!("\\EFI\\GENOS\\SELECT.BIN");
    let handle = match root.open(path, FileMode::Read, FileAttribute::empty()) {
        Err(e) if e.status() == Status::NOT_FOUND => return Ok(None),
        Err(e) => return Err(e.status()),
        Ok(handle) => handle,
    };
    let mut file = handle.into_regular_file().ok_or(Status::LOAD_ERROR)?;
    let record: Record = bounded(&mut file, selection::SIZE)
        .and_then(|b| b.try_into().ok())
        .ok_or(Status::LOAD_ERROR)?;
    drop(file);
    let (choice, bytes) = selection::select(
        &record,
        |trial| {
            let slot = if trial {
                cstr16!("\\EFI\\GENOS\\TRIAL.IMG")
            } else {
                cstr16!("\\EFI\\GENOS\\STABLE.IMG")
            };
            let mut file = root
                .open(slot, FileMode::Read, FileAttribute::empty())
                .ok()?
                .into_regular_file()?;
            bounded(&mut file, envelope::LIMIT)
        },
        |index, sector| {
            let mut dir = fs.open_volume().map_err(|_| Error::Publish)?;
            let file = dir
                .open(path, FileMode::ReadWrite, FileAttribute::empty())
                .map_err(|_| Error::Publish)?
                .into_regular_file()
                .ok_or(Error::Publish)?;
            selection::publish(&mut Journal(file), index, sector)
        },
    )
    .map_err(|_| Status::LOAD_ERROR)?;
    let release = u64::from_le_bytes(bytes[16..24].try_into().unwrap());
    let (kernel, initrd) = envelope::admit(&bytes, release).ok_or(Status::LOAD_ERROR)?;
    let mut archive = Vec::new();
    archive
        .try_reserve_exact(initrd.len())
        .map_err(|_| Status::OUT_OF_RESOURCES)?;
    archive.extend_from_slice(initrd);
    let len = kernel.len();
    let mut bytes = bytes;
    bytes.copy_within(BLOCK..BLOCK + len, 0);
    bytes.truncate(len);
    super::serial_record(match choice {
        Choice::Stable => b"GENOS_AB_STABLE\r\n",
        Choice::Fallback => b"GENOS_AB_FALLBACK\r\n",
        Choice::Trial => b"GENOS_AB_TRIAL\r\n",
        Choice::Confirmed => b"GENOS_AB_CONFIRMED\r\n",
    });
    Ok(Some((bytes, archive)))
}
