//! Single-use ESP plan. The trusted operator writes block zero once. The
//! loader consumes block one before handoff. Block two closes the attempt.
use crate::envelope::{admit, hash, BLOCK, LIMIT};
use alloc::vec::Vec;

pub const SIZE: usize = 3 * BLOCK;
pub type Record = [u8; SIZE];
pub type Sector = [u8; BLOCK];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Stable,
    Trial,
    Confirmed,
    Fallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Record,
    Image,
    Publish,
    Authority,
}

fn number(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().unwrap())
}

pub fn prepare(token: u64, images: [(u64, &[u8]); 2]) -> Result<Record, Error> {
    let mut record = [0; SIZE];
    record[..8].copy_from_slice(b"GENOSPL1");
    record[8..16].copy_from_slice(&token.to_le_bytes());
    for ((release, bytes), field) in images.into_iter().zip(record[16..112].chunks_exact_mut(48)) {
        admit(bytes, release).ok_or(Error::Image)?;
        field[..8].copy_from_slice(&release.to_le_bytes());
        field[8..16].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
        field[16..].copy_from_slice(&hash(bytes));
    }
    let checksum = hash(&record[..480]);
    record[480..BLOCK].copy_from_slice(&checksum);
    Plan::parse(&record)?;
    Ok(record)
}

struct Plan<'a>(&'a Record);

impl<'a> Plan<'a> {
    fn parse(record: &'a Record) -> Result<Self, Error> {
        if &record[..8] != b"GENOSPL1"
            || matches!(number(&record[8..]), 0 | u64::MAX)
            || number(&record[16..]) == 0
            || number(&record[16..]) >= number(&record[64..])
            || record[112..480].iter().any(|&v| v != 0)
            || hash(&record[..480]) != record[480..BLOCK]
        {
            return Err(Error::Record);
        }
        for offset in [24, 72] {
            let len = number(&record[offset..]);
            if !(BLOCK as u64..=LIMIT as u64).contains(&len) || !len.is_multiple_of(BLOCK as u64) {
                return Err(Error::Record);
            }
        }
        Ok(Self(record))
    }

    fn event(&self, tag: u8) -> Sector {
        let mut sector = [tag; BLOCK];
        sector[1..33].copy_from_slice(&self.0[480..BLOCK]);
        sector
    }

    fn image(&self, trial: bool, bytes: Vec<u8>) -> Result<Vec<u8>, Error> {
        let field = if trial {
            &self.0[64..112]
        } else {
            &self.0[16..64]
        };
        if bytes.len() as u64 != number(&field[8..]) || hash(&bytes) != field[16..] {
            return Err(Error::Image);
        }
        admit(&bytes, number(field)).ok_or(Error::Image)?;
        Ok(bytes)
    }
}

const ATTEMPT: u8 = 1;
const HEALTHY: u8 = 2;
const RECOVER: u8 = 3;
const EMPTY: Sector = [0; BLOCK];

/// Absolute offsets are byte positions in the existing fixed-size file.
pub trait Journal {
    fn seek(&mut self, offset: u64) -> Result<(), Error>;
    fn write_sector(&mut self, sector: &Sector) -> Result<(), Error>;
    fn sync(&mut self) -> Result<(), Error>;
    fn read_sector(&mut self, sector: &mut Sector) -> Result<usize, Error>;
}

pub fn publish(file: &mut impl Journal, index: usize, event: &Sector) -> Result<(), Error> {
    if !matches!(index, 1 | 2) {
        return Err(Error::Publish);
    }
    let offset = (index * BLOCK) as u64;
    file.seek(offset)?;
    file.write_sector(event)?;
    file.sync()?;
    file.seek(offset)?;
    let mut check = EMPTY;
    if file.read_sector(&mut check)? != BLOCK || &check != event {
        return Err(Error::Publish);
    }
    Ok(())
}

/// The writer must flush and verify the complete sector before returning.
/// Any ambiguous event consumes trial authority. Never guess a damaged plan.
pub fn select(
    record: &Record,
    mut read: impl FnMut(bool) -> Option<Vec<u8>>,
    mut publish: impl FnMut(usize, &Sector) -> Result<(), Error>,
) -> Result<(Choice, Vec<u8>), Error> {
    let plan = Plan::parse(record)?;
    let attempt = &record[BLOCK..2 * BLOCK];
    let outcome = &record[2 * BLOCK..];
    let mut load = |trial| plan.image(trial, read(trial).ok_or(Error::Image)?);
    if outcome == plan.event(HEALTHY) && attempt == plan.event(ATTEMPT) {
        return Ok((Choice::Confirmed, load(true)?));
    }
    if outcome != EMPTY {
        return Ok((Choice::Stable, load(false)?));
    }
    if attempt == EMPTY {
        if let Ok(bytes) = load(true) {
            publish(1, &plan.event(ATTEMPT))?;
            return Ok((Choice::Trial, bytes));
        }
    }
    let bytes = load(false)?;
    publish(2, &plan.event(RECOVER))?;
    Ok((Choice::Fallback, bytes))
}

/// Only the offline owner can request a decision. Match the exact plan
/// reconstructed from the locked store, including both image identities.
pub fn decision(record: &Record, expected: &Record, health: Option<u64>) -> Result<Sector, Error> {
    let plan = Plan::parse(record)?;
    if record[..BLOCK] != expected[..BLOCK] || record[2 * BLOCK..] != EMPTY {
        return Err(Error::Authority);
    }
    match health {
        Some(token)
            if token == number(&record[8..]) && record[BLOCK..2 * BLOCK] == plan.event(ATTEMPT) =>
        {
            Ok(plan.event(HEALTHY))
        }
        None => Ok(plan.event(RECOVER)),
        _ => Err(Error::Authority),
    }
}

#[cfg(test)]
mod tests;
