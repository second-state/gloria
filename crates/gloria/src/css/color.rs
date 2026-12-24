//! Colors: CSS Color 4 (the color functions and the color spaces) and CSS Color 5 (`color-mix()` and the
//! relative color syntax).
//!
//! The conversion code follows the sample code of CSS Color 4, section 18 ("Sample code for Color
//! Conversions", the file `conversions.js` of the specification). The matrices are copied from that file.
//!
//! The display list has sRGB colors with 8 bits for each channel. `AbsColor::to_color` makes such a color:
//! a color that is not in the sRGB gamut goes through the gamut mapping of CSS Color 4, section 13.2.

use super::math::{self, Fun};
use super::values::PR;
use super::MAX_NESTING;
use crate::geom::Color;
use cssparser::{Parser, Token};
use crate::count::Kept;

/// A color space. `Hsl` and `Hwb` are forms of sRGB: a color is not stored in them, but `color-mix()` can
/// interpolate in them and a relative color can read their channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    Srgb,
    SrgbLinear,
    DisplayP3,
    DisplayP3Linear,
    A98Rgb,
    ProphotoRgb,
    Rec2020,
    XyzD50,
    XyzD65,
    Lab,
    Lch,
    Oklab,
    Oklch,
    /// The hue in degrees, the saturation and the lightness from 0 to 100.
    Hsl,
    /// The hue in degrees, the whiteness and the blackness from 0 to 100.
    Hwb,
}

type M3 = [[f64; 3]; 3];

const LIN_SRGB_TO_XYZ: M3 = [
    [506752.0 / 1228815.0, 87881.0 / 245763.0, 12673.0 / 70218.0],
    [87098.0 / 409605.0, 175762.0 / 245763.0, 12673.0 / 175545.0],
    [7918.0 / 409605.0, 87881.0 / 737289.0, 1001167.0 / 1053270.0],
];
const XYZ_TO_LIN_SRGB: M3 = [
    [12831.0 / 3959.0, -329.0 / 214.0, -1974.0 / 3959.0],
    [-851781.0 / 878810.0, 1648619.0 / 878810.0, 36519.0 / 878810.0],
    [705.0 / 12673.0, -2585.0 / 12673.0, 705.0 / 667.0],
];
const LIN_P3_TO_XYZ: M3 = [
    [608311.0 / 1250200.0, 189793.0 / 714400.0, 198249.0 / 1000160.0],
    [35783.0 / 156275.0, 247089.0 / 357200.0, 198249.0 / 2500400.0],
    [0.0, 32229.0 / 714400.0, 5220557.0 / 5000800.0],
];
const XYZ_TO_LIN_P3: M3 = [
    [446124.0 / 178915.0, -333277.0 / 357830.0, -72051.0 / 178915.0],
    [-14852.0 / 17905.0, 63121.0 / 35810.0, 423.0 / 17905.0],
    [11844.0 / 330415.0, -50337.0 / 660830.0, 316169.0 / 330415.0],
];
const LIN_PROPHOTO_TO_XYZ: M3 = [
    [0.797_766_644_900_642_3, 0.135_181_297_400_533_08, 0.031_347_734_128_392_2],
    [0.288_074_828_819_401_3, 0.711_835_234_241_873, 0.000_089_936_938_725_64],
    [0.0, 0.0, 0.825_104_602_510_460_2],
];
const XYZ_TO_LIN_PROPHOTO: M3 = [
    [1.345_786_881_647_158_3, -0.255_572_087_379_794_64, -0.051_101_864_975_545_26],
    [-0.544_630_705_124_901_9, 1.508_247_742_845_146_8, 0.020_527_447_436_421_39],
    [0.0, 0.0, 1.211_967_545_638_945_2],
];
const LIN_A98_TO_XYZ: M3 = [
    [573536.0 / 994567.0, 263643.0 / 1420810.0, 187206.0 / 994567.0],
    [591459.0 / 1989134.0, 6239551.0 / 9945670.0, 374412.0 / 4972835.0],
    [53769.0 / 1989134.0, 351524.0 / 4972835.0, 4929758.0 / 4972835.0],
];
const XYZ_TO_LIN_A98: M3 = [
    [1829569.0 / 896150.0, -506331.0 / 896150.0, -308931.0 / 896150.0],
    [-851781.0 / 878810.0, 1648619.0 / 878810.0, 36519.0 / 878810.0],
    [16779.0 / 1248040.0, -147721.0 / 1248040.0, 1266979.0 / 1248040.0],
];
const LIN_2020_TO_XYZ: M3 = [
    [63426534.0 / 99577255.0, 20160776.0 / 139408157.0, 47086771.0 / 278816314.0],
    [26158966.0 / 99577255.0, 472592308.0 / 697040785.0, 8267143.0 / 139408157.0],
    [0.0, 19567812.0 / 697040785.0, 295819943.0 / 278816314.0],
];
const XYZ_TO_LIN_2020: M3 = [
    [30757411.0 / 17917100.0, -6372589.0 / 17917100.0, -4539589.0 / 17917100.0],
    [-19765991.0 / 29648200.0, 47925759.0 / 29648200.0, 467509.0 / 29648200.0],
    [792561.0 / 44930125.0, -1921689.0 / 44930125.0, 42328811.0 / 44930125.0],
];
/// The Bradford chromatic adaptation.
const D65_TO_D50: M3 = [
    [1.047_929_792_544_996_9, 0.022_946_870_601_609_652, -0.050_192_266_289_205_24],
    [0.029_627_808_770_055_99, 0.990_434_426_753_879_9, -0.017_073_799_063_418_826],
    [-0.009_243_040_646_204_504, 0.015_055_191_490_298_152, 0.751_874_281_428_137_1],
];
const D50_TO_D65: M3 = [
    [0.955_473_421_488_075, -0.023_098_454_948_764_71, 0.063_259_243_200_570_72],
    [-0.028_369_709_333_863_7, 1.009_995_398_081_304_1, 0.021_041_441_191_917_323],
    [0.012_314_014_864_481_998, -0.020_507_649_298_898_964, 1.330_365_926_242_124],
];
const XYZ_TO_LMS: M3 = [
    [0.819_022_437_996_703, 0.361_906_260_052_890_4, -0.128_873_781_520_987_9],
    [0.032_983_653_932_388_5, 0.929_286_861_586_343_4, 0.036_144_666_350_642_4],
    [0.048_177_189_359_624_2, 0.264_239_531_752_730_8, 0.633_547_828_469_430_9],
];
const LMS_TO_OKLAB: M3 = [
    [0.210_454_268_309_314, 0.793_617_774_702_305_4, -0.004_072_043_011_619_3],
    [1.977_998_532_431_168_4, -2.428_592_242_048_58, 0.450_593_709_617_411],
    [0.025_904_042_465_547_8, 0.782_771_712_457_529_6, -0.808_675_754_923_077_4],
];
const LMS_TO_XYZ: M3 = [
    [1.226_879_875_845_924_3, -0.557_814_994_460_217_1, 0.281_391_045_665_964_7],
    [-0.040_575_745_214_800_8, 1.112_286_803_280_317, -0.071_711_058_065_516_4],
    [-0.076_372_936_674_660_1, -0.421_493_332_402_243_2, 1.586_924_019_836_781_6],
];
const OKLAB_TO_LMS: M3 = [
    [1.0, 0.396_337_777_376_174_9, 0.215_803_757_309_913_6],
    [1.0, -0.105_561_345_815_658_6, -0.063_854_172_825_813_3],
    [1.0, -0.089_484_177_529_811_9, -1.291_485_548_019_409_2],
];
/// The white of D50, with a luminance of 1.
const D50: [f64; 3] = [0.3457 / 0.3585, 1.0, (1.0 - 0.3457 - 0.3585) / 0.3585];
const LAB_E: f64 = 216.0 / 24389.0;
const LAB_K: f64 = 24389.0 / 27.0;

