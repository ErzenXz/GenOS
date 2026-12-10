fn main() {
    let linker =
        std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("linker.ld");
    println!("cargo:rerun-if-changed=linker.ld");
    println!("cargo:rustc-link-arg-bin=kernel=-T{}", linker.display());
    if std::env::var_os("CARGO_FEATURE_GROWTH_PROVIDER").is_some() {
        growth_provider();
    }
}

// No build-time downloads or additional Cargo build dependencies. The optional
// candidate is compiled from the pinned, notice-preserving local C sources.
fn growth_provider() {
    use std::{path::PathBuf, process::Command};
    let source = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("growth");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let target = std::env::var("TARGET").unwrap();
    let compiler = std::env::var_os("GENOS_GROWTH_CC").unwrap_or_else(|| "clang".into());
    let archiver = std::env::var_os("GENOS_GROWTH_AR").unwrap_or_else(|| "ar".into());
    for variable in ["GENOS_GROWTH_CC", "GENOS_GROWTH_AR"] {
        println!("cargo:rerun-if-env-changed={variable}");
    }
    println!("cargo:rerun-if-changed=growth");
    let mut objects = Vec::new();
    for name in ["lfs", "lfs_util", "growth"] {
        let object = out.join(format!("{name}.o"));
        let mut command = Command::new(&compiler);
        command.args([
            "-std=c11",
            "-O2",
            "-ffreestanding",
            "-fno-builtin",
            "-fno-stack-protector",
            "-ffunction-sections",
            "-fdata-sections",
            "-fstack-usage",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-Wvla",
            "-DLFS_CONFIG=growth_config.h",
        ]);
        if target == "x86_64-unknown-none" {
            command.args([
                "--target=x86_64-unknown-none-elf",
                "-mno-red-zone",
                "-mcmodel=large",
                "-fno-pic",
                "-mgeneral-regs-only",
                "-msoft-float",
                "-mno-sse",
                "-mno-sse2",
                "-mno-mmx",
            ]);
        } else {
            command.arg(format!("--target={target}"));
        }
        let result = command
            .arg("-I")
            .arg(&source)
            .arg("-c")
            .arg(source.join(format!("{name}.c")))
            .arg("-o")
            .arg(&object)
            .output()
            .expect("growth-provider requires installed clang (GENOS_GROWTH_CC)");
        assert!(
            result.status.success(),
            "growth C compilation failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        objects.push(object);
    }
    let archive = out.join("libgenos_growth.a");
    let result = Command::new(archiver)
        .arg("crs")
        .arg(&archive)
        .args(&objects)
        .output()
        .expect("growth-provider requires installed ar (GENOS_GROWTH_AR)");
    assert!(
        result.status.success(),
        "growth archive failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=genos_growth");
}
