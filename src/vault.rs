//! The saved Steam sign-in, kept in the macOS Keychain.
//!
//! macOS ties an item to the build that made it. Any other build makes it ask twice at every launch, once for the app and
//! once for that exact build, and can't delete the item either. So a new build saves the sign-in as an item of its own, in
//! the next numbered place, and blanks the old one. After that macOS stays quiet until the next build. An update from
//! inside the app avoids even that: the old build hands the sign-in to the new one (see `update.rs`).
use security_framework::{base::Result, os::macos::keychain::SecKeychain, passwords::{delete_generic_password, get_generic_password, set_generic_password}};

const MISSING: i32 = -25300;
fn name(place: u32) -> String { if place < 2 { "steam".into() } else { format!("steam {place}") } }

/// Reads without letting macOS ask the user, so it fails for an item of another build.
fn quietly(service: &str, place: u32) -> Result<Vec<u8>> {
    let _quiet = SecKeychain::disable_user_interaction()?;
    get_generic_password(service, &name(place))
}
/// Gives the sign-in and the place where it's kept from now on.
pub fn read(service: &str, place: u32) -> Option<(Vec<u8>, u32)> {
    match quietly(service, place) { Ok(b) => return Some((b, place)), Err(e) if e.code() == MISSING => return None, _ => {} }
    let b = get_generic_password(service, &name(place)).ok()?;
    let place = write(service, place, &b).unwrap_or_else(|e| { eprintln!("saving the sign-in again: {e}"); place });
    Some((b, place))
}
/// Saves in the first place from `old` on that this build owns or that is free, without asking the user anything.
pub fn claim(service: &str, old: u32, secret: &[u8]) -> Option<u32> {
    let old = old.max(1);
    (old..old + 100).filter(|&p| quietly(service, p).map_or_else(|e| e.code() == MISSING, |_| true)).find(|&p| {
        let Ok(_quiet) = SecKeychain::disable_user_interaction() else { return false };
        set_generic_password(service, &name(p), secret).is_ok() && get_generic_password(service, &name(p)).is_ok_and(|b| b == secret)
    })
}
/// Saves the sign-in and gives its place. The old copy only goes once the new one is known to be readable.
pub fn write(service: &str, old: u32, secret: &[u8]) -> Result<u32> {
    let old = old.max(1);
    if let Some(place) = claim(service, old, secret) { if place != old { let _ = erase(service, old); } return Ok(place) }
    set_generic_password(service, &name(old), secret).map(|_| old)
}
/// Deletes the sign-in, or blanks it when it belongs to another build.
pub fn erase(service: &str, place: u32) -> Result<()> {
    match delete_generic_password(service, &name(place)) { Err(e) if e.code() == MISSING => Ok(()), Err(_) => set_generic_password(service, &name(place), b"{}"), ok => ok }
}

#[cfg(test)] mod tests {
    /// Run by two differently signed copies of the tests to see which of them macOS trusts. Never shows a password box.
    #[test] #[ignore = "changes test items in the Keychain"] fn trust() {
        let _quiet = super::SecKeychain::disable_user_interaction().unwrap();
        let (s, v) = ("app.driftpane.test", std::env::var("DP_VAULT").unwrap());
        let (what, place) = v.split_once(' ').unwrap(); let place = place.parse().unwrap();
        match what {
            "write" => println!("write {:?}", super::write(s, place, b"not a secret").map_err(|e| e.code())),
            "read" => println!("read {:?}", super::get_generic_password(s, &super::name(place)).map(|b| String::from_utf8(b).unwrap()).map_err(|e| e.code())),
            _ => println!("erase {:?}", super::erase(s, place).map_err(|e| e.code())),
        }
    }
}
