//! Hears what the Mac is playing so wallpapers can move with it. Only runs while the setting is on and a
//! wallpaper that uses sound is showing. Samples stay in a short in-memory buffer and are never stored or sent.
use anyhow::{bail, Result};
use objc2::{rc::Retained, runtime::AnyObject, AnyThread};
use objc2_core_audio::*;
use objc2_core_audio_types::{AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
use std::{f32::consts::PI, ffi::{c_void, CStr}, ptr::NonNull, sync::{atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed}, Mutex}};

pub const BANDS: usize = 64;
/// Left and right channel levels from 0 to 1, lowest pitch first.
pub type Levels = [[f32; BANDS]; 2];
pub const SILENCE: Levels = [[0.; BANDS]; 2];

const N: usize = 2048;
static RING: [[AtomicU32; N]; 2] = [const { [const { AtomicU32::new(0) }; N] }; 2];
static AT: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C-unwind" fn hear(_: AudioObjectID, _: NonNull<AudioTimeStamp>, input: NonNull<AudioBufferList>, _: NonNull<AudioTimeStamp>, _: NonNull<AudioBufferList>, _: NonNull<AudioTimeStamp>, _: *mut c_void) -> i32 {
    // Runs on the system's audio thread, so it only copies numbers.
    let list = input.as_ref();
    let buffers = std::slice::from_raw_parts(list.mBuffers.as_ptr(), list.mNumberBuffers as usize);
    let Some(first) = buffers.first().filter(|b| !b.mData.is_null()) else { return 0 };
    let step = first.mNumberChannels.max(1) as usize;
    let count = first.mDataByteSize as usize / 4 / step;
    let second = buffers.get(1).filter(|b| step == 1 && !b.mData.is_null() && b.mDataByteSize == first.mDataByteSize);
    let (left, at) = (first.mData as *const f32, AT.load(Relaxed));
    for i in 0..count {
        let l = *left.add(i * step);
        let r = if step > 1 { *left.add(i * step + 1) } else { second.map_or(l, |b| *(b.mData as *const f32).add(i)) };
        RING[0][(at + i) % N].store(l.to_bits(), Relaxed); RING[1][(at + i) % N].store(r.to_bits(), Relaxed);
    }
    AT.store(at.wrapping_add(count), Relaxed);
    0
}

struct Ear { tap: AudioObjectID, device: AudioObjectID, call: AudioDeviceIOProcID, rate: f32 }
// The handles are plain numbers and a token that Core Audio accepts from any thread.
unsafe impl Send for Ear {}

impl Ear {
    fn open() -> Result<Self> {
        unsafe {
            let what = CATapDescription::initStereoGlobalTapButExcludeProcesses(CATapDescription::alloc(), &NSArray::new());
            what.setPrivate(true);
            let mut ear = Ear { tap: 0, device: 0, call: None, rate: 48000. };
            let ok = |code: i32, step: &str| if code == 0 { Ok(()) } else { bail!("macOS did not allow listening to sound ({step}, code {code})") };
            ok(AudioHardwareCreateProcessTap(Some(&what), &mut ear.tap), "tap")?;
            let mut format: AudioStreamBasicDescription = std::mem::zeroed();
            let (mut size, mut which) = (std::mem::size_of_val(&format) as u32, AudioObjectPropertyAddress { mSelector: kAudioTapPropertyFormat, mScope: kAudioObjectPropertyScopeGlobal, mElement: 0 });
            if AudioObjectGetPropertyData(ear.tap, NonNull::from(&mut which), 0, std::ptr::null(), NonNull::from(&mut size), NonNull::from(&mut format).cast()) == 0 && format.mSampleRate > 0. { ear.rate = format.mSampleRate as f32 }
            let key = |k: &CStr| NSString::from_str(k.to_str().unwrap_or_default());
            let any = |s: &str| -> Retained<AnyObject> { Retained::into_super(Retained::into_super(NSString::from_str(s))) };
            let yes = || -> Retained<AnyObject> { Retained::cast_unchecked(NSNumber::new_bool(true)) };
            let dict = |pairs: Vec<(Retained<NSString>, Retained<AnyObject>)>| {
                let (k, v): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
                NSDictionary::from_retained_objects(&k.iter().map(|k| &**k).collect::<Vec<_>>(), &v)
            };
            let tap = dict(vec![(key(kAudioSubTapUIDKey), any(&what.UUID().UUIDString().to_string())), (key(kAudioSubTapDriftCompensationKey), yes())]);
            let device = dict(vec![(key(kAudioAggregateDeviceNameKey), any("Driftpane sound levels")), (key(kAudioAggregateDeviceUIDKey), any(&format!("app.driftpane.levels.{}", std::process::id()))),
                (key(kAudioAggregateDeviceIsPrivateKey), yes()), (key(kAudioAggregateDeviceTapAutoStartKey), yes()), (key(kAudioAggregateDeviceTapListKey), Retained::cast_unchecked(NSArray::from_retained_slice(&[tap])))]);
            // NSDictionary and CFDictionary are the same object to the system.
            ok(AudioHardwareCreateAggregateDevice(&*(Retained::as_ptr(&device).cast()), NonNull::from(&mut ear.device)), "device")?;
            ok(AudioDeviceCreateIOProcID(ear.device, Some(hear), std::ptr::null_mut(), NonNull::from(&mut ear.call)), "callback")?;
            ok(AudioDeviceStart(ear.device, ear.call), "start")?;
            Ok(ear)
        }
    }
}
impl Drop for Ear {
    fn drop(&mut self) {
        unsafe {
            if self.call.is_some() { AudioDeviceStop(self.device, self.call); AudioDeviceDestroyIOProcID(self.device, self.call); }
            if self.device != 0 { AudioHardwareDestroyAggregateDevice(self.device); }
            if self.tap != 0 { AudioHardwareDestroyProcessTap(self.tap); }
        }
        for s in RING.iter().flatten() { s.store(0, Relaxed) }
    }
}

