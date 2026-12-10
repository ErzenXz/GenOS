//! Deterministic host stress harness against the production kernel library.
//! This is bounded mutation testing, not a coverage-guided fuzzer or safety proof.
use genos_parser_stress::{exercise, TARGETS};
use std::{env, fs, path::PathBuf, process};

const DEFAULT_SEED: u64 = 0x0047_454e_4f53;
const MAX_INPUT: usize = 65_536;

struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 {
        // SplitMix64 has a defined wrapping sequence, including when seeded zero.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }
    fn index(&mut self, len: usize) -> usize {
        (self.next() % len as u64) as usize
    }
}

fn run_case(target: &str, bytes: &[u8], description: &str, expected: Option<bool>) {
    let result = std::panic::catch_unwind(|| {
        let accepted = exercise(target, bytes);
        if let Some(expected) = expected {
            assert_eq!(accepted, expected, "corpus acceptance changed");
        }
    });
    if result.is_err() {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/failures");
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = directory.join(format!("parser-{target}-{}-{timestamp}.bin", process::id()));
        if let Err(error) = fs::create_dir_all(&directory).and_then(|()| fs::write(&path, bytes)) {
            eprintln!("Could not retain failure input: {error}");
        }
        eprintln!(
            "FAILED {description}; target={target}; input_len={}",
            bytes.len()
        );
        let expectation = expected
            .map(|value| {
                if value {
                    " --expect accept"
                } else {
                    " --expect reject"
                }
            })
            .unwrap_or("");
        let command = format!("cargo run --manifest-path tools/parser-stress/Cargo.toml --release --offline -- --target {target} --input {}{expectation}", path.display());
        let _ = fs::write(
            path.with_extension("txt"),
            format!("{description}\n{command}\n"),
        );
        eprintln!("Replay: {command}");
        process::exit(1);
    }
}

fn mutate(random: &mut Random, original: &[u8]) -> Vec<u8> {
    let mut bytes = original.to_vec();
    match random.index(7) {
        0 => bytes.truncate(random.index(bytes.len() + 1)),
        1 => {
            let length = random.index(2049);
            bytes.resize(length, 0);
            for byte in &mut bytes {
                *byte = random.next() as u8;
            }
        }
        2 => {
            if !bytes.is_empty() {
                let index = random.index(bytes.len());
                bytes[index] ^= 1 << random.index(8);
            }
        }
        3 => {
            if !bytes.is_empty() {
                let start = random.index(bytes.len());
                let end = (start + random.index(16) + 1).min(bytes.len());
                bytes[start..end].fill(if random.next() & 1 == 0 { 0 } else { 255 });
            }
        }
        4 => {
            for _ in 0..random.index(8) + 1 {
                let index = random.index(bytes.len() + 1);
                bytes.insert(index, random.next() as u8);
            }
        }
        5 => {
            for _ in 0..random.index(8) + 1 {
                if !bytes.is_empty() {
                    let index = random.index(bytes.len());
                    bytes[index] = random.next() as u8;
                }
            }
        }
        _ => bytes.resize(
            [
                0, 1, 7, 8, 19, 20, 33, 34, 53, 54, 63, 64, 119, 120, 128, 1518, 1519, MAX_INPUT,
            ][random.index(18)],
            255,
        ),
    }
    bytes
}

fn number(value: &str) -> Result<u64, String> {
    if let Some(hex) = value.strip_prefix("0x") {
        u64::from_str_radix(hex, 16)
    } else {
        value.parse()
    }
    .map_err(|_| format!("invalid unsigned number: {value}"))
}

fn main() {
    if let Err(error) = run() {
        eprintln!("parser-stress: {error}");
        process::exit(2);
    }
}

