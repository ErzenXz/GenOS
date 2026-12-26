use super::*;
use crate::{envelope::pack, kernel_elf::tests::valid};

fn bundle(release: u64) -> Vec<u8> {
    pack(
        &valid(),
        b"GRD1\x02\0\0\0\x08\0\x04\0\0\0INIT.ELF\x7fELF\x09\0\x04\0\0\0SHELL.ELF\x7fELF",
        release,
    )
    .unwrap()
}
fn pending(token: u64) -> Result<Record, Error> {
    prepare(token, [(1, &bundle(1)), (2, &bundle(2))])
}
fn boot(record: &mut Record) -> Result<Choice, Error> {
    let before = *record;
    select(
        &before,
        |trial| Some(bundle(if trial { 2 } else { 1 })),
        |index, sector| {
            record[index * BLOCK..(index + 1) * BLOCK].copy_from_slice(sector);
            Ok(())
        },
    )
    .map(|(choice, _)| choice)
}

#[test]
fn exact_health_or_single_attempt_then_fallback() {
    let expected = pending(7).unwrap();
    assert!(decision(&expected, &expected, Some(7)).is_err());
    let mut record = expected;
    assert_eq!(boot(&mut record), Ok(Choice::Trial));
    assert!(decision(&record, &expected, Some(6)).is_err());
    assert!(decision(&record, &pending(8).unwrap(), None).is_err());
    let mut healthy = record;
    let event = decision(&healthy, &expected, Some(7)).unwrap();
    healthy[2 * BLOCK..].copy_from_slice(&event);
    assert_eq!(boot(&mut healthy), Ok(Choice::Confirmed));
    assert!(decision(&healthy, &expected, Some(7)).is_err());
    assert!(decision(&healthy, &expected, None).is_err());
    assert_eq!(boot(&mut record), Ok(Choice::Fallback));
    assert_eq!(boot(&mut record), Ok(Choice::Stable));
    assert!(decision(&record, &expected, Some(7)).is_err());
}

#[test]
fn exhausted_invalid_or_unavailable_never_authorizes_trial() {
    for token in [0, u64::MAX] {
        assert_eq!(pending(token), Err(Error::Record));
    }
    assert!(prepare(1, [(2, &bundle(2)), (1, &bundle(1))]).is_err());
    let mut record = pending(u64::MAX - 1).unwrap();
    for i in [0, 8, 16, 24, 32, 64, 72, 80, 112, 511] {
        let mut bad = record;
        bad[i] ^= 1;
        assert_eq!(
            select(&bad, |_| panic!(), |_, _| panic!()),
            Err(Error::Record)
        );
    }
    assert_eq!(
        select(&record, |_| None, |_, _| panic!()),
        Err(Error::Image)
    );
    let (choice, _) = select(
        &record,
        |_| Some(bundle(1)),
        |index, event| {
            assert_eq!(index, 2);
            assert_eq!(*event, decision(&record, &record, None).unwrap());
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(choice, Choice::Fallback);
    assert_eq!(boot(&mut record), Ok(Choice::Trial));
}

#[test]
fn interruption_never_returns_unpublished_trial_or_partial_health() {
    let pending = pending(9).unwrap();
    let mut attempted = pending;
    boot(&mut attempted).unwrap();
    let health = decision(&attempted, &pending, Some(9)).unwrap();
    let recovery = decision(&attempted, &pending, None).unwrap();
    for n in 0..=BLOCK {
        let mut record = pending;
        let result = select(
            &pending,
            |_| Some(bundle(2)),
            |index, sector| {
                assert_eq!(index, 1);
                record[BLOCK..BLOCK + n].copy_from_slice(&sector[..n]);
                Err(Error::Publish)
            },
        );
        assert_eq!(result, Err(Error::Publish));
        assert_eq!(
            boot(&mut record).unwrap(),
            if n == 0 {
                Choice::Trial
            } else {
                Choice::Fallback
            }
        );
        for event in [health, recovery] {
            let mut record = attempted;
            record[2 * BLOCK..2 * BLOCK + n].copy_from_slice(&event[..n]);
            let choice = boot(&mut record).unwrap();
            assert_eq!(choice == Choice::Confirmed, n == BLOCK && event == health);
            assert_ne!(choice, Choice::Trial);
        }
    }
}