fn mul(m: &M3, v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// The transfer function of sRGB, from the encoded value to the linear value. A negative value keeps its sign.
pub(crate) fn srgb_to_linear(v: f64) -> f64 {
    let a = v.abs();
    if a <= 0.04045 {
        v / 12.92
    } else {
        v.signum() * ((a + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn linear_to_srgb(v: f64) -> f64 {
    let a = v.abs();
    if a > 0.0031308 {
        v.signum() * (1.055 * a.powf(1.0 / 2.4) - 0.055)
    } else {
        12.92 * v
    }
}

fn power(v: f64, e: f64) -> f64 {
    v.signum() * v.abs().powf(e)
}

fn prophoto_to_linear(v: f64) -> f64 {
    if v.abs() <= 16.0 / 512.0 {
        v / 16.0
    } else {
        power(v, 1.8)
    }
}

fn linear_to_prophoto(v: f64) -> f64 {
    if v.abs() >= 1.0 / 512.0 {
        power(v, 1.0 / 1.8)
    } else {
        16.0 * v
    }
}

fn hue_of(b: f64, a: f64) -> f64 {
    let h = b.atan2(a).to_degrees();
    if h < 0.0 {
        h + 360.0
    } else {
        h
    }
}

fn to_polar(c: [f64; 3]) -> [f64; 3] {
    [c[0], c[1].hypot(c[2]), hue_of(c[2], c[1])]
}

fn from_polar(c: [f64; 3]) -> [f64; 3] {
    let h = c[2].to_radians();
    [c[0], c[1] * h.cos(), c[1] * h.sin()]
}

/// `hslToRgb` of the specification. The saturation and the lightness are from 0 to 100.
fn hsl_to_srgb(c: [f64; 3]) -> [f64; 3] {
    let (hue, sat, light) = (if c[0].is_finite() { c[0].rem_euclid(360.0) } else { 0.0 }, c[1] / 100.0, c[2] / 100.0);
    let f = |n: f64| {
        let k = (n + hue / 30.0) % 12.0;
        let a = sat * light.min(1.0 - light);
        light - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [f(0.0), f(8.0), f(4.0)]
}

/// `rgbToHsl` of the specification. A color without a hue has a hue of zero.
fn srgb_to_hsl(c: [f64; 3]) -> [f64; 3] {
    let [red, green, blue] = c;
    let max = red.max(green).max(blue);
    let min = red.min(green).min(blue);
    let (mut hue, mut sat, light) = (0.0, 0.0, (min + max) / 2.0);
    let d = max - min;
    if d != 0.0 {
        sat = if light == 0.0 || light == 1.0 { 0.0 } else { (max - light) / light.min(1.0 - light) };
        hue = if max == red {
            (green - blue) / d + if green < blue { 6.0 } else { 0.0 }
        } else if max == green {
            (blue - red) / d + 2.0
        } else {
            (red - green) / d + 4.0
        };
        hue *= 60.0;
    }
    // A color that is far out of the gamut can give a negative saturation.
    if sat < 0.0 {
        hue += 180.0;
        sat = sat.abs();
    }
    if hue >= 360.0 {
        hue -= 360.0;
    }
    [hue, sat * 100.0, light * 100.0]
}

fn hwb_to_srgb(c: [f64; 3]) -> [f64; 3] {
    let (white, black) = (c[1] / 100.0, c[2] / 100.0);
    if white + black >= 1.0 {
        let gray = white / (white + black);
        return [gray, gray, gray];
    }
    hsl_to_srgb([c[0], 100.0, 50.0]).map(|v| v * (1.0 - white - black) + white)
}

fn srgb_to_hwb(c: [f64; 3]) -> [f64; 3] {
    let hsl = srgb_to_hsl(c);
    let white = c[0].min(c[1]).min(c[2]);
    let black = 1.0 - c[0].max(c[1]).max(c[2]);
    [hsl[0], white * 100.0, black * 100.0]
}

fn xyz_d50_to_lab(xyz: [f64; 3]) -> [f64; 3] {
    let f = |i: usize| {
        let v = xyz[i] / D50[i];
        if v > LAB_E {
            v.cbrt()
        } else {
            (LAB_K * v + 16.0) / 116.0
        }
    };
    let (fx, fy, fz) = (f(0), f(1), f(2));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

fn lab_to_xyz_d50(lab: [f64; 3]) -> [f64; 3] {
    let f1 = (lab[0] + 16.0) / 116.0;
    let f0 = lab[1] / 500.0 + f1;
    let f2 = f1 - lab[2] / 200.0;
    let x = if f0.powi(3) > LAB_E { f0.powi(3) } else { (116.0 * f0 - 16.0) / LAB_K };
    let y = if lab[0] > LAB_K * LAB_E { ((lab[0] + 16.0) / 116.0).powi(3) } else { lab[0] / LAB_K };
    let z = if f2.powi(3) > LAB_E { f2.powi(3) } else { (116.0 * f2 - 16.0) / LAB_K };
    [x * D50[0], y * D50[1], z * D50[2]]
}

impl Space {
    /// The space with rectangular coordinates of which this space is a form.
    fn base(self) -> Space {
        match self {
            Space::Hsl | Space::Hwb => Space::Srgb,
            Space::Lch => Space::Lab,
            Space::Oklch => Space::Oklab,
            s => s,
        }
    }

    /// The index of the hue, for a space with a hue.
    fn hue_index(self) -> Option<usize> {
        match self {
            Space::Hsl | Space::Hwb => Some(0),
            Space::Lch | Space::Oklch => Some(2),
            _ => None,
        }
    }

    /// The category of a component (CSS Color 4, section 12.2, "analogous components"). Zero is: no category.
    fn category(self, i: usize) -> u8 {
        const RED: u8 = 1;
        const LIGHTNESS: u8 = 4;
        const COLORFULNESS: u8 = 5;
        const HUE: u8 = 6;
        const A: u8 = 7;
        match self {
            Space::Hsl => [HUE, COLORFULNESS, LIGHTNESS][i],
            Space::Hwb => [HUE, 0, 0][i],
            Space::Lab | Space::Oklab => [LIGHTNESS, A, A + 1][i],
            Space::Lch | Space::Oklch => [LIGHTNESS, COLORFULNESS, HUE][i],
            // Red and x, green and y, blue and z.
            _ => RED + i as u8,
        }
    }

    fn is_rgb(self) -> bool {
        matches!(self, Space::Srgb | Space::SrgbLinear | Space::DisplayP3 | Space::DisplayP3Linear | Space::A98Rgb | Space::ProphotoRgb | Space::Rec2020)
    }

    /// The name in `color()` and in `color-mix()`.
    fn name(self) -> &'static str {
        match self {
            Space::Srgb => "srgb",
            Space::SrgbLinear => "srgb-linear",
            Space::DisplayP3 => "display-p3",
            Space::DisplayP3Linear => "display-p3-linear",
            Space::A98Rgb => "a98-rgb",
            Space::ProphotoRgb => "prophoto-rgb",
            Space::Rec2020 => "rec2020",
            Space::XyzD50 => "xyz-d50",
            Space::XyzD65 => "xyz-d65",
            Space::Lab => "lab",
            Space::Lch => "lch",
            Space::Oklab => "oklab",
            Space::Oklch => "oklch",
            Space::Hsl => "hsl",
            Space::Hwb => "hwb",
        }
    }

    fn from_name(name: &str, in_color: bool) -> Option<Space> {
        Some(match name {
            "srgb" => Space::Srgb,
            "srgb-linear" => Space::SrgbLinear,
            "display-p3" => Space::DisplayP3,
            "display-p3-linear" => Space::DisplayP3Linear,
            "a98-rgb" => Space::A98Rgb,
            "prophoto-rgb" => Space::ProphotoRgb,
            "rec2020" => Space::Rec2020,
            "xyz" | "xyz-d65" => Space::XyzD65,
            "xyz-d50" => Space::XyzD50,
            "lab" if !in_color => Space::Lab,
            "lch" if !in_color => Space::Lch,
            "oklab" if !in_color => Space::Oklab,
            "oklch" if !in_color => Space::Oklch,
            "hsl" if !in_color => Space::Hsl,
            "hwb" if !in_color => Space::Hwb,
            _ => return None,
        })
    }
}

/// Changes the coordinates of a base space to CIE XYZ with the white of D65.
fn to_xyz(space: Space, c: [f64; 3]) -> [f64; 3] {
    match space {
        Space::Srgb => mul(&LIN_SRGB_TO_XYZ, c.map(srgb_to_linear)),
        Space::SrgbLinear => mul(&LIN_SRGB_TO_XYZ, c),
        Space::DisplayP3 => mul(&LIN_P3_TO_XYZ, c.map(srgb_to_linear)),
        Space::DisplayP3Linear => mul(&LIN_P3_TO_XYZ, c),
        Space::A98Rgb => mul(&LIN_A98_TO_XYZ, c.map(|v| power(v, 563.0 / 256.0))),
        Space::ProphotoRgb => mul(&D50_TO_D65, mul(&LIN_PROPHOTO_TO_XYZ, c.map(prophoto_to_linear))),
        Space::Rec2020 => mul(&LIN_2020_TO_XYZ, c.map(|v| power(v, 2.4))),
        Space::XyzD50 => mul(&D50_TO_D65, c),
        Space::Lab => mul(&D50_TO_D65, lab_to_xyz_d50(c)),
        Space::Oklab => mul(&LMS_TO_XYZ, mul(&OKLAB_TO_LMS, c).map(|v| v.powi(3))),
        _ => c,
    }
}

fn from_xyz(space: Space, xyz: [f64; 3]) -> [f64; 3] {
    match space {
        Space::Srgb => mul(&XYZ_TO_LIN_SRGB, xyz).map(linear_to_srgb),
        Space::SrgbLinear => mul(&XYZ_TO_LIN_SRGB, xyz),
        Space::DisplayP3 => mul(&XYZ_TO_LIN_P3, xyz).map(linear_to_srgb),
        Space::DisplayP3Linear => mul(&XYZ_TO_LIN_P3, xyz),
        Space::A98Rgb => mul(&XYZ_TO_LIN_A98, xyz).map(|v| power(v, 256.0 / 563.0)),
        Space::ProphotoRgb => mul(&XYZ_TO_LIN_PROPHOTO, mul(&D65_TO_D50, xyz)).map(linear_to_prophoto),
        Space::Rec2020 => mul(&XYZ_TO_LIN_2020, xyz).map(|v| power(v, 1.0 / 2.4)),
        Space::XyzD50 => mul(&D65_TO_D50, xyz),
        Space::Lab => xyz_d50_to_lab(mul(&D65_TO_D50, xyz)),
        Space::Oklab => mul(&LMS_TO_OKLAB, mul(&XYZ_TO_LMS, xyz).map(f64::cbrt)),
        _ => xyz,
    }
}

/// Changes the coordinates of a color from one space to another.
pub fn convert(c: [f64; 3], from: Space, to: Space) -> [f64; 3] {
    if from == to {
        return c;
    }
    let mut v = match from {
        Space::Hsl => hsl_to_srgb(c),
        Space::Hwb => hwb_to_srgb(c),
        Space::Lch | Space::Oklch => from_polar(c),
        _ => c,
    };
    if from.base() != to.base() {
        v = from_xyz(to.base(), to_xyz(from.base(), v));
    }
    match to {
        Space::Hsl => srgb_to_hsl(v),
        Space::Hwb => srgb_to_hwb(v),
        Space::Lch | Space::Oklch => to_polar(v),
        _ => v,
    }
}

/// The bit of the alpha in `AbsColor::none`.
const ALPHA: usize = 3;

/// A color with its color space. It has no `currentColor`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AbsColor {
    pub space: Space,
    pub c: [f32; 3],
    pub alpha: f32,
    /// The components that are `none`: one bit for each component, and bit 3 for the alpha. Such a component is zero.
    pub none: u8,
}

impl From<Color> for AbsColor {
    fn from(c: Color) -> AbsColor {
        AbsColor {
            space: Space::Srgb,
            c: [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0],
            alpha: c.a as f32 / 255.0,
            none: 0,
        }
    }
}

/// The number as a component: an infinite number is the largest one (CSS Values 4, section 10.12).
fn finite(v: f64) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32 }
}

impl AbsColor {
    fn new(space: Space, c: [f64; 3], alpha: f64, none: u8) -> AbsColor {
        let mut c = c.map(finite);
        // A hue is from 0 to 360.
        if matches!(space, Space::Lch | Space::Oklch) {
            c[2] = if c[2].abs() < f32::MAX { c[2].rem_euclid(360.0) } else { 0.0 };
        }
        for (i, v) in c.iter_mut().enumerate() {
            if none & (1 << i) != 0 {
                *v = 0.0;
            }
        }
        let alpha = if none & (1 << ALPHA) != 0 { 0.0 } else { finite(alpha).clamp(0.0, 1.0) };
        AbsColor { space, c, alpha, none }
    }

    fn c64(&self) -> [f64; 3] {
        self.c.map(f64::from)
    }

    fn is_none(&self, i: usize) -> bool {
        self.none & (1 << i) != 0
    }

    /// The color in another space. A component that is `none` stays `none` in the component of the same
    /// category (CSS Color 4, section 12.2).
    pub fn to_space(&self, to: Space) -> AbsColor {
        if self.space == to {
            return *self;
        }
        let mut none = self.none & (1 << ALPHA);
        for i in 0..3 {
            let category = to.category(i);
            if category != 0 && (0..3).any(|j| self.is_none(j) && self.space.category(j) == category) {
                none |= 1 << i;
            }
        }
        AbsColor::new(to, convert(self.c64(), self.space, to), self.alpha as f64, none)
    }

    /// The color for the display list: sRGB with 8 bits for each channel.
    pub fn to_color(&self) -> Color {
        let rgb = gamut_map(self);
        // `f32` gives a half (178.5) the exact value.
        let byte = |v: f64| (v as f32 * 255.0).round().clamp(0.0, 255.0) as u8;
        Color::rgba(byte(rgb[0]), byte(rgb[1]), byte(rgb[2]), byte(self.alpha as f64))
    }

    /// The serialization of the color (CSS Color 4, section 15).
    pub fn text(&self) -> String {
        let comp = |i: usize| if self.is_none(i) { "none".to_string() } else { number(self.c[i] as f64) };
        let alpha = if self.is_none(ALPHA) {
            " / none".to_string()
        } else if self.alpha >= 1.0 {
            String::new()
        } else {
            format!(" / {}", number(self.alpha as f64))
        };
        let body = format!("{} {} {}{alpha}", comp(0), comp(1), comp(2));
        match self.space {
            Space::Lab | Space::Lch | Space::Oklab | Space::Oklch => format!("{}({body})", self.space.name()),
            // Only a color with `none` has these spaces.
            Space::Hsl | Space::Hwb => {
                let comp = |i: usize| if self.is_none(i) { "none".to_string() } else { format!("{}%", number(self.c[i] as f64)) };
                let hue = if self.is_none(0) { "none".to_string() } else { number(self.c[0] as f64) };
                format!("{}({hue} {} {}{alpha})", self.space.name(), comp(1), comp(2))
            }
            space => format!("color({} {body})", space.name()),
        }
    }
}

/// A number of a color with six digits. A conversion gives a number near zero for a zero.
fn number(v: f64) -> String {
    super::serialize::number64(if v.abs() < 5.0e-6 { 0.0 } else { v })
}

/// An alpha of 8 bits as a number: two digits after the point if they give the same 8 bits, else three (CSS Color 4,
/// section 15.1).
pub(crate) fn alpha_number(a: u8) -> f64 {
    let v = f64::from(a) / 255.0;
    let short = (v * 100.0).round() / 100.0;
    if (short * 255.0).round() as u8 == a { short } else { (v * 1000.0).round() / 1000.0 }
}

/// The serialization of an sRGB color of the old forms: `rgb(r, g, b)` or `rgba(r, g, b, a)`.
pub fn legacy_text(c: Color) -> String {
    if c.a == 255 {
        format!("rgb({}, {}, {})", c.r, c.g, c.b)
    } else {
        format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, alpha_number(c.a))
    }
}

/// The color difference in Oklab.
fn delta_eok(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The sRGB coordinates of a color, in the gamut. This is the algorithm of CSS Color 4, section 13.2.2: it
/// decreases the chroma in Oklch until the clipped color has no visible difference from the color.
fn gamut_map(color: &AbsColor) -> [f64; 3] {
    let in_gamut = |rgb: &[f64; 3]| rgb.iter().all(|v| (-1.0e-5..=1.0 + 1.0e-5).contains(v));
    let clip = |rgb: [f64; 3]| rgb.map(|v| v.clamp(0.0, 1.0));
    let rgb = convert(color.c64(), color.space, Space::Srgb);
    if in_gamut(&rgb) {
        return clip(rgb);
    }
    let origin = convert(color.c64(), color.space, Space::Oklch);
    if origin[0] >= 1.0 {
        return [1.0; 3];
    }
    if origin[0] <= 0.0 {
        return [0.0; 3];
    }
    const JND: f64 = 0.02;
    const EPSILON: f64 = 0.0001;
    let rgb_of = |chroma: f64| convert([origin[0], chroma, origin[2]], Space::Oklch, Space::Srgb);
    let difference = |clipped: [f64; 3], chroma: f64| {
        delta_eok(convert(clipped, Space::Srgb, Space::Oklab), convert([origin[0], chroma, origin[2]], Space::Oklch, Space::Oklab))
    };
    let mut clipped = clip(rgb);
    if difference(clipped, origin[1]) < JND {
        return clipped;
    }
    let (mut min, mut max) = (0.0, origin[1]);
    let mut min_in_gamut = true;
    while max - min > EPSILON {
        let chroma = (min + max) / 2.0;
        let current = rgb_of(chroma);
        if min_in_gamut && in_gamut(&current) {
            min = chroma;
            continue;
        }
        clipped = clip(current);
        let e = difference(clipped, chroma);
        if e < JND {
            if JND - e < EPSILON {
                return clipped;
            }
            min_in_gamut = false;
            min = chroma;
        } else {
            max = chroma;
        }
    }
    clipped
}

// ---- The specified value ----

/// A color function with components.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Func {
    Rgb,
    Hsl,
    Hwb,
    Lab,
    Lch,
    Oklab,
    Oklch,
    /// `color()` with its color space.
    Color(Space),
}

impl Func {
    fn space(self) -> Space {
        match self {
            Func::Rgb => Space::Srgb,
            Func::Hsl => Space::Hsl,
            Func::Hwb => Space::Hwb,
            Func::Lab => Space::Lab,
            Func::Lch => Space::Lch,
            Func::Oklab => Space::Oklab,
            Func::Oklch => Space::Oklch,
            Func::Color(s) => s,
        }
    }

    /// The names of the channel keywords of a relative color.
    fn channels(self) -> [&'static str; 3] {
        match self {
            Func::Rgb => ["r", "g", "b"],
            Func::Hsl => ["h", "s", "l"],
            Func::Hwb => ["h", "w", "b"],
            Func::Lab | Func::Oklab => ["l", "a", "b"],
            Func::Lch | Func::Oklch => ["l", "c", "h"],
            Func::Color(s) if s.is_rgb() => ["r", "g", "b"],
            Func::Color(_) => ["x", "y", "z"],
        }
    }

    /// The number that 100% is for the component `i`. `None`: the component is a hue.
    fn percent_base(self, i: usize) -> Option<f64> {
        if self.space().hue_index() == Some(i) {
            return None;
        }
        Some(match self {
            Func::Rgb => 255.0,
            Func::Hsl | Func::Hwb => 100.0,
            Func::Lab => [100.0, 125.0, 125.0][i],
            Func::Lch => [100.0, 150.0, 0.0][i],
            Func::Oklab => [1.0, 0.4, 0.4][i],
            Func::Oklch => [1.0, 0.4, 0.0][i],
            Func::Color(_) => 1.0,
        })
    }

    /// The limits of the component `i` of a color that is not relative.
    fn limits(self, i: usize) -> (f64, f64) {
        let any = (f64::NEG_INFINITY, f64::INFINITY);
        match (self, i) {
            (Func::Rgb, _) => (0.0, 255.0),
            (Func::Hsl | Func::Hwb, 1 | 2) => (0.0, 100.0),
            (Func::Lab | Func::Lch, 0) => (0.0, 100.0),
            (Func::Oklab | Func::Oklch, 0) => (0.0, 1.0),
            (Func::Lch | Func::Oklch, 1) => (0.0, f64::INFINITY),
            _ => any,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    Number,
    /// A percentage as a fraction: 50% is 0.5.
    Percent,
    Degrees,
}

/// One step of a component expression in postfix order. A list of steps has no recursion: a long `calc()`
/// does not make a deep tree.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Push(f64, Unit),
    /// A channel keyword: the index of the channel, or 3 for `alpha`.
    Channel(u8),
    Add,
    Sub,
    Mul,
    Div,
    /// A math function (`super::math`) with the number of its arguments.
    Call(Fun, u16),
}

/// A component of a color function.
#[derive(Clone, Debug, PartialEq)]
enum Comp {
    None,
    Ops(Vec<Op>),
}

/// The largest number of steps in one component.
const MAX_OPS: usize = 256;

/// Calculates a component expression. `channels` has the values of the channel keywords.
fn run(ops: &[Op], channels: &[f64; 4]) -> PR<(f64, Unit)> {
    let mut stack: Vec<(f64, Unit)> = Vec::new();
    for op in ops {
        match *op {
            Op::Push(v, u) => stack.push((v, u)),
            Op::Channel(i) => stack.push((channels[i as usize], Unit::Number)),
            Op::Add | Op::Sub | Op::Mul | Op::Div => {
                let (b, a) = (stack.pop().ok_or(())?, stack.pop().ok_or(())?);
                stack.push(match *op {
                    Op::Add if a.1 == b.1 => (a.0 + b.0, a.1),
                    Op::Sub if a.1 == b.1 => (a.0 - b.0, a.1),
                    Op::Mul if b.1 == Unit::Number => (a.0 * b.0, a.1),
                    Op::Mul if a.1 == Unit::Number => (a.0 * b.0, b.1),
                    Op::Div if b.1 == Unit::Number => (a.0 / b.0, a.1),
                    _ => return Err(()),
                });
            }
            Op::Call(fun, n) => {
                let n = n as usize;
                if n == 0 || stack.len() < n {
                    return Err(());
                }
                let items = stack.split_off(stack.len() - n);
                let unit = items[0].1;
                let mut values: Vec<f64> = items.iter().map(|i| i.0).collect();
                let numbers = unit == Unit::Number;
                let unit = match fun {
                    _ if items.iter().any(|i| i.1 != unit) => return Err(()),
                    Fun::Min | Fun::Max | Fun::Clamp | Fun::Hypot | Fun::Abs => unit,
                    Fun::Step(_) if n == 2 || numbers => unit,
                    Fun::Sign | Fun::Progress => Unit::Number,
                    Fun::Sin | Fun::Cos | Fun::Tan if unit == Unit::Degrees => Unit::Number,
                    Fun::Sin | Fun::Cos | Fun::Tan if numbers => {
                        values[0] = values[0].to_degrees();
                        unit
                    }
                    Fun::Atan2 => Unit::Degrees,
                    Fun::Asin | Fun::Acos | Fun::Atan if numbers => Unit::Degrees,
                    Fun::Pow | Fun::Sqrt | Fun::Log | Fun::Exp if numbers => unit,
                    _ => return Err(()),
                };
                stack.push((math::calculate(fun, &values), unit));
            }
        }
    }
    match stack.as_slice() {
        [(v, unit)] => Ok((if v.is_nan() { 0.0 } else { *v }, *unit)),
        _ => Err(()),
    }
}

/// A relative color: `rgb(from <color> ...)` and the other functions with `from`.
#[derive(Clone, Debug, PartialEq)]
pub struct Relative {
    origin: Node,
    func: Func,
    comps: [Comp; 3],
    /// `None`: the alpha of the origin color.
    alpha: Option<Comp>,
}

/// The color space and the hue method of `color-mix()` and of a gradient.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interpolation {
    space: Space,
    hue: HueMethod,
}

impl Interpolation {
    pub const SRGB: Interpolation = Interpolation { space: Space::Srgb, hue: HueMethod::Shorter };
    pub const OKLAB: Interpolation = Interpolation { space: Space::Oklab, hue: HueMethod::Shorter };

    /// Parses `in <space> [<hue method> hue]?`.
    pub fn parse(input: &mut Parser) -> PR<Interpolation> {
        input.expect_ident_matching("in").map_err(|_| ())?;
        let name = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
        let space = Space::from_name(&name, false).ok_or(())?;
        let method = |i: &mut Parser| -> PR<HueMethod> {
            let hue = match i.expect_ident().map_err(|_| ())?.to_ascii_lowercase().as_str() {
                "shorter" => HueMethod::Shorter,
                "longer" => HueMethod::Longer,
                "increasing" => HueMethod::Increasing,
                "decreasing" => HueMethod::Decreasing,
                _ => return Err(()),
            };
            i.expect_ident_matching("hue").map(|()| hue).map_err(|_| ())
        };
        let hue = input.try_parse(method).ok();
        if hue.is_some() && space.hue_index().is_none() {
            return Err(());
        }
        Ok(Interpolation { space, hue: hue.unwrap_or(HueMethod::Shorter) })
    }

    pub fn text(self) -> String {
        let hue = match self.hue {
            HueMethod::Shorter => "",
            HueMethod::Longer => " longer hue",
            HueMethod::Increasing => " increasing hue",
            HueMethod::Decreasing => " decreasing hue",
        };
        format!("in {}{hue}", self.space.name())
    }

    /// True if the colors between two equal colors are not that color.
    pub fn goes_around(self) -> bool {
        self.hue == HueMethod::Longer
    }

    /// The color between `a` (0) and `b` (1).
    pub fn mix(self, a: AbsColor, b: AbsColor, t: f64) -> AbsColor {
        let colors = [Node::Current, Node::Current];
        Mix { space: self.space, hue: self.hue, colors, weights: [1.0 - t, t], alpha_factor: 1.0 }.eval(a, b)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum HueMethod {
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

/// `color-mix()`.
#[derive(Clone, Debug, PartialEq)]
pub struct Mix {
    space: Space,
    hue: HueMethod,
    colors: [Node; 2],
    /// The weights after the normalization: their sum is 1.
    weights: [f64; 2],
    /// The factor for the alpha of the result: less than 1 if the sum of the percentages was less than 100%.
    alpha_factor: f64,
}

/// A color expression. The parser calculates each part that is a constant, so a tree that stays has
/// `currentColor`, `light-dark()`, or a system color in it. The depth of a tree is not more than `MAX_NESTING`.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Current,
    /// A system color: its value in a light and in a dark color scheme.
    System(Color, Color),
    /// `light-dark()`: the color for a light and for a dark color scheme.
    LightDark(Box<[Node; 2]>),
    /// A color. `legacy` is true for a name, a hex number, `rgb()`, `hsl()`, and `hwb()` that are not
    /// relative: such a color has the serialization `rgb(r, g, b)`.
    Abs { color: AbsColor, legacy: bool },
    Relative(Box<Relative>),
    Mix(Box<Mix>),
    /// `contrast-color()`: white or black.
    Contrast(Box<Node>),
}

impl Node {
    /// The value of the expression. `current` is the value of `currentColor`.
    pub fn eval(&self, current: AbsColor) -> AbsColor {
        match self {
            Node::Current => current,
            Node::Abs { color, .. } => *color,
            // The cascade calls `CssColor::in_scheme`: a computed style has no such node.
            Node::System(light, _) => (*light).into(),
            Node::LightDark(pair) => pair[0].eval(current),
            Node::Relative(r) => r.eval(r.origin.eval(current)),
            Node::Mix(m) => m.eval(m.colors[0].eval(current), m.colors[1].eval(current)),
            Node::Contrast(node) => contrast(node.eval(current)).into(),
        }
    }

    /// True if the value of the expression is different in a light and in a dark color scheme.
    fn has_scheme(&self) -> bool {
        match self {
            Node::System(..) | Node::LightDark(_) => true,
            Node::Current | Node::Abs { .. } => false,
            Node::Relative(r) => r.origin.has_scheme(),
            Node::Mix(m) => m.colors.iter().any(Node::has_scheme),
            Node::Contrast(node) => node.has_scheme(),
        }
    }

    /// The expression in one color scheme: without `light-dark()` and without system colors.
    fn in_scheme(&self, dark: bool) -> Node {
        match self {
            Node::System(light, dark_color) => legacy(if dark { *dark_color } else { *light }),
            Node::LightDark(pair) => pair[usize::from(dark)].in_scheme(dark),
            Node::Current | Node::Abs { .. } => self.clone(),
            Node::Relative(r) => Relative { origin: r.origin.in_scheme(dark), func: r.func, comps: r.comps.clone(), alpha: r.alpha.clone() }.into(),
            Node::Mix(m) => Mix { colors: [m.colors[0].in_scheme(dark), m.colors[1].in_scheme(dark)], ..(**m).clone() }.into(),
            Node::Contrast(node) => contrast_node(node.in_scheme(dark)),
        }
    }

    fn constant(&self) -> bool {
        matches!(self, Node::Abs { .. })
    }
}

/// The bytes of the boxes of a tree. The function has a list in the place of a recursion.
impl crate::count::Deep for Node {
    fn deep(&self) -> usize {
        use crate::layout::meter::BLOCK;
        let comp = |c: &Comp| if let Comp::Ops(ops) = c { ops.deep() } else { 0 };
        let (mut bytes, mut rest) = (0, vec![self]);
        while let Some(node) = rest.pop() {
            match node {
                Node::Current | Node::System(..) | Node::Abs { .. } => {}
                Node::LightDark(pair) => {
                    bytes += std::mem::size_of::<[Node; 2]>() + BLOCK;
                    rest.extend(pair.iter());
                }
                Node::Relative(r) => {
                    bytes += std::mem::size_of::<Relative>() + BLOCK + r.comps.iter().chain(&r.alpha).map(comp).sum::<usize>();
                    rest.push(&r.origin);
                }
                Node::Mix(m) => {
                    bytes += std::mem::size_of::<Mix>() + BLOCK;
                    rest.extend(m.colors.iter());
                }
                Node::Contrast(inner) => {
                    bytes += std::mem::size_of::<Node>() + BLOCK;
                    rest.push(inner);
                }
            }
        }
        bytes
    }
}

crate::count::plain!(Op);

impl From<Relative> for Node {
    /// The value of a relative color with a constant origin, or the expression.
    fn from(relative: Relative) -> Node {
        if !relative.origin.constant() {
            return Node::Relative(Box::new(relative));
        }
        Node::Abs { color: relative.eval(relative.origin.eval(Color::BLACK.into())), legacy: false }
    }
}

impl From<Mix> for Node {
    /// The value of a mix of two constants, or the expression.
    fn from(mix: Mix) -> Node {
        if !mix.colors.iter().all(Node::constant) {
            return Node::Mix(Box::new(mix));
        }
        let black: AbsColor = Color::BLACK.into();
        Node::Abs { color: mix.eval(mix.colors[0].eval(black), mix.colors[1].eval(black)), legacy: false }
    }
}

/// White or black: the one with more contrast to the color (CSS Color 5, section 6).
fn contrast(color: AbsColor) -> Color {
    let luminance = to_xyz(Space::Srgb, gamut_map(&color))[1];
    if 1.05 / (luminance + 0.05) > (luminance + 0.05) / 0.05 { Color::WHITE } else { Color::BLACK }
}

fn contrast_node(node: Node) -> Node {
    if node.constant() { legacy(contrast(node.eval(Color::BLACK.into()))) } else { Node::Contrast(Box::new(node)) }
}

impl Relative {
    fn eval(&self, origin: AbsColor) -> AbsColor {
        let func = self.func;
        let space = func.space();
        let from = origin.to_space(space);
        let scale = if func == Func::Rgb { 255.0 } else { 1.0 };
        let c = from.c64();
        let channels = [c[0] * scale, c[1] * scale, c[2] * scale, from.alpha as f64];
        let mut none = 0u8;
        let mut value = |comp: &Comp, i: usize| -> f64 {
            let ops = match comp {
                Comp::None => {
                    none |= 1 << i;
                    return 0.0;
                }
                Comp::Ops(ops) => ops,
            };
            // A channel keyword alone gives a `none` of the origin color to the result. In a calculation
            // such a channel is zero.
            if let [Op::Channel(k)] = ops.as_slice() {
                if from.is_none(*k as usize) {
                    none |= 1 << i;
                    return 0.0;
                }
            }
            let (v, unit) = run(ops, &channels).unwrap_or((0.0, Unit::Number));
            match (unit, if i == ALPHA { Some(1.0) } else { func.percent_base(i) }) {
                (Unit::Percent, Some(base)) => v * base,
                _ => v,
            }
        };
        let out = [value(&self.comps[0], 0), value(&self.comps[1], 1), value(&self.comps[2], 2)];
        let alpha = match &self.alpha {
            Some(comp) => value(comp, ALPHA),
            None => {
                none |= from.none & (1 << ALPHA);
                from.alpha as f64
            }
        };
        let out = if func == Func::Rgb { out.map(|v| v / 255.0) } else { out };
        // The result of `rgb()`, `hsl()`, and `hwb()` with `from` is a color of `color(srgb ...)`.
        match space {
            Space::Hsl | Space::Hwb => AbsColor::new(Space::Srgb, convert(out, space, Space::Srgb), alpha, none & (1 << ALPHA)),
            _ => AbsColor::new(space, out, alpha, none),
        }
    }
}

impl Mix {
    /// CSS Color 4, section 12 (interpolation), with the percentages of CSS Color 5, section 3.
    fn eval(&self, a: AbsColor, b: AbsColor) -> AbsColor {
        let space = self.space;
        let hue = space.hue_index();
        let prepare = |color: AbsColor| {
            let mut c = color.to_space(space);
            // A hue has no meaning for a color without chroma: it is `none`.
            if let (Some(h), true) = (hue, color.space != space) {
                let gray = match space {
                    Space::Hsl => c.c[1] < 1.0e-3,
                    Space::Hwb => c.c[1] + c.c[2] > 100.0 - 1.0e-3,
                    Space::Lch => c.c[1] < 1.0e-2,
                    _ => c.c[1] < 1.0e-4,
                };
                if gray {
                    c.none |= 1 << h;
                }
            }
            c
        };
        let (a, b) = (prepare(a), prepare(b));
        let [wa, wb] = self.weights;
        let mut none = 0u8;
        // A component that is `none` in one color has the value of the other color.
        let pair = |i: usize, x: f64, y: f64, none: &mut u8| match (a.is_none(i), b.is_none(i)) {
            (true, true) => {
                *none |= 1 << i;
                (0.0, 0.0)
            }
            (true, false) => (y, y),
            (false, true) => (x, x),
            (false, false) => (x, y),
        };
        let (alpha_a, alpha_b) = pair(ALPHA, a.alpha as f64, b.alpha as f64, &mut none);
        let both_alpha_none = none & (1 << ALPHA) != 0;
        let (pa, pb) = if both_alpha_none { (1.0, 1.0) } else { (alpha_a, alpha_b) };
        let alpha = alpha_a * wa + alpha_b * wb;
        let mut out = [0.0f64; 3];
        for (i, slot) in out.iter_mut().enumerate() {
            let (x, y) = pair(i, a.c[i] as f64, b.c[i] as f64, &mut none);
            if hue == Some(i) {
                let (mut x, mut y) = (x.rem_euclid(360.0), y.rem_euclid(360.0));
                match self.hue {
                    HueMethod::Shorter if y - x > 180.0 => x += 360.0,
                    HueMethod::Shorter if y - x < -180.0 => y += 360.0,
                    HueMethod::Longer if y - x > 0.0 && y - x < 180.0 => x += 360.0,
                    HueMethod::Longer if y - x > -180.0 && y - x <= 0.0 => y += 360.0,
                    HueMethod::Increasing if y < x => y += 360.0,
                    HueMethod::Decreasing if x < y => x += 360.0,
                    _ => {}
                }
                *slot = (x * wa + y * wb).rem_euclid(360.0);
            } else {
                // The components have the alpha as a factor while they are mixed.
                let mixed = x * pa * wa + y * pb * wb;
                *slot = if both_alpha_none || alpha == 0.0 { mixed } else { mixed / alpha };
            }
        }
        let alpha = alpha * self.alpha_factor;
        match space {
            Space::Hsl | Space::Hwb => AbsColor::new(Space::Srgb, convert(out, space, Space::Srgb), alpha, none & (1 << ALPHA)),
            _ => AbsColor::new(space, out, alpha, none),
        }
    }
}

/// A specified or computed color.
#[derive(Clone, Debug, PartialEq)]
pub enum CssColor {
    Current,
    /// An sRGB color of the old forms: a name, a hex number, `rgb()`, `hsl()`, `hwb()`.
    Rgba(Color),
    /// A color of another form: `lab()`, `color()`, `color-mix()`, a relative color, and so on.
    Abs(AbsColor),
    /// An expression with `currentColor` in it: its value is known at the time of use. A specified color can have
    /// `light-dark()` and system colors in it: the cascade replaces them (`CssColor::in_scheme`).
    Expr(Kept<Node>),
}

// A component is never NaN: `AbsColor::new` changes such a number to zero.
impl Eq for CssColor {}

impl CssColor {
    /// The color for the display list. `current` is the value of `currentColor`.
    pub fn resolve(&self, current: Color) -> Color {
        match self {
            CssColor::Current => current,
            CssColor::Rgba(c) => *c,
            CssColor::Abs(c) => c.to_color(),
            CssColor::Expr(node) => node.eval(current.into()).to_color(),
        }
    }

    /// The computed color for the used color scheme of an element: `light-dark()` and the system colors get their
    /// values.
    pub fn in_scheme(&self, dark: bool) -> CssColor {
        match self {
            CssColor::Expr(node) if node.has_scheme() => node.in_scheme(dark).into(),
            color => color.clone(),
        }
    }

    /// True if `in_scheme` changes the color.
    pub fn has_scheme(&self) -> bool {
        matches!(self, CssColor::Expr(node) if node.has_scheme())
    }

    /// The color with its color space.
    pub fn absolute(&self, current: Color) -> AbsColor {
        match self {
            CssColor::Current => current.into(),
            CssColor::Rgba(c) => (*c).into(),
            CssColor::Abs(c) => *c,
            CssColor::Expr(node) => node.eval(current.into()),
        }
    }

    /// True for a color of the old forms: a gradient of such colors interpolates in sRGB.
    pub fn is_legacy(&self) -> bool {
        match self {
            CssColor::Current | CssColor::Rgba(_) => true,
            CssColor::Abs(_) => false,
            CssColor::Expr(node) => matches!(**node, Node::System(..) | Node::LightDark(_) | Node::Contrast(_)),
        }
    }

    /// The serialization of the used value: the form of `getComputedStyle`. `current` is the value of
    /// `currentColor`, and `current_text` is its serialization.
    pub fn used_text(&self, current: AbsColor, current_text: &str) -> String {
        match self {
            CssColor::Current => current_text.to_string(),
            CssColor::Rgba(c) => legacy_text(*c),
            CssColor::Abs(c) => c.text(),
            CssColor::Expr(node) if self.is_legacy() => legacy_text(node.eval(current).to_color()),
            CssColor::Expr(node) => node.eval(current).text(),
        }
    }
}

impl From<Node> for CssColor {
    fn from(node: Node) -> CssColor {
        match node {
            Node::Current => CssColor::Current,
            Node::Abs { color, legacy: true } => CssColor::Rgba(color.to_color()),
            Node::Abs { color, legacy: false } => CssColor::Abs(color),
            node => CssColor::Expr(Kept::new(node)),
        }
    }
}

// ---- The parser ----

/// Parses a `<color>`.
pub fn parse_color(input: &mut Parser) -> PR<CssColor> {
    parse_node(input, 0).map(CssColor::from)
}

fn legacy(c: Color) -> Node {
    Node::Abs { color: c.into(), legacy: true }
}

fn parse_node(input: &mut Parser, depth: usize) -> PR<Node> {
    if depth > MAX_NESTING || crate::guard::stack_low() {
        return Err(());
    }
    let token = input.next().map_err(|_| ())?.clone();
    match token {
        Token::Hash(ref v) | Token::IDHash(ref v) => {
            let (r, g, b, a) = cssparser::color::parse_hash_color(v.as_bytes())?;
            Ok(legacy(Color::rgba(r, g, b, (a * 255.0).round().clamp(0.0, 255.0) as u8)))
        }
        Token::Ident(ref name) => {
            let lower = name.to_ascii_lowercase();
            match lower.as_str() {
                "currentcolor" => Ok(Node::Current),
                "transparent" => Ok(legacy(Color::TRANSPARENT)),
                _ => match cssparser::color::parse_named_color(&lower) {
                    Ok((r, g, b)) => Ok(legacy(Color::rgb(r, g, b))),
                    Err(()) => system_color(&lower),
                },
            }
        }
        Token::Function(ref name) => {
            let name = name.to_ascii_lowercase();
            input
                .parse_nested_block(|i| {
                    let r = parse_function(&name, i, depth + 1).and_then(|node| i.expect_exhausted().map(|()| node).map_err(|_| ()));
                    r.map_err(|_| i.new_custom_error::<(), ()>(()))
                })
                .map_err(|_| ())
        }
        _ => Err(()),
    }
}

/// The color of the canvas in a dark color scheme. In a light color scheme it is white.
pub(crate) const DARK_CANVAS: Color = Color::rgb(0x12, 0x12, 0x12);

/// The system colors of CSS Color 4, section 6.2, in a light and in a dark color scheme, and the old names of CSS 2.
/// The dark colors are the colors of Chrome.
fn system_color(name: &str) -> PR<Node> {
    let gray = |v: u8| Color::rgb(v, v, v);
    let (light, dark) = match name {
        "canvas" | "window" | "activecaption" | "appworkspace" | "background" | "inactivecaption" | "infobackground" | "menu" | "scrollbar" => (Color::WHITE, DARK_CANVAS),
        "field" => (Color::WHITE, gray(0x3b)),
        "canvastext" | "captiontext" | "infotext" | "menutext" | "fieldtext" | "buttontext" | "windowtext" | "text" => (Color::BLACK, Color::WHITE),
        "marktext" => (Color::BLACK, Color::BLACK),
        "buttonface" | "threedface" | "buttonhighlight" | "buttonshadow" => (gray(240), gray(0x6b)),
        "buttonborder" | "activeborder" | "inactiveborder" | "threeddarkshadow" | "threedhighlight" | "threedlightshadow" | "threedshadow" | "windowframe" => (gray(118), gray(0x85)),
        "graytext" | "inactivecaptiontext" => (gray(118), gray(0x80)),
        "linktext" | "-webkit-link" => (Color::rgb(0, 0, 238), Color::rgb(158, 158, 255)),
        "visitedtext" => (Color::rgb(85, 26, 139), Color::rgb(208, 173, 240)),
        "activetext" | "-webkit-activelink" => (Color::rgb(255, 0, 0), Color::rgb(255, 0, 0)),
        "highlight" | "selecteditem" | "accentcolor" => (Color::rgb(0, 120, 215), Color::rgb(0, 120, 215)),
        "highlighttext" | "selecteditemtext" | "accentcolortext" => (Color::WHITE, Color::WHITE),
        "mark" => (Color::rgb(255, 255, 0), Color::rgb(255, 255, 0)),
        _ => return Err(()),
    };
    Ok(Node::System(light, dark))
}

/// The text of a color in one color scheme, for a property that keeps its color as text (`fill`, for example).
/// `None`: the text is not a color, or it is the same color in each color scheme.
pub(crate) fn scheme_text(text: &str, dark: bool) -> Option<String> {
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = Parser::new(&mut input);
    let color = parse_color(&mut parser).ok().filter(|c| c.has_scheme() && parser.is_exhausted())?;
    // A color with `currentColor` in it has no text: `currentColor` is the nearest one.
    Some(match color.in_scheme(dark) {
        CssColor::Rgba(c) => legacy_text(c),
        CssColor::Abs(c) => c.text(),
        _ => "currentcolor".to_string(),
    })
}

fn parse_function(name: &str, input: &mut Parser, depth: usize) -> PR<Node> {
    let func = match name {
        "rgb" | "rgba" => Func::Rgb,
        "hsl" | "hsla" => Func::Hsl,
        "hwb" => Func::Hwb,
        "lab" => Func::Lab,
        "lch" => Func::Lch,
        "oklab" => Func::Oklab,
        "oklch" => Func::Oklch,
        // The space comes after the origin color.
        "color" => Func::Color(Space::Srgb),
        "color-mix" => return parse_mix(input, depth),
        "light-dark" => {
            let light = parse_node(input, depth)?;
            input.expect_comma().map_err(|_| ())?;
            return Ok(Node::LightDark(Box::new([light, parse_node(input, depth)?])));
        }
        "contrast-color" => return parse_node(input, depth).map(contrast_node),
        _ => return Err(()),
    };
    let origin = match input.try_parse(|i| i.expect_ident_matching("from")) {
        Ok(()) => Some(parse_node(input, depth)?),
        Err(_) => None,
    };
    let func = match func {
        Func::Color(_) => {
            let space = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
            Func::Color(Space::from_name(&space, true).ok_or(())?)
        }
        f => f,
    };
    let relative = origin.is_some();
    let mut comps = [Comp::None, Comp::None, Comp::None];
    let mut units = [Unit::Number; 3];
    let mut commas = false;
    for i in 0..3 {
        if i == 1 && !relative && matches!(func, Func::Rgb | Func::Hsl) {
            // The old form has commas.
            commas = input.try_parse(|i| i.expect_comma()).is_ok();
        } else if i == 2 && commas {
            input.expect_comma().map_err(|_| ())?;
        }
        let (comp, unit) = parse_component(input, func, relative, depth)?;
        // A hue is a number or an angle. The other components are numbers or percentages.
        let hue = func.space().hue_index() == Some(i);
        if matches!(comp, Comp::Ops(_)) && (unit == Unit::Degrees) != hue && !(hue && unit == Unit::Number) {
            return Err(());
        }
        comps[i] = comp;
        units[i] = unit;
    }
    if commas {
        // The old form has no `none`. `rgb()` has three numbers or three percentages; `hsl()` has percentages.
        let bad = match func {
            Func::Rgb => units[1] != units[0] || units[2] != units[0],
            _ => units[1] != Unit::Percent || units[2] != Unit::Percent,
        };
        if bad || comps.contains(&Comp::None) {
            return Err(());
        }
    }
    let alpha = if input.is_exhausted() {
        None
    } else {
        if commas {
            input.expect_comma().map_err(|_| ())?;
        } else {
            input.expect_delim('/').map_err(|_| ())?;
        }
        let (comp, unit) = parse_component(input, func, relative, depth)?;
        if unit == Unit::Degrees || (commas && comp == Comp::None) {
            return Err(());
        }
        Some(comp)
    };
    if let Some(origin) = origin {
        return Ok(Relative { origin, func, comps, alpha }.into());
    }
    // A color that is not relative: the components have limits.
    let mut none = 0u8;
    let no_channels = [0.0; 4];
    let mut value = |comp: &Comp, i: usize| -> f64 {
        let Comp::Ops(ops) = comp else {
            none |= 1 << i;
            return 0.0;
        };
        let (v, unit) = run(ops, &no_channels).unwrap_or((0.0, Unit::Number));
        let (lo, hi) = if i == ALPHA { (0.0, 1.0) } else { func.limits(i) };
        let v = match (unit, if i == ALPHA { Some(1.0) } else { func.percent_base(i) }) {
            (Unit::Percent, Some(base)) => v * base,
            _ => v,
        };
        v.min(hi).max(lo)
    };
    let c = [value(&comps[0], 0), value(&comps[1], 1), value(&comps[2], 2)];
    let alpha = alpha.map_or(1.0, |a| value(&a, ALPHA));
    let space = func.space();
    Ok(match func {
        Func::Rgb => Node::Abs { color: AbsColor::new(Space::Srgb, c.map(|v| v / 255.0), alpha, none), legacy: none == 0 },
        Func::Hsl | Func::Hwb if none != 0 => Node::Abs { color: AbsColor::new(space, c, alpha, none), legacy: false },
        Func::Hsl | Func::Hwb => {
            Node::Abs { color: AbsColor::new(Space::Srgb, convert(c, space, Space::Srgb), alpha, 0), legacy: true }
        }
        _ => Node::Abs { color: AbsColor::new(space, c, alpha, none), legacy: false },
    })
}

/// Parses one component: `none`, a number, a percentage, an angle, a channel keyword, or a math function.
/// Returns the unit of the result (`Number` for `none`).
fn parse_component(input: &mut Parser, func: Func, relative: bool, depth: usize) -> PR<(Comp, Unit)> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Ok((Comp::None, Unit::Number));
    }
    let mut ops = Vec::new();
    parse_value(input, func, relative, depth, &mut ops)?;
    // The units are known without the values of the channels: a channel is a number.
    let (_, unit) = run(&ops, &[0.0; 4])?;
    Ok((Comp::Ops(ops), unit))
}

fn push(ops: &mut Vec<Op>, op: Op) -> PR<()> {
    if ops.len() >= MAX_OPS {
        return Err(());
    }
    ops.push(op);
    Ok(())
}

fn parse_value(input: &mut Parser, func: Func, relative: bool, depth: usize, ops: &mut Vec<Op>) -> PR<()> {
    if depth > MAX_NESTING || crate::guard::stack_low() {
        return Err(());
    }
    let token = input.next().map_err(|_| ())?.clone();
    match token {
        Token::Number { value, .. } => push(ops, Op::Push(value as f64, Unit::Number)),
        Token::Percentage { unit_value, .. } => push(ops, Op::Push(unit_value as f64, Unit::Percent)),
        Token::Dimension { value, ref unit, .. } => {
            let value = value as f64;
            let degrees = match unit.to_ascii_lowercase().as_str() {
                "deg" => value,
                "grad" => value * 0.9,
                "rad" => value.to_degrees(),
                "turn" => value * 360.0,
                _ => return Err(()),
            };
            push(ops, Op::Push(degrees, Unit::Degrees))
        }
        Token::Ident(ref name) if relative => {
            let name = name.to_ascii_lowercase();
            match func.channels().iter().position(|c| *c == name) {
                Some(i) => push(ops, Op::Channel(i as u8)),
                None if name == "alpha" => push(ops, Op::Channel(ALPHA as u8)),
                None => Err(()),
            }
        }
        Token::ParenthesisBlock => nested(input, |i| parse_sum(i, func, relative, depth + 1, ops)),
        Token::Function(ref name) if math::is_element_function(name) => {
            let (value, kind) = math::Calc::parse(name, input, math::Percent::Own, &[math::Kind::Number, math::Kind::Percent, math::Kind::Angle])?;
            let unit = match kind {
                math::Kind::Percent => Unit::Percent,
                math::Kind::Angle => Unit::Degrees,
                _ => Unit::Number,
            };
            push(ops, Op::Push(f64::from(value.number()), unit))
        }
        Token::Function(ref name) => {
            let name = name.to_ascii_lowercase();
            nested(input, |i| match name.as_str() {
                "calc" => parse_sum(i, func, relative, depth + 1, ops),
                name => {
                    let (mut fun, least, most) = math::function(name).ok_or(())?;
                    if fun == Fun::Step(math::Step::Nearest) {
                        fun = math::rounding(i).map_or(fun, Fun::Step);
                    }
                    let mut n = 1u16;
                    parse_sum(i, func, relative, depth + 1, ops)?;
                    while i.try_parse(|i| i.expect_comma()).is_ok() {
                        parse_sum(i, func, relative, depth + 1, ops)?;
                        n += 1;
                    }
                    if !(least..=most).contains(&(n as usize)) {
                        return Err(());
                    }
                    push(ops, Op::Call(fun, n))
                }
            })
        }
        _ => Err(()),
    }
}

/// Parses a block to its end.
fn nested(input: &mut Parser, mut f: impl FnMut(&mut Parser) -> PR<()>) -> PR<()> {
    input
        .parse_nested_block(|i| {
            let r = f(i).and_then(|()| i.expect_exhausted().map_err(|_| ()));
            r.map_err(|_| i.new_custom_error::<(), ()>(()))
        })
        .map_err(|_| ())
}

fn parse_sum(input: &mut Parser, func: Func, relative: bool, depth: usize, ops: &mut Vec<Op>) -> PR<()> {
    parse_product(input, func, relative, depth, ops)?;
    loop {
        let state = input.state();
        // The operators `+` and `-` need white space on the two sides.
        if !matches!(input.next_including_whitespace(), Ok(Token::WhiteSpace(_))) {
            input.reset(&state);
            return Ok(());
        }
        let op = match input.next_including_whitespace() {
            Ok(Token::Delim('+')) => Op::Add,
            Ok(Token::Delim('-')) => Op::Sub,
            _ => {
                input.reset(&state);
                return Ok(());
            }
        };
        if !matches!(input.next_including_whitespace(), Ok(Token::WhiteSpace(_))) {
            return Err(());
        }
        parse_product(input, func, relative, depth, ops)?;
        push(ops, op)?;
    }
}

/// Parses a value in a math function: a numeric constant is a value there.
fn parse_operand(input: &mut Parser, func: Func, relative: bool, depth: usize, ops: &mut Vec<Op>) -> PR<()> {
    match input.try_parse(|i| i.expect_ident().map_err(|_| ()).and_then(|name| math::constant(name).ok_or(()))) {
        Ok(v) => push(ops, Op::Push(v, Unit::Number)),
        Err(()) => parse_value(input, func, relative, depth, ops),
    }
}

fn parse_product(input: &mut Parser, func: Func, relative: bool, depth: usize, ops: &mut Vec<Op>) -> PR<()> {
    parse_operand(input, func, relative, depth, ops)?;
    loop {
        let state = input.state();
        let op = match input.next() {
            Ok(Token::Delim('*')) => Op::Mul,
            Ok(Token::Delim('/')) => Op::Div,
            _ => {
                input.reset(&state);
                return Ok(());
            }
        };
        parse_operand(input, func, relative, depth, ops)?;
        push(ops, op)?;
    }
}

/// Parses `color-mix()`: `in <space> [<hue method> hue]?, <color> <percentage>?, <color> <percentage>?`.
/// The interpolation method is optional: without it, the space is Oklab (CSS Color 5, section 3).
fn parse_mix(input: &mut Parser, depth: usize) -> PR<Node> {
    let (Interpolation { space, hue }, [(a, pa), (b, pb)]) = mix_arguments(input, |i| parse_node(i, depth))?;
    let (pa, pb) = match (pa, pb) {
        (None, None) => (0.5, 0.5),
        (Some(a), None) => (a, 1.0 - a),
        (None, Some(b)) => (1.0 - b, b),
        (Some(a), Some(b)) => (a, b),
    };
    let sum = pa + pb;
    let weights = if sum > 0.0 { [pa / sum, pb / sum] } else { [0.5, 0.5] };
    Ok(Mix { space, hue, colors: [a, b], weights, alpha_factor: sum.min(1.0) }.into())
}

/// A color of `color-mix()` with its percentage (0 to 1).
type Part<T> = (T, Option<f64>);

/// The arguments of `color-mix()`: the interpolation, and the two colors with their percentages.
fn mix_arguments<T>(input: &mut Parser, color: impl Fn(&mut Parser) -> PR<T>) -> PR<(Interpolation, [Part<T>; 2])> {
    let mut method = Interpolation::OKLAB;
    let start = input.state();
    let has_method = input.expect_ident_matching("in").is_ok();
    input.reset(&start);
    if has_method {
        method = Interpolation::parse(input)?;
        input.expect_comma().map_err(|_| ())?;
    }
    let percentage = |i: &mut Parser| -> Option<f64> {
        let percentage = i.try_parse(|i| i.expect_percentage()).ok();
        // The result of a calculation moves into the range.
        percentage.or_else(|| i.try_parse(super::values::parse_percentage).ok().map(|v| v.clamp(0.0, 1.0))).map(f64::from)
    };
    let item = |i: &mut Parser| -> PR<(T, Option<f64>)> {
        let before = percentage(i);
        let value = color(i)?;
        let p = before.or_else(|| percentage(i));
        if p.is_some_and(|p| !(0.0..=1.0).contains(&p)) { Err(()) } else { Ok((value, p)) }
    };
    let a = item(input)?;
    input.expect_comma().map_err(|_| ())?;
    Ok((method, [a, item(input)?]))
}

// ---- The specified text ----

/// The functions whose specified text keeps its arguments, also if the value is known.
pub(super) fn keeps_text(name: &str, input: &mut Parser) -> bool {
    match name {
        "color-mix" | "light-dark" | "contrast-color" => true,
        "rgb" | "rgba" | "hsl" | "hsla" | "hwb" | "lab" | "lch" | "oklab" | "oklch" | "color" => {
            let mut relative = false;
            let _: Result<(), cssparser::ParseError<()>> = input.parse_nested_block(|i| {
                relative = i.expect_ident_matching("from").is_ok();
                Ok(())
            });
            relative
        }
        _ => false,
    }
}

/// The specified text of a color that is valid.
pub(super) fn color_words(input: &mut Parser, depth: usize) -> PR<String> {
    if depth > MAX_NESTING || crate::guard::stack_low() {
        return Err(());
    }
    let start = input.state();
    match input.next().map_err(|_| ())?.clone() {
        Token::Ident(name) => Ok(name.to_ascii_lowercase()),
        Token::Function(name) => {
            let name = name.to_ascii_lowercase();
            let kept = keeps_text(&name, input);
            input.reset(&start);
            if !kept {
                return parse_color(input).map(|c| c.used_text(Color::BLACK.into(), "currentcolor"));
            }
            input.next().map_err(|_| ())?;
            let inner = input.parse_nested_block(|i| function_words(&name, i, depth + 1).map_err(|()| i.new_custom_error::<(), ()>(())));
            inner.map(|inner| format!("{name}({inner})")).map_err(|_| ())
        }
        _ => {
            input.reset(&start);
            parse_color(input).map(|c| c.used_text(Color::BLACK.into(), "currentcolor"))
        }
    }
}

fn function_words(name: &str, input: &mut Parser, depth: usize) -> PR<String> {
    let color = |i: &mut Parser| color_words(i, depth);
    let func = match name {
        "contrast-color" => return color(input),
        "light-dark" => {
            let light = color(input)?;
            input.expect_comma().map_err(|_| ())?;
            return Ok(format!("{light}, {}", color(input)?));
        }
        "color-mix" => {
            let (method, [(a, pa), (b, pb)]) = mix_arguments(input, color)?;
            let (pa, pb) = match (pa, pb) {
                (Some(a), None) => (Some(a), Some(1.0 - a)),
                (None, Some(b)) => (Some(1.0 - b), Some(b)),
                pair => pair,
            };
            let show = pa != Some(0.5) || pb != Some(0.5);
            let part = |p: Option<f64>| p.filter(|_| show).map_or(String::new(), |p| format!(" {}%", number(p * 100.0)));
            let method = if method == Interpolation::OKLAB { String::new() } else { format!("{}, ", method.text()) };
            return Ok(format!("{method}{a}{}, {b}{}", part(pa), part(pb)));
        }
        "rgb" | "rgba" => Func::Rgb,
        "hsl" | "hsla" => Func::Hsl,
        "hwb" => Func::Hwb,
        "lab" => Func::Lab,
        "lch" => Func::Lch,
        "oklab" => Func::Oklab,
        "oklch" => Func::Oklch,
        _ => Func::Color(Space::Srgb),
    };
    input.expect_ident_matching("from").map_err(|_| ())?;
    let mut out = format!("from {}", color(input)?);
    let func = match func {
        Func::Color(_) => {
            let space = Space::from_name(&input.expect_ident().map_err(|_| ())?.to_ascii_lowercase(), true).ok_or(())?;
            out = format!("{out} {}", space.name());
            Func::Color(space)
        }
        func => func,
    };
    for i in 0..4 {
        if i == ALPHA {
            if input.is_exhausted() {
                break;
            }
            input.expect_delim('/').map_err(|_| ())?;
            out.push_str(" /");
        }
        let text = match parse_component(input, func, true, depth)?.0 {
            Comp::None => "none".to_string(),
            Comp::Ops(ops) => ops_text(&ops, func)?,
        };
        out.push(' ');
        out.push_str(&text);
    }
    Ok(out)
}

/// The text of a component expression: the constants are calculated, and they are before the channels.
fn ops_text(ops: &[Op], func: Func) -> PR<String> {
    /// A constant, or a text with its rank: 0 for a value, 1 for a product, and 2 for a sum.
    enum Part {
        Const(f64, Unit),
        Text(String, u8),
    }
    // A number that is not finite has a keyword, and the text is a calculation.
    let keyword = |v: f64| if v.is_nan() { "NaN" } else if v > 0.0 { "infinity" } else { "-infinity" };
    let constant = |v: f64, unit: Unit| match unit {
        Unit::Number if !v.is_finite() => keyword(v).to_string(),
        Unit::Percent if !v.is_finite() => format!("({} * 1%)", keyword(v)),
        Unit::Degrees if !v.is_finite() => format!("({} * 1deg)", keyword(v)),
        Unit::Number => number(v),
        Unit::Percent => format!("{}%", number(v * 100.0)),
        Unit::Degrees => format!("{}deg", number(v)),
    };
    let show = |part: Part, most: u8| match part {
        Part::Const(v, unit) => constant(v, unit),
        Part::Text(text, rank) if rank > most => format!("({text})"),
        Part::Text(text, _) => text,
    };
    let mut stack: Vec<Part> = Vec::new();
    for op in ops {
        match *op {
            Op::Push(v, unit) => stack.push(Part::Const(v, unit)),
            Op::Channel(i) => stack.push(Part::Text(func.channels().get(i as usize).unwrap_or(&"alpha").to_string(), 0)),
            Op::Call(fun, n) => {
                let args = stack.split_off(stack.len().checked_sub(n as usize).ok_or(())?);
                let args: Vec<String> = args.into_iter().map(|a| show(a, 2)).collect();
                stack.push(Part::Text(math::call_text(fun, &args), 0));
            }
            _ => {
                let (b, a) = (stack.pop().ok_or(())?, stack.pop().ok_or(())?);
                stack.push(match (op, a, b) {
                    (_, Part::Const(a, ua), Part::Const(b, ub)) => {
                        let (v, unit) = run(&[Op::Push(a, ua), Op::Push(b, ub), *op], &[0.0; 4])?;
                        Part::Const(v, unit)
                    }
                    (Op::Add, a, b @ Part::Const(..)) => Part::Text(format!("{} + {}", show(b, 2), show(a, 2)), 2),
                    (Op::Sub, a, Part::Const(b, unit)) => Part::Text(format!("{} + {}", constant(-b, unit), show(a, 2)), 2),
                    (Op::Add, a, b) => Part::Text(format!("{} + {}", show(a, 2), show(b, 2)), 2),
                    (Op::Sub, a, b) => Part::Text(format!("{} - {}", show(a, 2), show(b, 1)), 2),
                    (Op::Mul, a, b @ Part::Const(..)) => Part::Text(format!("{} * {}", show(b, 1), show(a, 1)), 1),
                    (Op::Div, a, Part::Const(b, Unit::Number)) if b != 0.0 => Part::Text(format!("{} * {}", number(1.0 / b), show(a, 1)), 1),
                    (Op::Mul, a, b) => Part::Text(format!("{} * {}", show(a, 1), show(b, 1)), 1),
                    (_, a, b) => Part::Text(format!("{} / {}", show(a, 1), show(b, 0)), 1),
                });
            }
        }
    }
    Ok(match stack.pop().ok_or(())? {
        Part::Text(text, rank) if rank > 0 => format!("calc({text})"),
        Part::Const(v, unit) if !v.is_finite() => format!("calc({})", constant(v, unit)),
        part => show(part, 0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Option<CssColor> {
        let mut input = cssparser::ParserInput::new(text);
        let mut parser = Parser::new(&mut input);
        let color = parse_color(&mut parser).ok()?;
        parser.is_exhausted().then_some(color)
    }

    fn close(a: [f64; 3], b: [f64; 3], tolerance: f64) -> bool {
        a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= tolerance)
    }

    const RED: [f64; 3] = [1.0, 0.0, 0.0];

    /// Each pair of matrices of the specification is a matrix and its inverse.
    #[test]
    fn the_matrices_are_inverses() {
        let pairs: [(&M3, &M3); 8] = [
            (&LIN_SRGB_TO_XYZ, &XYZ_TO_LIN_SRGB),
            (&LIN_P3_TO_XYZ, &XYZ_TO_LIN_P3),
            (&LIN_PROPHOTO_TO_XYZ, &XYZ_TO_LIN_PROPHOTO),
            (&LIN_A98_TO_XYZ, &XYZ_TO_LIN_A98),
            (&LIN_2020_TO_XYZ, &XYZ_TO_LIN_2020),
            (&D65_TO_D50, &D50_TO_D65),
            (&XYZ_TO_LMS, &LMS_TO_XYZ),
            (&LMS_TO_OKLAB, &OKLAB_TO_LMS),
        ];
        for (m, inverse) in pairs {
            for (i, unit) in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].into_iter().enumerate() {
                let back = mul(inverse, mul(m, unit));
                assert!(close(back, unit, 1.0e-6), "matrix pair, column {i}: {back:?}");
            }
        }
    }

    /// Values that the specification and the literature give for the primary colors of sRGB.
    #[test]
    fn known_values() {
        // CSS Color 4, section 10.1: the white of D65 is x = 0.3127, y = 0.3290.
        let white = convert([1.0; 3], Space::Srgb, Space::XyzD65);
        assert!(close(white, [0.3127 / 0.3290, 1.0, (1.0 - 0.3127 - 0.3290) / 0.3290], 1.0e-4), "{white:?}");
        // IEC 61966-2-1: the red primary of sRGB in XYZ.
        assert!(close(convert(RED, Space::Srgb, Space::XyzD65), [0.4124, 0.2126, 0.0193], 1.0e-4));
        // The same color for D50 (the profile connection space of ICC).
        assert!(close(convert(RED, Space::Srgb, Space::XyzD50), [0.4361, 0.2225, 0.0139], 1.0e-4));
        // CIE Lab and LCH of the sRGB red.
        assert!(close(convert(RED, Space::Srgb, Space::Lab), [54.29, 80.80, 69.89], 0.02));
        assert!(close(convert(RED, Space::Srgb, Space::Lch), [54.29, 106.84, 40.86], 0.02));
        // Oklab and Oklch of red, green (#0f0), and blue (the table of Björn Ottosson; CSS Color 4 uses these
        // values in its examples of Oklch).
        assert!(close(convert(RED, Space::Srgb, Space::Oklab), [0.62796, 0.22486, 0.12585], 1.0e-4));
        assert!(close(convert(RED, Space::Srgb, Space::Oklch), [0.62796, 0.25768, 29.234], 1.0e-3));
        assert!(close(convert([0.0, 1.0, 0.0], Space::Srgb, Space::Oklch), [0.86644, 0.29483, 142.495], 1.0e-3));
        assert!(close(convert([0.0, 0.0, 1.0], Space::Srgb, Space::Oklch), [0.45201, 0.31321, 264.052], 1.0e-3));
        // White and black.
        assert!(close(convert([1.0; 3], Space::Srgb, Space::Lab), [100.0, 0.0, 0.0], 1.0e-3));
        assert!(close(convert([1.0; 3], Space::Srgb, Space::Oklab), [1.0, 0.0, 0.0], 1.0e-4));
        // The sRGB red in Display P3 and in Adobe RGB (1998).
        assert!(close(convert(RED, Space::Srgb, Space::DisplayP3), [0.9175, 0.2003, 0.1386], 1.0e-4));
        assert!(close(convert(RED, Space::Srgb, Space::A98Rgb), [0.8586, 0.0, 0.0], 1.0e-4));
        // HSL and HWB (CSS Color 4, section 7 and 8).
        assert!(close(convert([0.0, 0.5, 0.0], Space::Srgb, Space::Hsl), [120.0, 100.0, 25.0], 1.0e-9));
        assert!(close(convert([120.0, 100.0, 25.0], Space::Hsl, Space::Srgb), [0.0, 0.5, 0.0], 1.0e-9));
        assert!(close(convert([0.25, 0.5, 0.75], Space::Srgb, Space::Hwb), [210.0, 25.0, 25.0], 1.0e-9));
        assert!(close(convert([210.0, 25.0, 25.0], Space::Hwb, Space::Srgb), [0.25, 0.5, 0.75], 1.0e-9));
    }

    #[test]
    fn each_space_goes_there_and_back() {
        let spaces = [
            Space::SrgbLinear,
            Space::DisplayP3,
            Space::A98Rgb,
            Space::ProphotoRgb,
            Space::Rec2020,
            Space::XyzD50,
            Space::XyzD65,
            Space::Lab,
            Space::Lch,
            Space::Oklab,
            Space::Oklch,
            Space::Hsl,
            Space::Hwb,
        ];
        for space in spaces {
            for rgb in [[0.2, 0.4, 0.6], [0.9, 0.1, 0.3], [0.5, 0.5, 0.25]] {
                let back = convert(convert(rgb, Space::Srgb, space), space, Space::Srgb);
                assert!(close(back, rgb, 1.0e-6), "{space:?}: {back:?}");
            }
        }
    }

    fn rgba(text: &str) -> Color {
        parse(text).unwrap_or_else(|| panic!("{text} does not parse")).resolve(Color::rgb(0, 0, 255))
    }

    fn text(source: &str) -> String {
        let current: AbsColor = Color::rgb(0, 0, 255).into();
        parse(source).unwrap_or_else(|| panic!("{source} does not parse")).used_text(current, "rgb(0, 0, 255)")
    }

    #[test]
    fn the_old_forms() {
        assert_eq!(rgba("red"), Color::rgb(255, 0, 0));
        assert_eq!(rgba("#0f08"), Color::rgba(0, 255, 0, 136));
        assert_eq!(rgba("rgb(10, 20, 30)"), Color::rgb(10, 20, 30));
        assert_eq!(rgba("rgba(10, 20, 30, 0.5)"), Color::rgba(10, 20, 30, 128));
        assert_eq!(rgba("rgb(10 20 30 / 50%)"), Color::rgba(10, 20, 30, 128));
        assert_eq!(rgba("rgb(100% 0% 50%)"), Color::rgb(255, 0, 128));
        assert_eq!(rgba("rgb(300 -5 calc(10 * 5))"), Color::rgb(255, 0, 50));
        assert_eq!(rgba("rgb(none 20 30)"), Color::rgb(0, 20, 30));
        assert_eq!(rgba("hsl(120, 100%, 25%)"), Color::rgb(0, 128, 0));
        assert_eq!(rgba("hsl(120deg 100% 25% / 0.2)"), Color::rgba(0, 128, 0, 51));
        assert_eq!(rgba("hsla(0.5turn, 100%, 50%, 1)"), Color::rgb(0, 255, 255));
        assert_eq!(rgba("hwb(210 25% 25%)"), Color::rgb(64, 128, 191));
        assert_eq!(rgba("hwb(0 60% 60%)"), Color::rgb(128, 128, 128));
        assert_eq!(rgba("transparent"), Color::TRANSPARENT);
        assert_eq!(rgba("currentColor"), Color::rgb(0, 0, 255));
        assert_eq!(rgba("CanvasText"), Color::BLACK);
        assert_eq!(rgba("light-dark(red, blue)"), Color::rgb(255, 0, 0));
        assert_eq!(text("hsl(120 100% 25%)"), "rgb(0, 128, 0)");
        assert_eq!(text("hwb(210 25% 25% / 0.5)"), "rgba(64, 128, 191, 0.5)");
    }

    #[test]
    fn the_color_spaces() {
        // The values come from `known_values`: the functions give the sRGB red.
        assert_eq!(rgba("lab(54.2905 80.8049 69.891)"), Color::rgb(255, 0, 0));
        assert_eq!(rgba("lch(54.2905 106.8372 40.8576)"), Color::rgb(255, 0, 0));
        assert_eq!(rgba("oklab(0.627955 0.224863 0.125846)"), Color::rgb(255, 0, 0));
        assert_eq!(rgba("oklch(0.627955 0.257683 29.2339)"), Color::rgb(255, 0, 0));
        assert_eq!(rgba("oklch(62.7955% 64.42075% 29.2339deg / 50%)"), Color::rgba(255, 0, 0, 128));
        assert_eq!(rgba("color(srgb 1 0 0)"), Color::rgb(255, 0, 0));
        assert_eq!(rgba("color(srgb-linear 1 0 0)"), Color::rgb(255, 0, 0));
        assert_eq!(rgba("color(display-p3 0.917488 0.200287 0.138561)"), Color::rgb(255, 0, 0));
        assert_eq!(rgba("color(a98-rgb 0.858586 0 0)"), Color::rgb(255, 0, 0));
        assert_eq!(rgba("color(xyz-d65 0.4124 0.2126 0.0193)"), Color::rgb(255, 0, 0));
        assert_eq!(rgba("color(xyz 0.4124 0.2126 0.0193)"), Color::rgb(255, 0, 0));
        assert_eq!(rgba("color(xyz-d50 0.4361 0.2225 0.0139)"), Color::rgb(255, 0, 0));
        assert_eq!(rgba("color(srgb 50% 50% 50% / 0.5)"), Color::rgba(128, 128, 128, 128));
        // The serialization keeps the space.
        assert_eq!(text("lab(50 20 -30)"), "lab(50 20 -30)");
        assert_eq!(text("lab(150 20 -30)"), "lab(100 20 -30)");
        assert_eq!(text("lch(50% 50% 30deg / 0.25)"), "lch(50 75 30 / 0.25)");
        assert_eq!(text("oklab(50% 100% -100%)"), "oklab(0.5 0.4 -0.4)");
        assert_eq!(text("oklch(0.7 0.1 none)"), "oklch(0.7 0.1 none)");
        assert_eq!(text("oklch(0.7 -1 400)"), "oklch(0.7 0 40)");
        assert_eq!(text("color(display-p3 1 0.5 0)"), "color(display-p3 1 0.5 0)");
        assert_eq!(text("color(srgb 1.5 -0.5 0 / 50%)"), "color(srgb 1.5 -0.5 0 / 0.5)");
        assert_eq!(text("color(xyz 0.1 0.2 0.3)"), "color(xyz-d65 0.1 0.2 0.3)");
        assert_eq!(text("color(rec2020 calc(0.25 * 2) 0 none)"), "color(rec2020 0.5 0 none)");
    }

    /// A relative color with all channels gives the origin color in the space of the function. The expected
    /// numbers are the results of `convert`, which `known_values` checks.
    #[test]
    fn relative_colors() {
        // The form of the page that needs this feature.
        assert_eq!(text("hsl(from white h s l)"), "color(srgb 1 1 1)");
        assert_eq!(rgba("hsl(from white h s l)"), Color::WHITE);
        assert_eq!(text("rgb(from red r g b)"), "color(srgb 1 0 0)");
        assert_eq!(text("rgb(from red g r b / 50%)"), "color(srgb 0 1 0 / 0.5)");
        assert_eq!(text("rgb(from rgb(10 20 30 / 0.4) r g b)"), "color(srgb 0.0392157 0.0784314 0.117647 / 0.4)");
        assert_eq!(text("rgb(from #336699 calc(r + 51) calc(g * 2) calc(255 - b))"), "color(srgb 0.4 0.8 0.4)");
        assert_eq!(text("rgb(from red 50% 25% calc(alpha * 100%))"), "color(srgb 0.5 0.25 1)");
        assert_eq!(text("rgb(from red 300 -20 b)"), "color(srgb 1.17647 -0.0784314 0)");
        assert_eq!(text("hsl(from green calc(h + 120) s l)"), "color(srgb 0 0 0.501961)");
        assert_eq!(text("hsl(from #00f h s calc(l / 2) / alpha)"), "color(srgb 0 0 0.5)");
        assert_eq!(text("hwb(from #4080bf h w b)"), "color(srgb 0.25098 0.501961 0.74902)");
        assert_eq!(text("hwb(from red h 50 b)"), "color(srgb 1 0.5 0.5)");
        assert_eq!(text("lab(from red l a b)"), "lab(54.2905 80.8049 69.891)");
        assert_eq!(text("lch(from red l c h)"), "lch(54.2905 106.837 40.8577)");
        assert_eq!(text("oklab(from red l a b)"), "oklab(0.627955 0.224863 0.125846)");
        assert_eq!(text("oklch(from red l c h)"), "oklch(0.627955 0.257683 29.2339)");
        assert_eq!(text("oklch(from red calc(l + 0.1) c calc(h + 180) / 0.5)"), "oklch(0.727955 0.257683 209.234 / 0.5)");
        assert_eq!(text("color(from red srgb r g b)"), "color(srgb 1 0 0)");
        assert_eq!(text("color(from red display-p3 r g b)"), "color(display-p3 0.917488 0.200287 0.138561)");
        assert_eq!(text("color(from red xyz-d65 x y z)"), "color(xyz-d65 0.412391 0.212639 0.0193308)");
        assert_eq!(text("color(from red xyz y x z / 0.5)"), "color(xyz-d65 0.212639 0.412391 0.0193308 / 0.5)");
        assert_eq!(text("color(from color(display-p3 1 0 0) display-p3 g r b)"), "color(display-p3 0 1 0)");
        assert_eq!(text("lab(from lab(50 20 -30) l a b)"), "lab(50 20 -30)");
        // `none` of the origin color: a keyword alone keeps it, and a calculation reads zero.
        assert_eq!(text("oklch(from oklch(0.5 0.1 none) l c h)"), "oklch(0.5 0.1 none)");
        assert_eq!(text("oklch(from oklch(0.5 0.1 none) l c calc(h + 30))"), "oklch(0.5 0.1 30)");
        assert_eq!(text("lab(from lab(50 20 -30) none a b)"), "lab(none 20 -30)");
        // The origin color can be an expression.
        assert_eq!(text("rgb(from rgb(from red g r b) g r b)"), "color(srgb 1 0 0)");
        assert_eq!(text("rgb(from color-mix(in srgb, red, blue) r g b)"), "color(srgb 0.5 0 0.5)");
        assert_eq!(text("rgb(from light-dark(red, blue) b g r)"), "color(srgb 0 0 1)");
        // `currentColor` is known at the time of use. Here it is blue.
        assert!(matches!(parse("rgb(from currentColor b g r)"), Some(CssColor::Expr(_))));
        assert_eq!(text("rgb(from currentColor b g r)"), "color(srgb 1 0 0)");
        assert_eq!(rgba("rgb(from currentColor b g r / 0.5)"), Color::rgba(255, 0, 0, 128));
        assert_eq!(text("oklch(from rgb(from currentcolor b g r) l c h)"), "oklch(0.627955 0.257683 29.2339)");
        assert_eq!(rgba("color-mix(in srgb, currentColor, red)"), Color::rgb(128, 0, 128));
    }

    #[test]
    fn color_mix() {
        assert_eq!(text("color-mix(in srgb, red, blue)"), "color(srgb 0.5 0 0.5)");
        assert_eq!(text("color-mix(in srgb, red 25%, blue)"), "color(srgb 0.25 0 0.75)");
        assert_eq!(text("color-mix(in srgb, 25% red, blue)"), "color(srgb 0.25 0 0.75)");
        assert_eq!(text("color-mix(in srgb, red, blue 25%)"), "color(srgb 0.75 0 0.25)");
    }

    #[test]
    fn color_mix_percentages_and_spaces() {
        assert_eq!(text("color-mix(in srgb, red 80%, blue 80%)"), "color(srgb 0.5 0 0.5)");
        // A sum that is less than 100% makes the alpha smaller.
        assert_eq!(text("color-mix(in srgb, red 20%, blue 20%)"), "color(srgb 0.5 0 0.5 / 0.4)");
        // The colors have the alpha as a factor while they are mixed.
        assert_eq!(text("color-mix(in srgb, rgb(255 0 0 / 0.5), blue)"), "color(srgb 0.333333 0 0.666667 / 0.75)");
        assert_eq!(text("color-mix(in srgb, red, transparent)"), "color(srgb 1 0 0 / 0.5)");
        assert_eq!(text("color-mix(in srgb-linear, red, blue)"), "color(srgb-linear 0.5 0 0.5)");
        assert_eq!(text("color-mix(in lab, lab(50 20 -30), lab(70 -20 30))"), "lab(60 0 0)");
        assert_eq!(text("color-mix(in oklab, oklab(0.2 0.1 0.1), oklab(0.6 -0.1 0.3) 75%)"), "oklab(0.5 -0.05 0.25)");
        assert_eq!(text("color-mix(oklab(0.2 0.1 0.1), oklab(0.6 -0.1 0.3))"), "oklab(0.4 0 0.2)");
        assert_eq!(text("color-mix(in xyz, color(xyz 0.2 0.4 0.6), color(xyz 0.4 0.2 0))"), "color(xyz-d65 0.3 0.3 0.3)");
        // The hue goes on the shorter arc if no method is given.
        assert_eq!(text("color-mix(in oklch, oklch(0.5 0.1 10), oklch(0.5 0.1 350))"), "oklch(0.5 0.1 0)");
        assert_eq!(text("color-mix(in oklch longer hue, oklch(0.5 0.1 10), oklch(0.5 0.1 350))"), "oklch(0.5 0.1 180)");
        assert_eq!(text("color-mix(in lch increasing hue, lch(50 10 350), lch(50 10 10))"), "lch(50 10 0)");
        assert_eq!(text("color-mix(in lch decreasing hue, lch(50 10 350), lch(50 10 10))"), "lch(50 10 180)");
        assert_eq!(text("color-mix(in hsl, hsl(0 100% 50%), hsl(120 100% 50%))"), "color(srgb 1 1 0)");
        assert_eq!(text("color-mix(in hwb, hwb(0 0% 0%), hwb(120 0% 0%))"), "color(srgb 1 1 0)");
        // A component that is `none` has the value of the other color. A gray has no hue.
        assert_eq!(text("color-mix(in oklch, oklch(0.4 0.2 none), oklch(0.6 0.1 90))"), "oklch(0.5 0.15 90)");
        assert_eq!(text("color-mix(in oklch, oklch(0.4 none none), oklch(0.6 none 90))"), "oklch(0.5 none 90)");
        assert_eq!(text("color-mix(in hsl, white, hsl(120 100% 50%))"), "color(srgb 0.625 0.875 0.625)");
        assert_eq!(rgba("color-mix(in srgb, white 50%, black)"), Color::rgb(128, 128, 128));
    }

    #[test]
    fn forms_that_are_not_valid() {
        for bad in [
            "rgb(from red r g)",
            "rgb(from red r, g, b)",
            "rgb(from red r g b, 0.5)",
            "rgb(from red h s l)",
            "rgb(from r g b)",
            "rgb(from red r g b alpha)",
            "rgb(r g b)",
            "hsl(from red r g b)",
            "hsl(from red h s l / 10deg)",
            "lab(from red l a c)",
            "oklch(from red l c x)",
            "color(from red srgb x y z)",
            "color(from red xyz r g b)",
            "color(from red lab l a b)",
            "color(red srgb r g b)",
            "rgb(from red calc(r + 10%) g b)",
            "rgb(from red calc(r + 10deg) g b)",
            "rgb(from red calc(r+1) g b)",
            "rgb(from red 10deg g b)",
            "hsl(from red 50% s l)",
            "rgb(from nocolor r g b)",
            "rgb(from red r g b) x",
            "rgb(10, 20 30)",
            "rgb(10, 20%, 30)",
            "rgb(none, 20, 30)",
            "hsl(120, 50, 50)",
            "hwb(120, 50%, 50%)",
            "lab(50, 20, 30)",
            "lab(50 20)",
            "lab(50 20 30 40)",
            "lab(50deg 20 30)",
            "color(srgb 1 0)",
            "color(lab 50 20 30)",
            "color(unknown 1 0 0)",
            "color-mix(in srgb, red)",
            "color-mix(in srgb red, blue)",
            "color-mix(in unknown, red, blue)",
            "color-mix(in srgb, red -10%, blue)",
            "color-mix(in srgb, red 150%, blue)",
            "color-mix(in srgb longer hue, red, blue)",
            "color-mix(in oklch longer, red, blue)",
            "color-mix(in srgb, red, blue, green)",
            "light-dark(red)",
            "oklch(0.5 0.1)",
        ] {
            assert!(parse(bad).is_none(), "{bad} parses");
        }
    }

    /// A color out of the sRGB gamut: the result has the hue of the color, and it is in the gamut.
    #[test]
    fn gamut_mapping() {
        // The green of Display P3 is out of the sRGB gamut. The clip of the color is rgb(0, 255, 0); the
        // mapped color keeps the lightness and the hue, so it is near that color.
        let c = rgba("color(display-p3 0 1 0)");
        assert!(c.g > 240 && c.r < 30 && c.b < 90, "{c:?}");
        // A lightness of 1 or more is white, and a lightness of 0 is black.
        assert_eq!(rgba("oklch(1 0.4 30)"), Color::WHITE);
        assert_eq!(rgba("oklch(0 0.4 30)"), Color::BLACK);
        // A color in the gamut does not change.
        assert_eq!(rgba("color(srgb 0.2 0.4 0.6)"), Color::rgb(51, 102, 153));
        // The lightness of the mapped color is the lightness of the color (difference less than the JND).
        let source = [0.7, 0.35, 150.0];
        let mapped = gamut_map(&AbsColor::new(Space::Oklch, source, 1.0, 0));
        let back = convert(mapped, Space::Srgb, Space::Oklch);
        assert!((back[0] - source[0]).abs() < 0.02 && (back[2] - source[2]).abs() < 4.0, "{back:?}");
        assert!(mapped.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn a_long_calculation_has_a_limit() {
        let long = format!("rgb(from red calc(r{}) g b)", " + 1".repeat(MAX_OPS));
        assert!(parse(&long).is_none());
        let short = format!("rgb(from currentColor calc(r{}) g b)", " + 1".repeat(20));
        assert_eq!(rgba(&short), Color::rgb(20, 0, 255));
    }
}
