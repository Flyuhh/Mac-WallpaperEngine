//! What Apple Music or Spotify says it is playing. Both announce changes to every app on the Mac, so this needs no
//! permission and asks them nothing; other players, and cover pictures, can't be seen this way.
use objc2::{define_class, msg_send, rc::Retained, sel, MainThreadMarker, MainThreadOnly};
use objc2_foundation::*;
use serde_json::{json, Value};
use std::{cell::RefCell, sync::Mutex, time::Instant};

#[derive(Clone, Default)]
pub struct Song { pub title: String, pub artist: String, pub album: String, pub by: String, pub genre: String, /** 0 stopped, 1 playing, 2 paused. */ pub state: u8, pub length: f64, pub position: f64, pub since: Option<Instant>, /** Goes up with every announcement. */ pub turn: u64 }
static NOW: Mutex<Option<Song>> = Mutex::new(None);
/// Players to leave out: "music" or "spotify".
static BLOCKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

impl Song {
    /// Seconds into the song, counted on from the last announcement.
    pub fn at(&self) -> f64 {
        let run = if self.state == 1 { self.since.map_or(0., |s| s.elapsed().as_secs_f64()) } else { 0. };
        let p = self.position + run; if self.length > 0. { p.min(self.length) } else { p }
    }
    pub fn json(&self, on: bool) -> Value {
        json!({ "enabled": on, "title": self.title, "artist": self.artist, "albumTitle": self.album, "albumArtist": self.by, "genres": self.genre, "state": self.state, "position": self.at(), "duration": self.length })
    }
    /// Announcements don't always say how far in the song is, so keep counting when it is still the same one.
    fn next(before: &Song, mut new: Song, said: Option<f64>) -> Song {
        let same = (&new.title, &new.artist, &new.album) == (&before.title, &before.artist, &before.album);
        new.position = said.unwrap_or(if same && new.state != 0 { before.at() } else { 0. });
        new.since = Some(Instant::now()); new.turn = before.turn + 1;
        new
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Listener;
    impl Listener {
        #[unsafe(method(heard:))]
        fn heard(&self, n: &NSNotification) { if BLOCKED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|b| n.name().to_string().starts_with(if b == "spotify" { "com.spotify." } else { "com.apple.Music." })) { return } if let Some(info) = n.userInfo() { hear(&info) } }
    }
);

fn hear(info: &NSDictionary) {
    let get = |k: &str| info.objectForKey(&NSString::from_str(k));
    let text = |k: &str| get(k).and_then(|o| o.downcast::<NSString>().ok()).map_or(String::new(), |s| s.to_string().chars().take(300).collect());
    let number = |k: &str| get(k).and_then(|o| o.downcast::<NSNumber>().ok()).map(|n| n.doubleValue()).filter(|n| n.is_finite() && *n >= 0.);
    let state = match text("Player State").as_str() { "Playing" => 1, "Paused" => 2, _ => 0 };
    let song = Song { title: text("Name"), artist: text("Artist"), album: text("Album"), by: text("Album Artist"), genre: text("Genre"), state, length: number("Total Time").or(number("Duration")).unwrap_or(0.) / 1000., ..Default::default() };
    let mut now = NOW.lock().unwrap_or_else(|e| e.into_inner());
    // A player that stops often leaves the details out.
    let before = now.take().unwrap_or_default();
    *now = Some(Song::next(&before, song, number("Playback Position")));
}

thread_local! { static LISTENER: RefCell<Option<Retained<Listener>>> = const { RefCell::new(None) }; }
/// The song right now, listening only while `want` is true. Players announce changes only, so this starts out empty.
pub fn current(mtm: MainThreadMarker, want: bool, blocked: &[String]) -> Song {
    // What a player said before it was blocked goes as well.
    { let mut b = BLOCKED.lock().unwrap_or_else(|e| e.into_inner()); if *b != blocked { *b = blocked.to_vec(); *NOW.lock().unwrap_or_else(|e| e.into_inner()) = None } }
    LISTENER.with_borrow_mut(|l| {
        let center = NSDistributedNotificationCenter::defaultCenter();
        if want && l.is_none() {
            let it: Retained<Listener> = unsafe { msg_send![Listener::alloc(mtm), init] };
            // Wallpapers run while another app is in front, so announcements must not wait for this one to be active.
            for name in ["com.apple.Music.playerInfo", "com.spotify.client.PlaybackStateChanged"] {
                unsafe { center.addObserver_selector_name_object_suspensionBehavior(&it, sel!(heard:), Some(&NSString::from_str(name)), None, NSNotificationSuspensionBehavior::DeliverImmediately) }
            }
            *l = Some(it);
        } else if !want { if let Some(it) = l.take() { unsafe { center.removeObserver(&it) } *NOW.lock().unwrap_or_else(|e| e.into_inner()) = None; } }
    });
    if want { NOW.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default() } else { Song::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn keeps_its_place_in_a_song() {
        let a = Song::next(&Song::default(), Song { title: "a".into(), state: 1, length: 100., ..Default::default() }, Some(40.));
        let b = Song::next(&a, Song { title: "a".into(), state: 2, length: 100., ..Default::default() }, None);
        assert!((b.at() - 40.).abs() < 1. && b.turn == 2);
        let c = Song::next(&b, Song { title: "b".into(), state: 1, length: 50., ..Default::default() }, None);
        assert!(c.at() < 1.);
        assert_eq!(Song { position: 80., length: 50., ..Default::default() }.at(), 50.);
    }
    #[test] fn reads_an_announcement() {
        let keys = ["Name", "Artist", "Player State"].map(NSString::from_str); let vals = ["Song \"x\"", "Someone", "Playing"].map(NSString::from_str);
        let d = NSDictionary::from_retained_objects(&[&*keys[0], &*keys[1], &*keys[2]], &vals.map(|v| v));
        hear(unsafe { &*(Retained::as_ptr(&d) as *const NSDictionary) });
        let s = NOW.lock().unwrap().clone().unwrap();
        assert_eq!((s.title.as_str(), s.artist.as_str(), s.state), ("Song \"x\"", "Someone", 1));
    }
}
