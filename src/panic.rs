use core::panic::PanicInfo;

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    crate::println!("\x1b[31m[PANIC]\x1b[0m {}", info);

    loop {
        unsafe {
            core::arch::asm!("wfi");
        }
    }
}
