use genos_parser_stress::{exercise, TARGETS};

#[test]
fn every_registered_target_handles_empty_and_exhausted_input() {
    for target in TARGETS {
        exercise(target, &[]);
        exercise(target, &vec![0xff; 65_536]);
    }
}
