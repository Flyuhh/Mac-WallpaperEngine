//! Plays an MP4 stored inside a scene texture and hands over its frames as pixels.
use anyhow::{anyhow, bail, Result};
use objc2::{rc::Retained, runtime::AnyObject, AnyThread, MainThreadMarker};
use objc2_av_foundation::*;
use objc2_core_video::*;
use objc2_foundation::*;
use std::{path::PathBuf, sync::atomic::{AtomicU32, Ordering}};

pub struct Clip { player: Retained<AVPlayer>, item: Retained<AVPlayerItem>, output: Retained<AVPlayerItemVideoOutput>, file: PathBuf }
const BGRA: u32 = 0x4247_5241;

impl Clip {
    pub fn open(data: &[u8]) -> Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let mtm = MainThreadMarker::new().ok_or_else(|| anyhow!("Video textures need the main thread"))?;
        let file = std::env::temp_dir().join(format!("driftpane-{}-{}.mp4", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&file, data)?;
        unsafe {
            let format = NSNumber::new_u32(BGRA);
            let settings: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_slices(&[ns_string!("PixelFormatType")], &[format.as_ref() as &AnyObject]);
            let output = AVPlayerItemVideoOutput::initWithPixelBufferAttributes(AVPlayerItemVideoOutput::alloc(), Some(&settings));
            let item = AVPlayerItem::playerItemWithURL(&NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy())), mtm);
            item.addOutput(&output);
            let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
            player.setMuted(true);
            player.setPreventsDisplaySleepDuringVideoPlayback(false);
            player.setActionAtItemEnd(AVPlayerActionAtItemEnd::None);
            player.play();
            Ok(Self { player, item, output, file })
        }
    }

    /// The newest frame as tightly packed BGRA, or nothing if it hasn't changed.
    pub fn frame(&self) -> Option<(usize, usize, Vec<u8>)> {
        unsafe {
            let (now, end) = (self.item.currentTime(), self.item.duration());
            if end.seconds() > 0.0 && now.seconds() >= end.seconds() - 0.02 { self.player.seekToTime(objc2_core_media::kCMTimeZero); }
            if !self.output.hasNewPixelBufferForItemTime(now) { return None }
            let b = self.output.copyPixelBufferForItemTime_itemTimeForDisplay(now, std::ptr::null_mut())?;
            read(&b).ok()
        }
    }
    pub fn run(&self, on: bool) { unsafe { if on { self.player.play() } else { self.player.pause() } } }
}
impl Drop for Clip { fn drop(&mut self) { unsafe { self.player.pause() } let _ = std::fs::remove_file(&self.file); } }

unsafe fn read(b: &CVPixelBuffer) -> Result<(usize, usize, Vec<u8>)> {
    let ro = CVPixelBufferLockFlags::ReadOnly;
    if CVPixelBufferLockBaseAddress(b, ro) != 0 { bail!("Could not read the video frame") }
    let (w, h, stride, base) = (CVPixelBufferGetWidth(b), CVPixelBufferGetHeight(b), CVPixelBufferGetBytesPerRow(b), CVPixelBufferGetBaseAddress(b) as *const u8);
    let out = if base.is_null() || stride < w * 4 { None } else { Some((0..h).flat_map(|y| std::slice::from_raw_parts(base.add(y * stride), w * 4).iter().copied()).collect()) };
    CVPixelBufferUnlockBaseAddress(b, ro);
    out.map(|px| (w, h, px)).ok_or_else(|| anyhow!("The video frame was empty"))
}
