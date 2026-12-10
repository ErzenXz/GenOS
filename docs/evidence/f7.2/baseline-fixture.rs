
#[cfg(test)]
mod f72_original_counterexample {
    use super::RamFs;
    #[test]
    fn malformed_second_record_must_not_publish_valid_first_record() {
        let mut bytes = b"GRD1".to_vec();
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(b"Ax");
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.push(255); // invalid UTF-8 second name
        // The old API was safe. This allocation remains live and immutable.
        let fs = RamFs::from_initrd(bytes.as_ptr() as u64, bytes.len() as u64);
        assert_eq!(fs.iter().count(), 0, "malformed archive published a valid prefix");
    }
}
