//! Rasterises scene text with the system font, white on clear, so the layer colour can tint it.
use anyhow::{anyhow, Result};
use objc2::{rc::Retained, runtime::AnyObject, AnyThread};
use objc2_app_kit::*;
use objc2_foundation::*;

pub struct Bitmap { pub w: usize, pub h: usize, pub px: Vec<u8> }

/// The engine rasterises text at 300 dots per inch.
const PIXELS_PER_POINT: f64 = 300. / 72.;

#[link(name = "CoreText", kind = "framework")]
extern "C" { fn CTFontManagerCreateFontDescriptorFromData(data: *const NSData) -> *mut NSFontDescriptor; }

#[derive(Clone, Default)]
pub struct Style { face: Option<Retained<NSFontDescriptor>>, system: Option<String>, pub align: f32, pub wrap: Option<f32> }
impl Style {
    /// `file` holds a font shipped with the wallpaper; otherwise the name of a system font is used.
    pub fn new(name: &str, file: Option<Vec<u8>>, align: f32, wrap: Option<f32>) -> Self {
        let face = file.and_then(|f| unsafe { Retained::from_raw(CTFontManagerCreateFontDescriptorFromData(&*NSData::with_bytes(&f))) });
        Self { face, system: name.strip_prefix("systemfont_").map(|n| n.replace('_', " ")), align, wrap }
    }
    fn font(&self, size: f64) -> Retained<NSFont> {
        self.face.as_ref().and_then(|f| NSFont::fontWithDescriptor_size(f, size))
            .or_else(|| self.system.as_ref().and_then(|n| NSFont::fontWithName_size(&NSString::from_str(n), size)))
            .unwrap_or_else(|| NSFont::systemFontOfSize(size))
    }
}

pub fn draw(text: &str, points: f32, style: &Style) -> Result<Bitmap> {
    unsafe {
        let (font, white, para) = (style.font((points as f64 * PIXELS_PER_POINT).clamp(4.0, 1500.0)), NSColor::whiteColor(), NSMutableParagraphStyle::new());
        para.setAlignment(if style.align < 0. { NSTextAlignment::Left } else if style.align > 0. { NSTextAlignment::Right } else { NSTextAlignment::Center });
        let attrs: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_slices(&[NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName], &[font.as_ref() as &AnyObject, white.as_ref() as &AnyObject, para.as_ref() as &AnyObject]);
        let s = NSAttributedString::initWithString_attributes(NSAttributedString::alloc(), &NSString::from_str(text), Some(&attrs));
        let room = NSSize::new(style.wrap.map_or(4096., |w| w.clamp(16., 4096.) as f64), 4096.);
        let size = s.boundingRectWithSize_options_context(room, NSStringDrawingOptions::UsesLineFragmentOrigin, None).size;
        let (w, h) = ((size.width.ceil() as usize + 2).clamp(1, 4096), (size.height.ceil() as usize).clamp(1, 4096));
        let rep = NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), w as isize, h as isize, 8, 4, true, false, NSDeviceRGBColorSpace, (w * 4) as isize, 32).ok_or_else(|| anyhow!("Could not draw text"))?;
        let ctx = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep).ok_or_else(|| anyhow!("Could not draw text"))?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&ctx));
        s.drawWithRect_options_context(NSRect::new(NSPoint::new(0., 0.), NSSize::new(w as f64, h as f64)), NSStringDrawingOptions::UsesLineFragmentOrigin, None);
        ctx.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();
        let mut px = std::slice::from_raw_parts(rep.bitmapData(), w * h * 4).to_vec();
        // Coverage lives in alpha; full white elsewhere avoids dark fringes when blending.
        for p in px.chunks_exact_mut(4) { p[0] = 255; p[1] = 255; p[2] = 255 }
        Ok(Bitmap { w, h, px })
    }
}

pub fn clock() -> String {
    let f = NSDateFormatter::new();
    f.setDateFormat(Some(ns_string!("HH:mm")));
    f.stringFromDate(&NSDate::now()).to_string()
}

#[cfg(test)]
mod tests {
    #[test] fn draws_visible_text() {
        let b = super::draw("Hi", 10.0, &Default::default()).unwrap();
        assert!(b.w > 20 && b.h > 30 && b.px.chunks_exact(4).any(|p| p[3] > 200) && b.px.chunks_exact(4).any(|p| p[3] == 0));
    }
}
