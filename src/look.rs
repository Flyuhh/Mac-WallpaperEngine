//! How one wallpaper is shown: its own speed, fit, direction and colours, over the settings for all of them.
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Look { /** Nothing means the setting for all wallpapers. */ pub rate: Option<f32>, pub fit: Option<String>, pub flip: bool, /** "", "gray", "sepia" or "invert". */ pub filter: String, pub brightness: f32, pub contrast: f32, pub saturation: f32, /** In degrees. */ pub hue: f32 }
impl Default for Look { fn default() -> Self { Self { rate: None, fit: None, flip: false, filter: String::new(), brightness: 1., contrast: 1., saturation: 1., hue: 0. } } }

/// Three rows that make a new red, green and blue out of the old ones and a constant.
pub type Colors = [[f32; 4]; 3];
pub const PLAIN: Colors = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]];
fn then(a: Colors, b: Colors) -> Colors { std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| b[r][k] * a[k][c]).sum::<f32>() + if c == 3 { b[r][3] } else { 0. })) }

impl Look {
    /// The same steps, in the same order, as `css`, with the formulas that web pages use.
    pub fn colors(&self) -> Colors {
        let mut m = match self.filter.as_str() {
            "gray" => saturate(0.),
            "sepia" => [[0.393, 0.769, 0.189, 0.], [0.349, 0.686, 0.168, 0.], [0.272, 0.534, 0.131, 0.]],
            "invert" => [[-1., 0., 0., 1.], [0., -1., 0., 1.], [0., 0., -1., 1.]],
            _ => PLAIN,
        };
        if self.hue != 0. {
            let (s, c) = self.hue.to_radians().sin_cos();
            m = then(m, [[0.213 + c * 0.787 - s * 0.213, 0.715 - c * 0.715 - s * 0.715, 0.072 - c * 0.072 + s * 0.928, 0.],
                [0.213 - c * 0.213 + s * 0.143, 0.715 + c * 0.285 + s * 0.14, 0.072 - c * 0.072 - s * 0.283, 0.],
                [0.213 - c * 0.213 - s * 0.787, 0.715 - c * 0.715 + s * 0.715, 0.072 + c * 0.928 + s * 0.072, 0.]]);
        }
        if self.saturation != 1. { m = then(m, saturate(self.saturation)) }
        let scale = |k: f32, add: f32| -> Colors { std::array::from_fn(|r| std::array::from_fn(|c| if c == 3 { add } else if r == c { k } else { 0. })) };
        if self.brightness != 1. { m = then(m, scale(self.brightness, 0.)) }
        if self.contrast != 1. { m = then(m, scale(self.contrast, 0.5 - 0.5 * self.contrast)) }
        m
    }
    pub fn css(&self) -> String {
        let filter = match self.filter.as_str() { "gray" => "grayscale(1) ", "sepia" => "sepia(1) ", "invert" => "invert(1) ", _ => "" };
        if self.colors() == PLAIN { return "none".into() }
        format!("{filter}hue-rotate({}deg) saturate({}) brightness({}) contrast({})", self.hue, self.saturation, self.brightness, self.contrast)
    }
}
fn saturate(s: f32) -> Colors {
    let w = [0.213, 0.715, 0.072];
    std::array::from_fn(|r| std::array::from_fn(|c| if c == 3 { 0. } else { w[c] * (1. - s) + if r == c { s } else { 0. } }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn paint(l: &Look, p: [f32; 3]) -> [f32; 3] { let m = l.colors(); std::array::from_fn(|r| (0..3).map(|c| m[r][c] * p[c]).sum::<f32>() + m[r][3]) }
    fn near(a: [f32; 3], b: [f32; 3]) -> bool { (0..3).all(|i| (a[i] - b[i]).abs() < 0.01) }
    #[test] fn colours_change_as_asked() {
        let p = [0.2, 0.6, 0.4];
        assert_eq!(Look::default().colors(), PLAIN); assert_eq!(Look::default().css(), "none");
        let gray = paint(&Look { filter: "gray".into(), ..Default::default() }, p); assert!((gray[0] - gray[1]).abs() < 1e-4 && (gray[1] - gray[2]).abs() < 1e-4);
        assert!(near(paint(&Look { filter: "invert".into(), ..Default::default() }, p), [0.8, 0.4, 0.6]));
        assert!(near(paint(&Look { brightness: 0.5, ..Default::default() }, p), [0.1, 0.3, 0.2]));
        assert!(near(paint(&Look { contrast: 0., ..Default::default() }, p), [0.5; 3]));
        assert!(near(paint(&Look { hue: 360., ..Default::default() }, p), p));
        // Turning the hue leaves greys alone, and steps add up in order.
        assert!(near(paint(&Look { hue: 90., ..Default::default() }, [0.5; 3]), [0.5; 3]));
        assert!(near(paint(&Look { filter: "invert".into(), brightness: 0.5, ..Default::default() }, p), [0.4, 0.2, 0.3]));
    }
    #[test] fn settings_may_be_missing() { let l: Look = serde_json::from_str(r#"{"flip":true}"#).unwrap(); assert!(l.flip && l.brightness == 1. && l.rate.is_none()); }
}
