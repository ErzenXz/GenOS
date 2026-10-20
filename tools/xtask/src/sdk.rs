//! Export a self-contained application workspace. It has no path dependency
//! on this checkout and needs no registry packages or custom Rust toolchain.
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const APP_MANIFEST: &str = r#"[package]
name = "genos-app"
version = "0.1.0"
edition = "2021"
license = "MIT"
build = "build.rs"

[workspace]
members = ["sdk/abi", "sdk/runtime"]

[dependencies]
genos-user-runtime = { path = "sdk/runtime" }

[profile.release]
panic = "abort"
opt-level = "s"
lto = false
codegen-units = 1
"#;

const APP_SOURCE: &str = r#"#![no_std]
#![no_main]
use core::panic::PanicInfo;
use genos_user_runtime as runtime;

// This header must remain first in the writable data page. The kernel owns
// its token and preemption fields; application data follows it.
#[used]
#[link_section = ".data.process"]
static mut PROCESS: runtime::UserProcessHeader = runtime::UserProcessHeader::empty();

#[no_mangle]
#[link_section = ".text._start"]
pub extern "C" fn _start() -> ! {
    if runtime::abi_version() != runtime::ABI_VERSION {
        runtime::exit(78);
    }
    if runtime::check_compatibility(runtime::ABI_VERSION, 2, runtime::FEATURE_OWNED_HEAP) != 0
        || runtime::check_compatibility(0, 2, 0) != runtime::ERROR_UNSUPPORTED_VERSION
        || runtime::check_compatibility(runtime::ABI_VERSION, 0, 0) != runtime::ERROR_UNSUPPORTED_VERSION
        || runtime::check_compatibility(runtime::ABI_VERSION, 2, 1 << 63) != runtime::ERROR_UNSUPPORTED_VERSION
    { runtime::exit(78); }
    let heap = runtime::heap_map(runtime::HEAP_PAGE_CAPACITY);
    if heap >= runtime::ERROR_UNAVAILABLE { runtime::exit(2); }
    // SAFETY: these pages were just mapped by this process and remain owned.
    // No references survive the unmap calls below; all accesses are volatile.
    unsafe {
        for offset in 0..runtime::HEAP_PAGE_CAPACITY * 4096 {
            if core::ptr::read_volatile((heap + offset) as *const u8) != 0 { runtime::exit(3); }
        }
        core::ptr::write_volatile(heap as *mut u64, 0x1234);
        core::ptr::write_volatile((heap + 32 * 4096 - 8) as *mut u64, 0x5678);
        if core::ptr::read_volatile(heap as *const u64) != 0x1234
            || core::ptr::read_volatile((heap + 32 * 4096 - 8) as *const u64) != 0x5678
            || runtime::heap_map(1) != runtime::ERROR_UNAVAILABLE
            || runtime::heap_unmap(runtime::STACK_GUARD, 1) != runtime::ERROR_INVALID_ARGUMENT
            || runtime::heap_unmap(heap - 4096, 1) != runtime::ERROR_INVALID_ARGUMENT
            || runtime::heap_unmap(heap, 32) != 0
            || runtime::heap_unmap(heap, 1) != runtime::ERROR_INVALID_ARGUMENT
            || runtime::report_u64(heap as *const u64) != runtime::ERROR_INVALID_ARGUMENT
        { runtime::exit(4); }
    }
    let reused = runtime::heap_map(1);
    if reused != heap { runtime::exit(5); }
    // SAFETY: the address has been mapped again and is freshly zeroed. Leave
    // it owned until process exit so the kernel must reclaim a live heap leaf.
    unsafe {
        if core::ptr::read_volatile(reused as *const u64) != 0 { runtime::exit(6); }
        core::ptr::write_volatile(reused as *mut u8, b'H');
        if runtime::write(core::slice::from_raw_parts(reused as *const u8, 1)) != 1 { runtime::exit(7); }
    }
    let text = b"Hello from the standalone GenOS SDK";
    if runtime::write(text) != text.len() as u64 { runtime::exit(1); }
    runtime::exit(0)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! { runtime::exit(101) }
"#;

const CONFIG: &str = r#"[build]
target = "x86_64-unknown-none"

[target.x86_64-unknown-none]
rustflags = ["-C", "no-redzone=yes", "-C", "relocation-model=static", "-C", "code-model=large"]
"#;

pub fn new_app(destination: &Path) -> Result<(), String> {
    // Refuse every existing destination (including an empty directory or a
    // symlink). Export never merges into or overwrites somebody's project.
    fs::create_dir(destination).map_err(|e| {
        format!(
            "cannot create new application {}: {e}",
            destination.display()
        )
    })?;
    let result = export(destination);
    if result.is_err() {
        let _ = fs::remove_dir_all(destination);
    }
    result
}

fn export(destination: &Path) -> Result<(), String> {
    for directory in ["src", ".cargo", "sdk/abi/src", "sdk/runtime/src"] {
        fs::create_dir_all(destination.join(directory)).map_err(|e| e.to_string())?;
    }
    let abi_manifest = "[package]\nname = \"genos_abi\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlicense = \"MIT\"\n";
    let runtime_manifest = "[package]\nname = \"genos-user-runtime\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlicense = \"MIT\"\n\n[dependencies]\ngenos_abi = { path = \"../abi\" }\n";
    let build_script =
        include_str!("../../../userspace/init/build.rs").replace("genos-init", "genos-app");
    for (name, contents) in [
        ("Cargo.toml", APP_MANIFEST),
        ("src/main.rs", APP_SOURCE),
        (".cargo/config.toml", CONFIG),
        (
            "rust-toolchain.toml",
            include_str!("../../../rust-toolchain.toml"),
        ),
        ("build.rs", build_script.as_str()),
        (
            "linker.ld",
            include_str!("../../../userspace/init/linker.ld"),
        ),
        ("sdk/abi/Cargo.toml", abi_manifest),
        ("sdk/runtime/Cargo.toml", runtime_manifest),
        (
            "sdk/abi/src/lib.rs",
            include_str!("../../../crates/abi/src/lib.rs"),
        ),
        (
            "sdk/abi/src/native_spawn.rs",
            include_str!("../../../crates/abi/src/native_spawn.rs"),
        ),
        (
            "sdk/abi/src/boot_memory.rs",
            include_str!("../../../crates/abi/src/boot_memory.rs"),
        ),
        (
            "sdk/runtime/src/lib.rs",
            include_str!("../../../userspace/runtime/src/lib.rs"),
        ),
        ("LICENSE", include_str!("../../../LICENSE")),
        ("README.md", include_str!("../../../docs/SDK.md")),
        (".gitignore", "/target/\n"),
    ] {
        fs::write(destination.join(name), contents).map_err(|e| format!("export {name}: {e}"))?;
    }
    println!(
        "Created {} (ABI 19, image layout 2). Build there with cargo build --release --offline.",
        destination.display()
    );
    Ok(())
}

pub fn build_external_example() -> Result<(PathBuf, Vec<u8>), String> {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let directory = std::env::temp_dir().join(format!("genos-sdk-{}-{unique}", std::process::id()));
    let elf = build_external_source(&directory, APP_SOURCE)?;
    // Ring 3 boot validation uses the real ELF parser, mapper and cleanup.
    Ok((directory, elf))
}

/// Export fresh ABI/runtime sources and build one independent offline workspace.
pub fn build_external_source(destination: &Path, source: &str) -> Result<Vec<u8>, String> {
    new_app(destination)?;
    fs::write(destination.join("src/main.rs"), source).map_err(|e| e.to_string())?;
    let status = Command::new("cargo")
        .current_dir(destination)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .args(["build", "--release", "--offline"])
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!(
            "standalone SDK build failed; retained {}",
            destination.display()
        ));
    }
    fs::read(destination.join("target/x86_64-unknown-none/release/genos-app"))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_does_not_overwrite_an_existing_project() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("genos-sdk-export-{}-{nonce}", std::process::id()));
        new_app(&path).unwrap();
        fs::write(path.join("important.txt"), "keep").unwrap();
        assert!(new_app(&path).is_err());
        assert_eq!(
            fs::read_to_string(path.join("important.txt")).unwrap(),
            "keep"
        );
        let manifest = fs::read_to_string(path.join("sdk/runtime/Cargo.toml")).unwrap();
        assert!(!manifest.contains("workspace"));
        assert!(!manifest.contains("/Users/"));
        fs::remove_dir_all(path).unwrap();
    }
}
