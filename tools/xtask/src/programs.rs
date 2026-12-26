//! Independently exported and built native utilities installed in the boot image.
use std::{fs, path::Path};

const COMMON: &str = include_str!("../../../userspace/programs/common.rs");
const SOURCES: [(&str, &str, &str); 6] = [
    (
        "head",
        "HEAD.APP",
        include_str!("../../../userspace/programs/head.rs"),
    ),
    (
        "wc",
        "WC.APP",
        include_str!("../../../userspace/programs/wc.rs"),
    ),
    (
        "hex",
        "HEX.APP",
        include_str!("../../../userspace/programs/hex.rs"),
    ),
    (
        "pipe",
        "PIPE.APP",
        include_str!("../../../userspace/programs/pipe.rs"),
    ),
    (
        "dns6",
        "DNS6.APP",
        include_str!("../../../userspace/programs/dns6.rs"),
    ),
    ("tcp-owner", "OWNER.APP", include_str!("tcp_owner_probe.rs")),
];

fn envelope(elf: &[u8], abi: u64) -> Vec<u8> {
    envelope_features(elf, abi, 0)
}

fn envelope_features(elf: &[u8], abi: u64, features: u64) -> Vec<u8> {
    let mut image = Vec::with_capacity(32 + elf.len());
    image.extend_from_slice(b"GAPP0001");
    image.extend_from_slice(&abi.to_le_bytes());
    image.extend_from_slice(&2u64.to_le_bytes());
    image.extend_from_slice(&features.to_le_bytes());
    image.extend_from_slice(elf);
    image
}

/// Older ABI-19 kernels must reject these envelopes before execution.
/// Network declarations also select the kernel's narrow launch profile.
fn features(directory: &str) -> u64 {
    match directory {
        // PIPE entry depends on streams and atomic stdio startup.
        "pipe" => 4 | 32,
        // Connected UDP6 plus the DNS transaction tag: Resolver profile.
        "dns6" => 65536 | 32768,
        // One bounded TCP listener: StreamListener profile.
        "tcp-owner" => 131072,
        _ => 0,
    }
}

