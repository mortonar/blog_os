#![no_std]
#![no_main]
#![feature(custom_test_frameworks)]
#![test_runner(blog_os::test_runner)]
#![reexport_test_harness_main = "test_main"]

use blog_os::println;
use bootloader_api::{BootInfo, entry_point};
use core::panic::PanicInfo;

// Bootloader 0.11 jumps to the ELF entry point with a `&'static mut BootInfo`
// argument and reads its config from the ELF, so even tests that don't need
// boot info go through `entry_point!` instead of a raw `_start`.
entry_point!(main, config = &blog_os::BOOTLOADER_CONFIG);

fn main(boot_info: &'static mut BootInfo) -> ! {
    if let Some(fb) = boot_info.framebuffer.take() {
        blog_os::framebuffer::init(fb);
    }
    test_main();

    loop {}
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    blog_os::test_panic_handler(info)
}

#[test_case]
fn test_println() {
    println!("test_println output");
}
