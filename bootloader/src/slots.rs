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

fn publish(file: &mut RegularFile, index: usize, sector: &Sector) -> Option<()> {
    let offset = (index * BLOCK) as u64;
    file.set_position(offset).ok()?;
    file.write(sector).ok()?;
    file.flush().ok()?;
    file.set_position(offset).ok()?;
    let mut check = [0; BLOCK];
    (file.read(&mut check).ok()? == BLOCK && &check == sector).then_some(())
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
            let mut file = dir
                .open(path, FileMode::ReadWrite, FileAttribute::empty())
                .map_err(|_| Error::Publish)?
                .into_regular_file()
                .ok_or(Error::Publish)?;
            publish(&mut file, index, sector).ok_or(Error::Publish)
        },
    )
    .map_err(|_| Status::LOAD_ERROR)?;
    let release = u64::from_le_bytes(bytes[16..24].try_into().unwrap());
    let (kernel, initrd) = envelope::admit(&bytes, release).ok_or(Status::LOAD_ERROR)?;
    super::serial_record(match choice {
        Choice::Stable => b"GENOS_AB_STABLE\r\n",
        Choice::Fallback => b"GENOS_AB_FALLBACK\r\n",
        Choice::Trial => b"GENOS_AB_TRIAL\r\n",
        Choice::Confirmed => b"GENOS_AB_CONFIRMED\r\n",
    });
    Ok(Some((kernel.to_vec(), initrd.to_vec())))
}