fn run() -> Result<(), String> {
    let mut seed = DEFAULT_SEED;
    let mut iterations = 25_000u64;
    let mut target = "all".to_owned();
    let mut input = None;
    let mut expected = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--help" {
            println!(
                "parser-stress [--seed N|0xHEX] [--iterations N] [--target {}] [--input RAW_FILE] [--expect accept|reject]",
                TARGETS.join("|")
            );
            return Ok(());
        }
        let value = args
            .next()
            .ok_or_else(|| format!("missing value for {arg}"))?;
        match arg.as_str() {
            "--seed" => seed = number(&value)?,
            "--iterations" => iterations = number(&value)?,
            "--target" => target = value,
            "--input" => input = Some(PathBuf::from(value)),
            "--expect" => {
                expected = Some(match value.as_str() {
                    "accept" => true,
                    "reject" => false,
                    _ => return Err("--expect must be accept or reject".into()),
                })
            }
            _ => return Err(format!("unknown argument: {arg}")),
        }
    }
    if target != "all"
        && !TARGETS.contains(&target.as_str())
        && !matches!(target.as_str(), "partition" | "snapshot")
    {
        return Err(format!("unknown target: {target}"));
    }
    if iterations > 10_000_000 {
        return Err("--iterations must be at most 10000000".into());
    }
    if expected.is_some()
        && (input.is_none()
            || target == "all"
            || matches!(
                target.as_str(),
                "socket" | "descriptors" | "handles" | "syscalls"
            ))
    {
        return Err("--expect requires --input and a parser target".into());
    }
    if let Some(input) = input {
        let metadata = fs::metadata(&input).map_err(|error| error.to_string())?;
        if metadata.len() > MAX_INPUT as u64 {
            return Err("replay input exceeds 65536 bytes".into());
        }
        let bytes = fs::read(&input).map_err(|error| error.to_string())?;
        run_case(&target, &bytes, "replay input", expected);
        println!("PASS replay target={target} bytes={}", bytes.len());
        return Ok(());
    }
    let corpus: &[(&str, &str, bool, &[u8])] = &[
        (
            "dhcp-valid",
            "dhcp",
            true,
            include_bytes!("../corpus/dhcp-valid.bin"),
        ),
        (
            "dhcp-missing-end",
            "dhcp",
            false,
            include_bytes!("../corpus/dhcp-missing-end.bin"),
        ),
        (
            "dhcp-duplicate-type",
            "dhcp",
            false,
            include_bytes!("../corpus/dhcp-duplicate-type.bin"),
        ),
        (
            "dhcp-router-tail",
            "dhcp",
            false,
            include_bytes!("../corpus/dhcp-router-tail.bin"),
        ),
        (
            "dhcp-bad-hardware",
            "dhcp",
            false,
            include_bytes!("../corpus/dhcp-bad-hardware.bin"),
        ),
        (
            "native-elf-valid",
            "native-elf",
            true,
            include_bytes!("../corpus/native-elf-valid.bin"),
        ),
        (
            "native-elf-late-wx",
            "native-elf",
            false,
            include_bytes!("../corpus/native-elf-late-wx.bin"),
        ),
        (
            "elf-valid",
            "elf",
            true,
            include_bytes!("../corpus/elf-valid.bin"),
        ),
        (
            "elf-overflow",
            "elf",
            false,
            include_bytes!("../corpus/elf-overflow.bin"),
        ),
        (
            "elf-truncated",
            "elf",
            false,
            include_bytes!("../corpus/elf-truncated.bin"),
        ),
        (
            "ipv4-udp-valid",
            "ipv4",
            true,
            include_bytes!("../corpus/ipv4-udp-valid.bin"),
        ),
        (
            "ipv4-fragment",
            "ipv4",
            false,
            include_bytes!("../corpus/ipv4-fragment.bin"),
        ),
        (
            "ipv6-udp-valid",
            "ipv6",
            true,
            include_bytes!("../corpus/ipv6-udp-valid.bin"),
        ),
        (
            "ipv6-options-truncated",
            "ipv6",
            false,
            include_bytes!("../corpus/ipv6-options-truncated.bin"),
        ),
        (
            "udp-valid",
            "udp",
            true,
            include_bytes!("../corpus/udp-valid.bin"),
        ),
        (
            "tcp-syn-valid",
            "tcp",
            true,
            include_bytes!("../corpus/tcp-syn-valid.bin"),
        ),
        (
            "tcp-offset-invalid",
            "tcp",
            false,
            include_bytes!("../corpus/tcp-offset-invalid.bin"),
        ),
        (
            "socket-zero-slot",
            "socket",
            true,
            include_bytes!("../corpus/socket-zero-slot.bin"),
        ),
        (
            "socket-lifecycle",
            "socket",
            true,
            include_bytes!("../corpus/socket-lifecycle.bin"),
        ),
        (
            "arp-valid",
            "arp",
            true,
            include_bytes!("../corpus/arp-valid.bin"),
        ),
        (
            "arp-wrong-operation",
            "arp",
            false,
            include_bytes!("../corpus/arp-wrong-operation.bin"),
        ),
        (
            "boot-map-empty",
            "boot-map",
            false,
            include_bytes!("../corpus/boot-map-empty.bin"),
        ),
        (
            "boot-map-valid",
            "boot-map",
            true,
            include_bytes!("../corpus/boot-map-valid.bin"),
        ),
        (
            "descriptors-empty",
            "descriptors",
            true,
            include_bytes!("../corpus/descriptors-empty.bin"),
        ),
        (
            "descriptors-one",
            "descriptors",
            true,
            include_bytes!("../corpus/descriptors-one.bin"),
        ),
        (
            "dns-a-valid",
            "dns",
            true,
            include_bytes!("../corpus/dns-a-valid.bin"),
        ),
        (
            "dns-aaaa-valid",
            "dns",
            true,
            include_bytes!("../corpus/dns-aaaa-valid.bin"),
        ),
        (
            "dns-payload-exhaustion",
            "dns",
            false,
            include_bytes!("../corpus/dns-payload-exhaustion.bin"),
        ),
        (
            "dns-pointer-cycle",
            "dns",
            false,
            include_bytes!("../corpus/dns-pointer-cycle.bin"),
        ),
        (
            "dns-record-exhaustion",
            "dns",
            false,
            include_bytes!("../corpus/dns-record-exhaustion.bin"),
        ),
        (
            "dns-trailing-record",
            "dns",
            false,
            include_bytes!("../corpus/dns-trailing-record.bin"),
        ),
        (
            "handles-sequence",
            "handles",
            true,
            include_bytes!("../corpus/handles-sequence.bin"),
        ),
        (
            "icmp-bad-checksum",
            "icmp",
            false,
            include_bytes!("../corpus/icmp-bad-checksum.bin"),
        ),
        (
            "icmp-bad-code",
            "icmp",
            false,
            include_bytes!("../corpus/icmp-bad-code.bin"),
        ),
        (
            "icmp-valid",
            "icmp",
            true,
            include_bytes!("../corpus/icmp-valid.bin"),
        ),
        (
            "partitions-bad-signature",
            "partitions",
            false,
            include_bytes!("../corpus/partitions-bad-signature.bin"),
        ),
        (
            "partitions-overflow",
            "partitions",
            false,
            include_bytes!("../corpus/partitions-overflow.bin"),
        ),
        (
            "partitions-read-only",
            "partitions",
            true,
            include_bytes!("../corpus/partitions-read-only.bin"),
        ),
        (
            "partitions-too-small",
            "partitions",
            false,
            include_bytes!("../corpus/partitions-too-small.bin"),
        ),
        (
            "partitions-valid",
            "partitions",
            true,
            include_bytes!("../corpus/partitions-valid.bin"),
        ),
        (
            "paths-reject",
            "paths",
            true,
            include_bytes!("../corpus/paths-reject.bin"),
        ),
        (
            "paths-user",
            "paths",
            true,
            include_bytes!("../corpus/paths-user.bin"),
        ),
        (
            "snapshots-directory-payload",
            "snapshots",
            false,
            include_bytes!("../corpus/snapshots-directory-payload.bin"),
        ),
        (
            "snapshots-duplicate",
            "snapshots",
            false,
            include_bytes!("../corpus/snapshots-duplicate.bin"),
        ),
        (
            "snapshots-missing-parent",
            "snapshots",
            false,
            include_bytes!("../corpus/snapshots-missing-parent.bin"),
        ),
        (
            "snapshots-outside-user",
            "snapshots",
            false,
            include_bytes!("../corpus/snapshots-outside-user.bin"),
        ),
        (
            "snapshots-partial-entry",
            "snapshots",
            false,
            include_bytes!("../corpus/snapshots-partial-entry.bin"),
        ),
        (
            "snapshots-valid",
            "snapshots",
            true,
            include_bytes!("../corpus/snapshots-valid.bin"),
        ),
        (
            "syscalls-sequence",
            "syscalls",
            true,
            include_bytes!("../corpus/syscalls-sequence.bin"),
        ),
        (
            "tcp-option-zero-length",
            "tcp",
            false,
            include_bytes!("../corpus/tcp-option-zero-length.bin"),
        ),
        (
            "tcp-eol-nonzero-padding",
            "tcp",
            false,
            include_bytes!("../corpus/tcp-eol-nonzero-padding.bin"),
        ),
        (
            "tcp-unknown-option-valid",
            "tcp",
            true,
            include_bytes!("../corpus/tcp-unknown-option-valid.bin"),
        ),
        (
            "tcp-mss-unaligned-valid",
            "tcp",
            true,
            include_bytes!("../corpus/tcp-mss-unaligned-valid.bin"),
        ),
        (
            "partition-valid",
            "partitions",
            true,
            include_bytes!("../corpus/partition-valid.bin"),
        ),
        (
            "partition-overflow",
            "partitions",
            false,
            include_bytes!("../corpus/partition-overflow.bin"),
        ),
        (
            "partition-short",
            "partitions",
            false,
            include_bytes!("../corpus/partition-short.bin"),
        ),
        (
            "snapshot-valid",
            "snapshot",
            true,
            include_bytes!("../corpus/snapshot-valid.bin"),
        ),
        (
            "snapshot-checksum",
            "snapshot",
            false,
            include_bytes!("../corpus/snapshot-checksum.bin"),
        ),
        (
            "snapshot-path",
            "snapshot",
            false,
            include_bytes!("../corpus/snapshot-path.bin"),
        ),
        (
            "dhcp-valid-upstream",
            "dhcp",
            true,
            include_bytes!("../corpus/dhcp-valid-upstream.bin"),
        ),
        (
            "dhcp-truncated-option",
            "dhcp",
            false,
            include_bytes!("../corpus/dhcp-truncated-option.bin"),
        ),
        (
            "dns-valid",
            "dns",
            true,
            include_bytes!("../corpus/dns-valid.bin"),
        ),
        (
            "dns-truncated",
            "dns",
            false,
            include_bytes!("../corpus/dns-truncated.bin"),
        ),
        (
            "syscalls-sequence-upstream",
            "syscalls",
            true,
            include_bytes!("../corpus/syscalls-sequence-upstream.bin"),
        ),
        (
            "endpoints-sequence",
            "endpoints",
            true,
            include_bytes!("../corpus/endpoints-sequence.bin"),
        ),
        (
            "dns-error",
            "dns",
            false,
            include_bytes!("../corpus/dns-error.bin"),
        ),
        (
            "dns-truncated-flag",
            "dns",
            false,
            include_bytes!("../corpus/dns-truncated-flag.bin"),
        ),
        (
            "dns-forward-pointer",
            "dns",
            false,
            include_bytes!("../corpus/dns-forward-pointer.bin"),
        ),
        (
            "dns-self-pointer",
            "dns",
            false,
            include_bytes!("../corpus/dns-self-pointer.bin"),
        ),
        (
            "dns-wrong-question",
            "dns",
            false,
            include_bytes!("../corpus/dns-wrong-question.bin"),
        ),
    ];
    let mut truncations = 0;
    for (name, corpus_target, expected, bytes) in corpus {
        run_case(corpus_target, bytes, name, Some(*expected));
        // Every prefix is exercised, including headers cut on every byte boundary.
        for length in 0..bytes.len() {
            run_case(corpus_target, &bytes[..length], name, None);
            truncations += 1;
        }
    }
    let mut random = Random(seed);
    for iteration in 0..iterations {
        let (_, _, _, original) = corpus[random.index(corpus.len())];
        let bytes = mutate(&mut random, original);
        run_case(
            &target,
            &bytes,
            &format!("seed={seed:#x} iteration={iteration}"),
            None,
        );
    }
    println!("PASS parser stress: seed={seed:#x} target={target} corpus={} truncations={truncations} mutations={iterations}", corpus.len());
    Ok(())
}
