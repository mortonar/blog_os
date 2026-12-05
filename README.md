# blog_os
Learning through Philipp Oppermann's work at https://os.phil-opp.com/

## Building and running

The kernel boots with [bootloader 0.11](https://github.com/rust-osdev/bootloader).
You need a nightly toolchain (pinned in `rust-toolchain.toml`) and QEMU
(`qemu-system-x86_64`) on your `PATH`. `bootimage` is no longer used.

```sh
cargo run              # build, wrap in a BIOS disk image, boot in QEMU
cargo run -- --uefi    # same, but boot via UEFI (OVMF)
cargo test             # run unit + integration tests headless in QEMU
BLOG_OS_UEFI=1 cargo test   # run the tests under UEFI
```

`cargo run`/`cargo test` hand the compiled kernel ELF to the host-side
[`runner/`](runner/src/main.rs) crate (configured in `.cargo/config.toml`),
which builds the disk image with the `bootloader` crate and launches QEMU.
The first run builds the bootloader itself, which takes a minute or two.

For UEFI the runner downloads OVMF firmware once, or uses your own if you set
`OVMF_CODE` and `OVMF_VARS` (e.g. `/usr/share/OVMF/OVMF_CODE_4M.fd` and
`/usr/share/OVMF/OVMF_VARS_4M.fd` on Debian/Ubuntu).

Extra arguments after `--` that the runner doesn't recognise are passed to
QEMU, e.g. `cargo run -- -display none`.