enum State { Off, Opening, On(Ear, Box<Levels>), Failed }
static STATE: Mutex<State> = Mutex::new(State::Off);

/// Call once per frame. Starts or stops listening to match `want` and returns the current levels.
pub fn levels(want: bool) -> Levels {
    let mut state = STATE.lock().unwrap();
    match (&mut *state, want) {
        (State::Off, true) => {
            *state = State::Opening;
            // macOS may hold this call until the person answers its permission question.
            std::thread::spawn(|| {
                let next = match Ear::open() { Ok(e) => State::On(e, Box::new(SILENCE)), Err(e) => { eprintln!("sound: {e:#}"); State::Failed } };
                *STATE.lock().unwrap() = next;
            });
            SILENCE
        }
        (State::On(ear, now), true) => {
            let at = AT.load(Relaxed);
            for (ch, ring) in RING.iter().enumerate() {
                let samples: Vec<f32> = (0..N).map(|i| f32::from_bits(ring[(at + i) % N].load(Relaxed))).collect();
                for (old, new) in now[ch].iter_mut().zip(analyse(&samples, ear.rate)) { *old += (new - *old) * if new > *old { 0.7 } else { 0.25 } }
            }
            **now
        }
        (State::On(..) | State::Failed, false) => {
            if let State::On(ear, _) = std::mem::replace(&mut *state, State::Off) { std::thread::spawn(move || drop(ear)); }
            SILENCE
        }
        _ => SILENCE,
    }
}

/// Splits samples into bands spaced the way pitch is heard.
fn analyse(samples: &[f32], rate: f32) -> [f32; BANDS] {
    let (mut re, mut im): (Vec<f32>, Vec<f32>) = (samples.iter().enumerate().map(|(i, s)| s * (0.5 - 0.5 * (2. * PI * i as f32 / N as f32).cos())).collect(), vec![0.; N]);
    fft(&mut re, &mut im);
    let mag = |i: usize| re[i].hypot(im[i]) * 4. / N as f32;
    let edge = |b: usize| 30. * (16000f32 / 30.).powf(b as f32 / BANDS as f32) * N as f32 / rate;
    std::array::from_fn(|b| {
        let (lo, hi) = (edge(b), edge(b + 1));
        // Low bands are narrower than one step of the transform, so they read between two steps.
        let peak = if hi - lo < 1. { let (i, f) = (lo as usize, lo.fract()); mag(i) * (1. - f) + mag(i + 1) * f } else { (lo as usize..=(hi as usize).min(N / 2 - 1)).map(mag).fold(0., f32::max) };
        // High pitches carry less energy, so they get a gentle lift.
        ((20. * (peak + 1e-7).log10() + 50. + 12. * b as f32 / BANDS as f32) / 50.).clamp(0., 1.)
    })
}

fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n { let mut bit = n >> 1; while j & bit != 0 { j ^= bit; bit >>= 1 } j |= bit; if i < j { re.swap(i, j); im.swap(i, j) } }
    let mut len = 2;
    while len <= n {
        for start in (0..n).step_by(len) { for k in 0..len / 2 {
            let (s, c) = (-2. * PI * k as f32 / len as f32).sin_cos();
            let (a, b) = (start + k, start + k + len / 2);
            let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
            re[b] = re[a] - x; im[b] = im[a] - y; re[a] += x; im[a] += y;
        } }
        len *= 2;
    }
}

/// Averages the bands down to the 16, 32 or 64 a wallpaper asked for.
pub fn narrow(all: &[f32; BANDS], n: usize) -> Vec<f32> { all.chunks(BANDS / n.clamp(1, BANDS)).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect() }

#[cfg(test)]
mod tests {
    use super::*;
    fn tone(hz: f32, loud: f32) -> [f32; BANDS] { analyse(&(0..N).map(|i| (2. * PI * hz * i as f32 / 48000.).sin() * loud).collect::<Vec<_>>(), 48000.) }
    #[test] fn finds_pitch_and_loudness() {
        let peak = |l: &[f32; BANDS]| l.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
        for hz in [100f32, 1000., 8000.] {
            let want = ((hz / 30.).ln() / (16000f32 / 30.).ln() * BANDS as f32) as isize;
            let got = peak(&tone(hz, 0.05)) as isize;
            assert!((got - want).abs() <= 2, "{hz} Hz landed in band {got}, expected {want}");
        }
        assert!(tone(1000., 0.2)[peak(&tone(1000., 0.02))] > tone(1000., 0.02)[peak(&tone(1000., 0.02))]);
        assert_eq!(tone(1000., 0.), [0.; BANDS]);
        assert_eq!(narrow(&[0.5; BANDS], 16), vec![0.5; 16]);
    }
}
