//! Offline handoff to a fresh ESP. Never edit a running guest or reuse a plan.
use super::*;
use bootloader::selection::{self, Record};
use std::io::{Seek, SeekFrom};

struct Export {
    stable: Vec<u8>,
    trial: Vec<u8>,
    record: Record,
}

impl Store {
    fn plan(&self, phase: Phase, token: u64) -> Result<Export> {
        self.ready()?;
        let state = &self.state;
        let candidate = state.candidate.as_ref().ok_or("missing trial")?;
        if state.abi != envelope::ABI || candidate.phase != phase {
            return Err("boot ABI or phase denied".into());
        }
        let image = |img: &Image| self.checked_image(img, &format!("slot{}.img", img.slot));
        let stable = image(&state.stable)?;
        let trial = image(&candidate.image)?;
        let record = selection::prepare(
            token,
            [
                (state.stable.release, &stable),
                (candidate.image.release, &trial),
            ],
        )
        .map_err(|_| "invalid selection plan")?;
        Ok(Export {
            stable,
            trial,
            record,
        })
    }

    pub(super) fn export(&mut self, dest: &Path) -> Result<u64> {
        self.reserve(2)?;
        if dest.try_exists().map_err(error)? {
            return Err("export requires a fresh directory".into());
        }
        let token = self.state.sequence + 1;
        let plan = self.plan(Phase::Pending, token)?;
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let temp = tempfile::Builder::new()
            .prefix(".genos-esp-")
            .tempdir_in(parent)
            .map_err(error)?;
        for (name, bytes) in [("STABLE.IMG", plan.stable), ("TRIAL.IMG", plan.trial)] {
            self.write_export(&temp.path().join(name), &bytes)?;
        }
        // Consume the host attempt before a portable plan can exist. If the
        // export stops here, recover offline instead of cloning this attempt.
        self.boot()?;
        self.write_export(&temp.path().join("SELECT.BIN"), &plan.record)?;
        File::open(temp.path())
            .and_then(|f| f.sync_all())
            .map_err(error)?;
        self.fault.step()?;
        fs::rename(temp.path(), dest).map_err(error)?;
        self.fault.step()?;
        File::open(parent)
            .and_then(|f| f.sync_all())
            .map_err(error)?;
        self.fault.step()?;
        Ok(token)
    }

    fn write_export(&mut self, path: &Path, bytes: &[u8]) -> Result<()> {
        self.fault.step()?;
        let mut file = File::create_new(path).map_err(error)?;
        let (first, last) = bytes.split_at(bytes.len() / 2);
        file.write_all(first).map_err(error)?;
        self.fault.step()?;
        file.write_all(last).map_err(error)?;
        self.fault.step()?;
        file.sync_all().map_err(error)?;
        self.fault.step()?;
        if read(path, IMAGE_LIMIT)? != bytes {
            return Err("export readback failed".into());
        }
        Ok(())
    }

    pub(super) fn decide(&mut self, dir: &Path, health: Option<u64>) -> Result<()> {
        let plan = self.plan(Phase::Attempted, self.state.sequence)?;
        let path = dir.join("SELECT.BIN");
        let mut record: Record = read(&path, selection::SIZE)?
            .try_into()
            .map_err(|_| "invalid selection length")?;
        let event = selection::decision(&record, &plan.record, health)
            .map_err(|_| "stale or unauthorized decision")?;
        let (name, expected) = if health.is_some() {
            ("TRIAL.IMG", plan.trial)
        } else {
            ("STABLE.IMG", plan.stable)
        };
        if read(&dir.join(name), IMAGE_LIMIT)? != expected {
            return Err("ESP image changed".into());
        }
        let offset = envelope::BLOCK * 2;
        record[offset..].copy_from_slice(&event);
        let mut file = OpenOptions::new().write(true).open(&path).map_err(error)?;
        file.seek(SeekFrom::Start(offset as u64)).map_err(error)?;
        self.fault.step()?;
        file.write_all(&event).map_err(error)?;
        self.fault.step()?;
        file.sync_all().map_err(error)?;
        self.fault.step()?;
        if read(&path, selection::SIZE)? != record {
            return Err("ESP decision readback failed".into());
        }
        Ok(())
    }
}
