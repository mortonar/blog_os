#![no_std]
#![cfg_attr(test, no_main)]
#![feature(custom_test_frameworks)]
#![feature(abi_x86_interrupt)]
#![test_runner(crate::test_runner)]
#![reexport_test_harness_main = "test_main"]

extern crate alloc;

pub mod allocator;
pub mod framebuffer;
pub mod gdt;
pub mod interrupts;
pub mod memory;
pub mod serial;
pub mod task;

use bootloader_api::config::{BootloaderConfig, Mapping};
#[cfg(test)]
use bootloader_api::{BootInfo, entry_point};
use core::panic::PanicInfo;
use x86_64::instructions::port::Port;

/// Compile-time bootloader configuration. `entry_point!` serializes this into
/// a `.bootloader-config` section of the kernel ELF, where the bootloader reads
/// it. Every kernel and test binary must pass it to `entry_point!`.
pub const BOOTLOADER_CONFIG: BootloaderConfig = {
    let mut config = BootloaderConfig::new_default();
    // Replaces 0.9's `map_physical_memory` cargo feature: map all of physical
    // memory at an offset the bootloader picks, reported in
    // `BootInfo::physical_memory_offset`.
    config.mappings.physical_memory = Some(Mapping::Dynamic);
    // Keep everything the bootloader places dynamically (physical memory map,
    // boot info, framebuffer, kernel stack) in the higher half, so it can never
    // collide with the fixed lower-half addresses the kernel picks itself, such
    // as the heap at `allocator::HEAP_START`.
    config.mappings.dynamic_range_start = Some(0xffff_8000_0000_0000);
    // 0.11 defaults to an 80 KiB kernel stack.
    config.kernel_stack_size = 100 * 1024;
    config
};

#[cfg(test)]
entry_point!(test_kernel_main, config = &BOOTLOADER_CONFIG);

#[cfg(test)]
fn test_kernel_main(boot_info: &'static mut BootInfo) -> ! {
    if let Some(framebuffer) = boot_info.framebuffer.take() {
        framebuffer::init(framebuffer);
    }
    init();
    test_main();
    hlt_loop()
}

pub fn init() {
    gdt::init();
    interrupts::init_idt();
    unsafe {
        let mut pics = interrupts::PICS.lock();
        pics.initialize();
        // `initialize` restores whatever masks the firmware left behind. Legacy
        // BIOS leaves IRQs unmasked, but UEFI firmware (OVMF) masks them all, so
        // under 0.11's UEFI boot no timer or keyboard interrupts would arrive.
        // Unmask exactly the lines we have handlers for: IRQ0 (timer), IRQ1
        // (keyboard), and IRQ2 (cascade to the secondary PIC).
        pics.write_masks(0b1111_1000, 0b1111_1111);
    }
    x86_64::instructions::interrupts::enable();
}

pub fn hlt_loop() -> ! {
    loop {
        x86_64::instructions::hlt();
    }
}

#[cfg(test)]
#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    test_panic_handler(info)
}

pub fn test_panic_handler(info: &PanicInfo) -> ! {
    serial_println!("[failed]\n");
    serial_println!("Error: {}\n", info);
    exit_qemu(QemuExitCode::Failed);
    hlt_loop();
}

pub fn test_runner(tests: &[&dyn Testable]) {
    serial_println!("Running {} tests", tests.len());
    for test in tests {
        test.run();
    }
    exit_qemu(QemuExitCode::Success);
}

pub trait Testable {
    fn run(&self) -> ();
}

impl<T> Testable for T
where
    T: Fn(),
{
    fn run(&self) {
        serial_print!("{}...\t", core::any::type_name::<T>());
        self();
        serial_println!("[ok]");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum QemuExitCode {
    Success = 0x10,
    Failed = 0x11,
}

pub fn exit_qemu(exit_code: QemuExitCode) {
    let mut port = Port::new(0xf4);
    unsafe {
        port.write(exit_code as u32);
    }
}
