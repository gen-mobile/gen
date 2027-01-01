//! Device registers, one plain load or store each.
//!
//! A hypervisor that emulates a device learns from the CPU which register
//! an instruction used, but only for loads and stores of one register that
//! leave the address alone. Optimized Rust may fold the address arithmetic
//! of `write_volatile` into the store (`str w8, [x9], #4`), which then
//! cannot be emulated: QEMU with macOS's hypervisor stops. So these are
//! written in assembly.

use core::arch::asm;

/// # Safety
/// `addr` is an aligned device register that is safe to read now.
#[inline(always)]
pub unsafe fn read32(addr: usize) -> u32 {
    let value: u32;
    // SAFETY: the caller's.
    unsafe { asm!("ldr {:w}, [{}]", out(reg) value, in(reg) addr, options(nostack, preserves_flags)) };
    value
}

/// # Safety
/// As `read32`.
#[inline(always)]
pub unsafe fn read64(addr: usize) -> u64 {
    let value: u64;
    // SAFETY: the caller's.
    unsafe { asm!("ldr {}, [{}]", out(reg) value, in(reg) addr, options(nostack, preserves_flags)) };
    value
}

/// # Safety
/// `addr` is an aligned device register that is safe to write `value` to now.
#[inline(always)]
pub unsafe fn write8(addr: usize, value: u8) {
    // SAFETY: the caller's.
    unsafe { asm!("strb {:w}, [{}]", in(reg) value as u32, in(reg) addr, options(nostack, preserves_flags)) };
}

/// # Safety
/// As `write8`.
#[inline(always)]
pub unsafe fn write32(addr: usize, value: u32) {
    // SAFETY: the caller's.
    unsafe { asm!("str {:w}, [{}]", in(reg) value, in(reg) addr, options(nostack, preserves_flags)) };
}

/// # Safety
/// As `write8`.
#[inline(always)]
pub unsafe fn write64(addr: usize, value: u64) {
    // SAFETY: the caller's.
    unsafe { asm!("str {}, [{}]", in(reg) value, in(reg) addr, options(nostack, preserves_flags)) };
}
