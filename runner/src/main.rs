//! Host-side runner for blog_os.
//!
//! With bootloader 0.9, the `bootimage` tool linked the bootloader and the kernel
//! into one image. Bootloader 0.11 instead ships a *library* (the `bootloader`
//! crate) that builds disk images from an already-compiled kernel ELF. This
//! binary is that glue: cargo invokes it as the `runner` for the
//! `x86_64-unknown-none` target (see `.cargo/config.toml`), passing the path of
//! the kernel or test executable it just built.
//!
//! Usage: `runner <kernel-elf> [--uefi] [extra QEMU args...]`
//!
//! Test executables (which cargo places under `target/.../deps/`) are run
//! headless with the `isa-debug-exit` device, and QEMU's exit code is mapped to
//! a normal success/failure code, as `bootimage test` used to do.

use std::{
    env,
    path::{Path, PathBuf},
    process::{self, Command},
    thread,
    time::{Duration, Instant},
};

use bootloader::{BiosBoot, BootConfig, UefiBoot};

/// QEMU exits with `(value << 1) | 1` when the kernel writes `value` to the
/// isa-debug-exit port; the kernel writes 0x10 on success.
const TEST_SUCCESS_EXIT_CODE: i32 = (0x10 << 1) | 1;
const TEST_TIMEOUT: Duration = Duration::from_secs(300);

fn main() {
    let mut args = env::args().skip(1);
    let kernel = PathBuf::from(args.next().unwrap_or_else(|| {
        eprintln!("usage: runner <kernel-elf> [--uefi] [extra QEMU args...]");
        process::exit(2);
    }));

    let mut uefi = env::var_os("BLOG_OS_UEFI").is_some();
    let mut extra_qemu_args = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--uefi" => uefi = true,
            "--bios" => uefi = false,
            _ => extra_qemu_args.push(arg),
        }
    }

    let is_test = is_test_executable(&kernel);

    // Runtime boot configuration, embedded in the disk image (separate from the
    // compile-time `BootloaderConfig` that lives inside the kernel ELF).
    let mut boot_config = BootConfig::default();
    if is_test {
        // Keep the bootloader's own log out of the serial port so test output
        // stays readable; it still logs to the (invisible) framebuffer.
        boot_config.serial_logging = false;
    }

    let image = if uefi {
        let path = kernel.with_extension("uefi.img");
        UefiBoot::new(&kernel)
            .set_boot_config(&boot_config)
            .create_disk_image(&path)
            .expect("failed to create UEFI disk image");
        path
    } else {
        let path = kernel.with_extension("bios.img");
        BiosBoot::new(&kernel)
            .set_boot_config(&boot_config)
            .create_disk_image(&path)
            .expect("failed to create BIOS disk image");
        path
    };

    let mut qemu = Command::new("qemu-system-x86_64");
    qemu.arg("-drive")
        .arg(format!("format=raw,file={}", image.display()));
    if uefi {
        let (code, vars) = ovmf_firmware();
        qemu.arg("-drive").arg(format!(
            "if=pflash,format=raw,readonly=on,file={}",
            code.display()
        ));
        qemu.arg("-drive").arg(format!(
            "if=pflash,format=raw,snapshot=on,file={}",
            vars.display()
        ));
    }

    if is_test {
        qemu.args([
            // I/O mapped device - writing to it causes QEMU to exit with the value written
            "-device",
            "isa-debug-exit,iobase=0xf4,iosize=0x04",
            // Redirect serial output to stdout
            "-serial",
            "stdio",
            "-display",
            "none",
        ]);
    } else {
        qemu.args(["-serial", "stdio"]);
    }
    qemu.args(&extra_qemu_args);

    let mut child = qemu.spawn().expect("failed to start qemu-system-x86_64");

    if !is_test {
        let status = child.wait().expect("failed to wait for QEMU");
        process::exit(status.code().unwrap_or(1));
    }

    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("failed to wait for QEMU") {
            break status;
        }
        if start.elapsed() > TEST_TIMEOUT {
            let _ = child.kill();
            eprintln!("test timed out after {}s", TEST_TIMEOUT.as_secs());
            process::exit(1);
        }
        thread::sleep(Duration::from_millis(50));
    };
    match status.code() {
        Some(TEST_SUCCESS_EXIT_CODE) => process::exit(0),
        Some(code) => {
            eprintln!("test failed (QEMU exit code {code})");
            process::exit(1);
        }
        None => {
            eprintln!("QEMU was terminated by a signal");
            process::exit(1);
        }
    }
}

/// UEFI firmware for QEMU. Uses `OVMF_CODE`/`OVMF_VARS` if set (e.g. your
/// distro's `/usr/share/OVMF/OVMF_CODE_4M.fd`), otherwise downloads and caches
/// a prebuilt OVMF under `runner/target/ovmf`.
fn ovmf_firmware() -> (PathBuf, PathBuf) {
    if let (Some(code), Some(vars)) = (env::var_os("OVMF_CODE"), env::var_os("OVMF_VARS")) {
        return (code.into(), vars.into());
    }
    let ovmf = ovmf_prebuilt::Prebuilt::fetch(
        ovmf_prebuilt::Source::LATEST,
        Path::new(env!("CARGO_MANIFEST_DIR")).join("target/ovmf"),
    )
    .expect("failed to download OVMF firmware (or set OVMF_CODE and OVMF_VARS)");
    (
        ovmf.get_file(ovmf_prebuilt::Arch::X64, ovmf_prebuilt::FileType::Code),
        ovmf.get_file(ovmf_prebuilt::Arch::X64, ovmf_prebuilt::FileType::Vars),
    )
}

/// Test executables (unit and integration tests) carry a `-<16 hex digit>`
/// metadata hash in their file name and live in `deps/` (or, with cargo's newer
/// build-dir layout, under `build/<crate>/<hash>/`), while the executable that
/// `cargo run` launches is uplifted to a plain `target/<triple>/<profile>/<name>`.
fn is_test_executable(path: &Path) -> bool {
    let in_deps = path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|dir| dir == "deps");
    let hashed_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.rsplit_once('-'))
        .is_some_and(|(_, hash)| hash.len() == 16 && hash.chars().all(|c| c.is_ascii_hexdigit()));
    in_deps || hashed_name
}