fn discard_generated_workspace(destination: &Path) -> Result<(), String> {
    let marker = destination.join(".genos-disposable-sdk-program");
    if destination.symlink_metadata().is_ok() {
        if destination
            .symlink_metadata()
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
            || fs::read_to_string(&marker).ok().as_deref() != Some("GenOS SDK program\n")
        {
            return Err(format!("refusing to replace {}", destination.display()));
        }
        fs::remove_dir_all(destination).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn build() -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let parent = Path::new("build/sdk-programs");
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut images = Vec::new();
    for (directory, name, source) in SOURCES {
        let destination = parent.join(directory);
        // Only reuse an exact generated workspace. Unknown existing directories
        // and symlinks are refused rather than deleting somebody's source tree.
        let source = source.replace("mod common;", &format!("mod common {{\n{COMMON}\n}}"));
        let source = source.replace(
            "mod pipe_io;",
            &format!(
                "mod pipe_io {{\n{}\n}}",
                include_str!("../../../userspace/programs/pipe_io.rs").replacen("//!", "//", 1)
            ),
        );
        let source = source.replace(
            "pub mod dns;",
            &format!(
                "pub mod dns {{\n{}\n}}",
                include_str!("../../../userspace/shell/src/dns.rs")
            ),
        );
        let marker = destination.join(".genos-disposable-sdk-program");
        discard_generated_workspace(&destination)?;
        let built = crate::sdk::build_external_source(&destination, &source);
        fs::write(marker, "GenOS SDK program\n").map_err(|e| e.to_string())?;
        let elf = built?;
        if images.is_empty() {
            images.push(("BADABI.APP", envelope(&elf, 0)));
        }
        // A differently named installed image proves normal-boot dispatch is
        // independent of the shell's built-in/completion table. Reuse WC's
        // real SDK ELF; no extra kernel or shell program selector is added.
        if directory == "wc" {
            images.push(("C2-NAMED.APP", envelope(&elf, 19)));
        }
        images.push((name, envelope_features(&elf, 19, features(directory))));
    }
    images.push(("BADELF.APP", envelope(b"invalid ELF", 19)));
    Ok(images)
}

#[cfg(test)]
#[path = "../../../userspace/programs/common.rs"]
mod common;

#[cfg(test)]
#[path = "../../../userspace/programs/pipe_io.rs"]
mod pipe_io;

#[cfg(test)]
mod tests {
    use super::common::{self, Io, Mode};

    struct File {
        input: Vec<u8>,
        offset: usize,
        output: Vec<Vec<u8>>,
        opens: usize,
        closes: usize,
        fail_open: bool,
        fail_read: bool,
        fail_write: bool,
        fail_close: bool,
        oversize_read: bool,
    }
    impl File {
        fn new(input: &[u8]) -> Self {
            Self {
                input: input.to_vec(),
                offset: 0,
                output: Vec::new(),
                opens: 0,
                closes: 0,
                fail_open: false,
                fail_read: false,
                fail_write: false,
                fail_close: false,
                oversize_read: false,
            }
        }
        fn text(&self) -> String {
            String::from_utf8(self.output.concat()).unwrap()
        }
    }
    impl Io for File {
        fn open(&mut self, _: &[u8]) -> Option<u64> {
            self.opens += 1;
            (!self.fail_open).then_some(7)
        }
        fn read(&mut self, handle: u64, output: &mut [u8]) -> Option<usize> {
            assert_eq!(handle, 7);
            if self.fail_read {
                return None;
            }
            if self.oversize_read {
                return Some(output.len() + 1);
            }
            let count = output.len().min(self.input.len() - self.offset);
            output[..count].copy_from_slice(&self.input[self.offset..self.offset + count]);
            self.offset += count;
            Some(count)
        }
        fn write(&mut self, bytes: &[u8]) -> bool {
            assert!(bytes.len() <= 80);
            self.output.push(bytes.to_vec());
            !self.fail_write
        }
        fn close(&mut self, handle: u64) -> bool {
            assert_eq!(handle, 7);
            self.closes += 1;
            !self.fail_close
        }
    }
    #[test]
    fn rebuild_refuses_unknown_directories_and_symlinks() {
        use std::fs;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::path::Path::new("build").join(format!("sdk-program-test-{nonce}"));
        fs::create_dir_all(&root).unwrap();
        let workspace = root.join("workspace");
        fs::create_dir(&workspace).unwrap();
        fs::write(workspace.join("important"), "keep").unwrap();
        assert!(super::discard_generated_workspace(&workspace).is_err());
        assert_eq!(
            fs::read_to_string(workspace.join("important")).unwrap(),
            "keep"
        );
        fs::write(
            workspace.join(".genos-disposable-sdk-program"),
            "GenOS SDK program\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            let link = root.join("link");
            std::os::unix::fs::symlink(workspace.canonicalize().unwrap(), &link).unwrap();
            assert!(super::discard_generated_workspace(&link).is_err());
            assert!(workspace.join("important").exists());
            fs::remove_file(link).unwrap();
        }
        super::discard_generated_workspace(&workspace).unwrap();
        assert!(!workspace.exists());
        super::discard_generated_workspace(&workspace).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn utilities_process_empty_and_chunked_files() {
        for mode in [Mode::Head, Mode::Wc, Mode::Hex] {
            let mut file = File::new(b"");
            assert_eq!(common::run(mode, b"/USER/EMPTY", &mut file), 0);
            assert_eq!(file.closes, 1);
        }
        let mut wc = File::new(b"one two\nthree\tfour\r\nlast");
        assert_eq!(common::run(Mode::Wc, b"input", &mut wc), 0);
        assert_eq!(wc.text(), "lines=2 words=5 bytes=24");
        let mut wc = File::new(&[b'x'; 512]);
        assert_eq!(common::run(Mode::Wc, b"input", &mut wc), 0);
        assert_eq!(wc.text(), "lines=0 words=1 bytes=512");
        let mut hex = File::new(b"abc");
        assert_eq!(common::run(Mode::Hex, b"input", &mut hex), 0);
        assert_eq!(hex.text(), "00000000: 61 62 63");
        let mut hex = File::new(&[255; 512]);
        assert_eq!(common::run(Mode::Hex, b"input", &mut hex), 0);
        assert_eq!(hex.output.len(), 32);
        assert!(hex
            .text()
            .ends_with("000001f0: ff ff ff ff ff ff ff ff ff ff ff ff ff ff ff ff"));
        let input = "a".repeat(100) + "\n1\n2\n3\n4\n5\n6\n7\n8\n9\nignored";
        let mut head = File::new(input.as_bytes());
        assert_eq!(common::run(Mode::Head, b"input", &mut head), 0);
        assert_eq!(
            head.text(),
            input.strip_suffix("ignored").unwrap().replace('\n', "")
        );
    }
    #[test]
    fn head_emits_lines_blanks_wrapped_records_and_unterminated_tail() {
        let mut file = File::new(b"first\n\nthird\ntail");
        assert_eq!(common::run(Mode::Head, b"input", &mut file), 0);
        assert_eq!(
            file.output,
            [
                b"first".to_vec(),
                b" ".to_vec(),
                b"third".to_vec(),
                b"tail".to_vec()
            ]
        );
        assert_eq!(file.closes, 1);

        // The first LF is the final byte of one read, the second starts the
        // next read. Exact-width lines must not create a spurious blank line.
        let input = "a".repeat(79) + "\n\n" + &"b".repeat(80) + "\n" + &"c".repeat(161);
        let mut file = File::new(input.as_bytes());
        assert_eq!(common::run(Mode::Head, b"input", &mut file), 0);
        assert_eq!(
            file.output,
            [
                vec![b'a'; 79],
                vec![b' '],
                vec![b'b'; 80],
                vec![b'c'; 80],
                vec![b'c'; 80],
                vec![b'c']
            ]
        );
        assert!(file
            .output
            .iter()
            .all(|record| !record.is_empty() && !record.contains(&b'\n')));

        let mut file = File::new(b"\n\n\n\n\n\n\n\n\n\nignored");
        assert_eq!(common::run(Mode::Head, b"input", &mut file), 0);
        assert_eq!(file.output, vec![vec![b' ']; 10]);

        let mut file = File::new(&[b'x'; 80]);
        assert_eq!(common::run(Mode::Head, b"input", &mut file), 0);
        assert_eq!(file.output, [vec![b'x'; 80]]);

        let mut file = File::new(b"unterminated");
        file.fail_write = true;
        assert_eq!(common::run(Mode::Head, b"input", &mut file), 2);
        assert_eq!(file.closes, 1);
    }

    #[test]
    fn every_opened_file_is_closed_on_errors() {
        for mode in [Mode::Head, Mode::Wc, Mode::Hex] {
            for failure in 0..4 {
                let mut file = File::new(b"some input\n");
                file.fail_read = failure == 0;
                file.fail_write = failure == 1;
                file.fail_close = failure == 2;
                file.oversize_read = failure == 3;
                assert_eq!(common::run(mode, b"input", &mut file), 2);
                assert_eq!(file.closes, 1);
            }
            let mut file = File::new(b"");
            file.fail_open = true;
            assert_eq!(common::run(mode, b"missing", &mut file), 2);
            assert_eq!(file.closes, 0);
        }
    }
    #[test]
    fn invalid_paths_never_open_resources() {
        for path in [b"".as_slice(), &[b'a'; 65], b"bad\0path"] {
            let mut file = File::new(b"");
            assert_eq!(common::run(Mode::Wc, path, &mut file), 64);
            assert_eq!(file.opens, 0);
        }
    }
    #[test]
    fn network_program_declarations_match_the_public_abi() {
        let abi = include_str!("../../../crates/abi/src/lib.rs");
        let value = |name: &str| -> u64 {
            let (_, tail) = abi
                .split_once(&format!("pub const {name}: u64 = "))
                .unwrap();
            tail.split_once(';').unwrap().0.parse().unwrap()
        };
        assert_eq!(
            super::features("dns6"),
            value("USER_FEATURE_UDP6") | value("USER_FEATURE_DNS_ID")
        );
        assert_eq!(
            super::features("tcp-owner"),
            value("USER_FEATURE_NATIVE_LISTENER")
        );
        for name in ["wc", "head", "hex"] {
            assert_eq!(super::features(name), 0);
        }
    }

    #[test]
    fn envelopes_bind_exact_abi_layout_and_feature_values() {
        let image = super::envelope(b"elf", 19);
        assert_eq!(&image[..8], b"GAPP0001");
        assert_eq!(u64::from_le_bytes(image[8..16].try_into().unwrap()), 19);
        assert_eq!(u64::from_le_bytes(image[16..24].try_into().unwrap()), 2);
        assert_eq!(&image[24..32], &[0; 8]);
        assert_eq!(&image[32..], b"elf");
        assert_eq!(&super::envelope(b"elf", 0)[8..16], &[0; 8]);
        assert_eq!(
            &super::envelope_features(b"elf", 19, 4 | 32)[24..32],
            &36u64.to_le_bytes()
        );
    }
}
