//! Showing the wallpaper over everything once the Mac has been left alone for a while.
use objc2::rc::Retained;
use objc2_foundation::{ns_string, NSDictionary, NSNumber, NSString};

/// Whether the wallpaper should cover the screen. `on` is how many seconds it already has, and `idle` how long
/// ago anyone touched the keyboard, mouse or trackpad. The first second is forgiven, so a click can start it.
pub fn wanted(on: Option<f64>, idle: f64, minutes: u32, busy: bool) -> bool {
    match on { Some(t) => idle + 1. >= t, None => minutes > 0 && !busy && idle >= minutes as f64 * 60. }
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" { fn CGEventSourceSecondsSinceLastEventType(state: i32, kind: u32) -> f64; }
#[link(name = "IOKit", kind = "framework")]
extern "C" { fn IOPMCopyAssertionsStatus(out: *mut *mut NSDictionary<NSString, NSNumber>) -> i32; }
/// Seconds since any input. This reads a clock, not what was typed, so macOS has nothing to ask.
pub fn idle() -> f64 { unsafe { CGEventSourceSecondsSinceLastEventType(1, u32::MAX) } }
/// Whether something, such as a film or a call, is asking macOS to keep the screen on.
pub fn busy() -> bool {
    let mut d = std::ptr::null_mut();
    let Some(d) = (unsafe { if IOPMCopyAssertionsStatus(&mut d) != 0 { None } else { Retained::from_raw(d) } }) else { return false };
    [ns_string!("PreventUserIdleDisplaySleep"), ns_string!("NoDisplaySleepAssertion")].iter().any(|k| d.objectForKey(k).is_some_and(|n| n.intValue() != 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn starts_when_left_alone_and_stops_at_a_touch() {
        assert!(!wanted(None, 9999., 0, false), "off unless asked for");
        assert!(!wanted(None, 299., 5, false) && wanted(None, 300., 5, false));
        assert!(!wanted(None, 300., 5, true), "never over a film");
        assert!(wanted(Some(10.), 310., 5, true) && !wanted(Some(10.), 0.1, 5, false));
        // Started by a click: the click itself doesn't end it, anything later does.
        assert!(wanted(Some(0.1), 0.1, 0, false) && wanted(Some(60.), 60.1, 0, false) && !wanted(Some(3.), 0., 0, false));
    }
    #[test] fn the_mac_can_be_asked() { let i = idle(); println!("idle {i:.1}s, busy {}", busy()); assert!(i.is_finite() && i >= 0.); }
}
