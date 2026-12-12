#![no_std]
#![no_main]

use blog_os::{QemuExitCode, exit_qemu, serial_print, serial_println};
use bootloader_api::{BootInfo, entry_point};
use core::panic::PanicInfo;

// Bootloader 0.11 jumps to the ELF entry point with a `&'static mut BootInfo`
// argument and reads its config from the ELF, so even tests that don't need
// boot info go through `entry_point!` instead of a raw `_start`.
entry_point!(main, config = &blog_os::BOOTLOADER_CONFIG);

fn main(_boot_info: &'static mut BootInfo) -> ! {
    should_fail();
    serial_println!("[test did not panic]");
    exit_qemu(QemuExitCode::Failed);
    loop {}
}

fn should_fail() {
    serial_print!("should_panic::should_fail...\t");
    assert_eq!(0, 1);
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    serial_println!("[ok]");
    exit_qemu(QemuExitCode::Success);
    loop {}
}
