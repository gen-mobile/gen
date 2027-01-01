//! The date, for certificates and A2UI timestamps.
//!
//! It starts from the board's clock chip, which may be wrong or missing.
//! Two things put it right (docs/network.md): it is never before gen was
//! built, and a name server whose certificate was verified corrects it
//! (`correct`). gen never sets the chip.

use alloc::string::String;

use crate::calendar::{self, utc};
use crate::date::believable;

/// The date when the CPU's counter was 0.
static mut START: Option<u64> = None;

/// Did a clock chip or a server give the date? Else it is a guess: the date
/// of gen's build, plus the time since boot.
static mut KNOWN: bool = false;

/// When gen was built (build.rs).
fn built() -> u64 {
    env!("GEN_BUILT").parse().expect("build.rs writes a number")
}

/// Seconds since boot.
fn uptime() -> u64 {
    let (count, freq): (u64, u64);
    // SAFETY: reads the generic timer's counter and frequency.
    unsafe {
        core::arch::asm!("isb", "mrs {}, cntvct_el0", out(reg) count);
        core::arch::asm!("mrs {}, cntfrq_el0", out(reg) freq);
    }
    count / freq
}

/// What the board's clock chip says.
fn chip() -> Option<u64> {
    #[cfg(feature = "board-pixel8")]
    return crate::zuma::rtc();
    #[cfg(not(feature = "board-pixel8"))]
    // SAFETY: the board's PL031; the data register is at offset 0.
    crate::board::RTC_PL031.map(|base| unsafe { (base as *const u32).read_volatile() as u64 })
}

fn set(now: u64, known: bool) {
    // SAFETY: one core runs kernel code, and never from an interrupt here.
    unsafe {
        START = Some(now.saturating_sub(uptime()));
        KNOWN = known;
    }
}

/// Seconds since the Unix epoch, as well as gen knows. The chip is read
/// once; from then on the CPU's counter tells how much time went by.
pub fn now() -> u64 {
    // SAFETY: as in `set`.
    if let Some(start) = unsafe { START } {
        return start + uptime();
    }
    let (now, known) = match chip() {
        Some(t) if believable(t, built()) => (t, true),
        said => {
            let said = said.map_or(String::from("nothing"), utc);
            crate::println!("gen: clock: the chip says {said}, so gen starts from its own build, {}", utc(built()));
            (built(), false)
        }
    };
    set(now, known);
    now
}

/// Take the date from a server whose certificate was just verified.
pub fn correct(date: u64) {
    let now = now();
    if !believable(date, built()) {
        crate::println!("gen: clock: a server says {}: not believed", utc(date));
    } else if date.abs_diff(now) > 5 {
        crate::println!("gen: clock: {} corrected to {}", utc(now), utc(date));
        set(date, true);
    } else {
        set(now, true);
    }
}

/// `now()` as an ISO 8601 UTC timestamp, e.g. `2026-12-13T14:42:00Z`.
pub fn iso8601() -> String {
    utc(now())
}

/// `now()` for people: the date, time and weekday where the user is, and
/// that place's distance from UTC (the boot argument `gen.utc_offset`, in
/// minutes; gen does not know where it is). Last, whether the date is more
/// than a guess.
pub fn local() -> (String, String, bool) {
    let (time, zone) = calendar::local(now(), offset());
    // SAFETY: as in `set`.
    (time, zone, unsafe { KNOWN })
}

/// Today where the user is, in days since 1970.
pub fn today() -> i64 {
    (now() as i64 + offset() * 60).div_euclid(86_400)
}

/// The user's distance from UTC in minutes.
pub fn offset() -> i64 {
    crate::guest::args().get("utc_offset").and_then(|o| o.parse::<i64>().ok()).filter(|o| o.abs() <= 14 * 60).unwrap_or(0)
}
