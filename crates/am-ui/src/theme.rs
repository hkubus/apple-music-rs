//! Material 3 Expressive design system grounded in the Catppuccin palettes.
//!
//! Surfaces, text, and outlines come straight from official **Catppuccin Mocha**
//! (dark, the default) and **Catppuccin Latte** (light). Apple Music artwork ships
//! a `bg_color` hex string, so the running app re-seeds the *accent* from the
//! active track: the seed hue is snapped onto the nearest vivid Catppuccin pastel
//! (Mauve, Pink, Red, Peach, Yellow, Green, Teal, Sky, Blue, Lavender), which keeps
//! dynamic theming cohesive instead of inventing an off-brand tone.
//!
//! Tonal math (CIELAB conversion and gamut-mapped [`TonalPalette`] sampling) is
//! still used for the roles where a pure pendant does not exist: contrasted
//! container text and the light-scheme primary are sampled at a fixed tone of the
//! accent hue, so accessibility holds for every accent family.

use gpui::{Hsla, rgb, rgb_to_hsla};

/// Adds alpha manipulation to gpui's color type without another dependency.
pub trait AlphaExt {
    /// This color with the given alpha in `0.0..=1.0`.
    fn with_alpha(self, alpha: f32) -> Hsla;
}

impl AlphaExt for Hsla {
    fn with_alpha(self, alpha: f32) -> Hsla {
        Hsla {
            alpha: alpha.clamp(0.0, 1.0),
            ..self
        }
    }
}

/// Official Catppuccin Mocha (dark) palette.
pub mod mocha {
    use super::Rgb8;

    pub const ROSEWATER: Rgb8 = Rgb8::new(0xF5, 0xE0, 0xDC);
    pub const FLAMINGO: Rgb8 = Rgb8::new(0xF2, 0xCD, 0xCD);
    pub const PINK: Rgb8 = Rgb8::new(0xF5, 0xC2, 0xE7);
    pub const MAUVE: Rgb8 = Rgb8::new(0xCB, 0xA6, 0xF7);
    pub const RED: Rgb8 = Rgb8::new(0xF3, 0x8B, 0xA8);
    pub const MAROON: Rgb8 = Rgb8::new(0xEB, 0xA0, 0xAC);
    pub const PEACH: Rgb8 = Rgb8::new(0xFA, 0xB3, 0x87);
    pub const YELLOW: Rgb8 = Rgb8::new(0xF9, 0xE2, 0xAF);
    pub const GREEN: Rgb8 = Rgb8::new(0xA6, 0xE3, 0xA1);
    pub const TEAL: Rgb8 = Rgb8::new(0x94, 0xE2, 0xD5);
    pub const SKY: Rgb8 = Rgb8::new(0x89, 0xDC, 0xEB);
    pub const SAPPHIRE: Rgb8 = Rgb8::new(0x74, 0xC7, 0xEC);
    pub const BLUE: Rgb8 = Rgb8::new(0x89, 0xB4, 0xFA);
    pub const LAVENDER: Rgb8 = Rgb8::new(0xB4, 0xBE, 0xFE);
    pub const TEXT: Rgb8 = Rgb8::new(0xCD, 0xD6, 0xF4);
    pub const SUBTEXT1: Rgb8 = Rgb8::new(0xBA, 0xC2, 0xDE);
    pub const SUBTEXT0: Rgb8 = Rgb8::new(0xA6, 0xAD, 0xC8);
    pub const OVERLAY2: Rgb8 = Rgb8::new(0x93, 0x99, 0xB2);
    pub const OVERLAY1: Rgb8 = Rgb8::new(0x7F, 0x84, 0x9C);
    pub const OVERLAY0: Rgb8 = Rgb8::new(0x6C, 0x70, 0x86);
    pub const SURFACE2: Rgb8 = Rgb8::new(0x58, 0x5B, 0x70);
    pub const SURFACE1: Rgb8 = Rgb8::new(0x45, 0x47, 0x5A);
    pub const SURFACE0: Rgb8 = Rgb8::new(0x31, 0x32, 0x44);
    pub const BASE: Rgb8 = Rgb8::new(0x1E, 0x1E, 0x2E);
    pub const MANTLE: Rgb8 = Rgb8::new(0x18, 0x18, 0x25);
    pub const CRUST: Rgb8 = Rgb8::new(0x11, 0x11, 0x1B);
}

/// Official Catppuccin Latte (light) palette.
pub mod latte {
    use super::Rgb8;

    pub const ROSEWATER: Rgb8 = Rgb8::new(0xDC, 0x8A, 0x78);
    pub const FLAMINGO: Rgb8 = Rgb8::new(0xDD, 0x78, 0x78);
    pub const PINK: Rgb8 = Rgb8::new(0xEA, 0x76, 0xCB);
    pub const MAUVE: Rgb8 = Rgb8::new(0x88, 0x39, 0xEF);
    pub const RED: Rgb8 = Rgb8::new(0xD2, 0x0F, 0x39);
    pub const MAROON: Rgb8 = Rgb8::new(0xE6, 0x45, 0x53);
    pub const PEACH: Rgb8 = Rgb8::new(0xFE, 0x64, 0x0B);
    pub const YELLOW: Rgb8 = Rgb8::new(0xDF, 0x8E, 0x1D);
    pub const GREEN: Rgb8 = Rgb8::new(0x40, 0xA0, 0x2B);
    pub const TEAL: Rgb8 = Rgb8::new(0x17, 0x92, 0x99);
    pub const SKY: Rgb8 = Rgb8::new(0x04, 0xA5, 0xE5);
    pub const SAPPHIRE: Rgb8 = Rgb8::new(0x20, 0x9F, 0xB5);
    pub const BLUE: Rgb8 = Rgb8::new(0x1E, 0x66, 0xF5);
    pub const LAVENDER: Rgb8 = Rgb8::new(0x72, 0x87, 0xFD);
    pub const TEXT: Rgb8 = Rgb8::new(0x4C, 0x4F, 0x69);
    pub const SUBTEXT1: Rgb8 = Rgb8::new(0x5C, 0x5F, 0x77);
    pub const SUBTEXT0: Rgb8 = Rgb8::new(0x6C, 0x6F, 0x85);
    pub const OVERLAY2: Rgb8 = Rgb8::new(0x7C, 0x7F, 0x93);
    pub const OVERLAY1: Rgb8 = Rgb8::new(0x8C, 0x8F, 0xA1);
    pub const OVERLAY0: Rgb8 = Rgb8::new(0x9C, 0xA0, 0xB0);
    pub const SURFACE2: Rgb8 = Rgb8::new(0xAC, 0xB0, 0xBE);
    pub const SURFACE1: Rgb8 = Rgb8::new(0xBC, 0xC0, 0xCC);
    pub const SURFACE0: Rgb8 = Rgb8::new(0xCC, 0xD0, 0xDA);
    pub const BASE: Rgb8 = Rgb8::new(0xEF, 0xF1, 0xF5);
    pub const MANTLE: Rgb8 = Rgb8::new(0xE6, 0xE9, 0xEF);
    pub const CRUST: Rgb8 = Rgb8::new(0xDC, 0xE0, 0xE8);
}

/// Default seed: Catppuccin Mauve, the signature accent of the window.
pub const DEFAULT_SEED: Rgb8 = mocha::MAUVE;

/// Chroma below which a seed reads as neutral and falls back to [`DEFAULT_SEED`].
const NEUTRAL_CHROMA: f64 = 8.0;

/// 8-bit sRGB color used as the palette input and output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rgb8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb8 {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Parse `#RRGGBB`, `RRGGBB`, `#RGB`, or `RGB` (case-insensitive).
    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.trim();
        let hex = hex.strip_prefix('#').unwrap_or(hex);
        match hex.len() {
            3 => {
                let mut channels = [0u8; 3];
                for (slot, ch) in channels.iter_mut().zip(hex.chars()) {
                    let digit = ch.to_digit(16)? as u8;
                    *slot = digit * 17;
                }
                Some(Self::new(channels[0], channels[1], channels[2]))
            }
            6 => {
                let value = u32::from_str_radix(hex, 16).ok()?;
                Some(Self::new(
                    ((value >> 16) & 0xFF) as u8,
                    ((value >> 8) & 0xFF) as u8,
                    (value & 0xFF) as u8,
                ))
            }
            _ => None,
        }
    }

    /// Format as `#rrggbb`.
    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// Pack into the `0xRRGGBB` integer gpui's color helpers expect.
    pub const fn to_u32(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    /// WCAG relative luminance in `0.0..=1.0`.
    pub fn relative_luminance(self) -> f64 {
        0.2126 * linearize(self.r) + 0.7152 * linearize(self.g) + 0.0722 * linearize(self.b)
    }

    /// WCAG 2.1 contrast ratio against `other`, in `1.0..=21.0`.
    pub fn contrast_ratio(self, other: Rgb8) -> f64 {
        let (a, b) = (self.relative_luminance(), other.relative_luminance());
        let (lighter, darker) = if a > b { (a, b) } else { (b, a) };
        (lighter + 0.05) / (darker + 0.05)
    }

    /// True when the color reads as dark in CIELAB lightness terms.
    pub fn is_dark(self) -> bool {
        lab_from_rgb(self).0 < 50.0
    }

    /// Convert to gpui's color type.
    pub fn hsla(self) -> Hsla {
        rgb_to_hsla(rgb(self.to_u32()))
    }

    /// Convert to gpui's color type with an explicit alpha in `0.0..=1.0`.
    pub fn hsla_alpha(self, alpha: f32) -> Hsla {
        self.hsla().with_alpha(alpha.clamp(0.0, 1.0))
    }

    /// Linear blend toward `other` (`t = 0.0` keeps `self`, `1.0` returns `other`).
    pub fn mix(self, other: Rgb8, t: f32) -> Rgb8 {
        let t = t.clamp(0.0, 1.0);
        let channel = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgb8::new(
            channel(self.r, other.r),
            channel(self.g, other.g),
            channel(self.b, other.b),
        )
    }

    /// Blend toward white by `t`.
    pub fn lighten(self, t: f32) -> Rgb8 {
        self.mix(Rgb8::new(255, 255, 255), t)
    }

    /// Blend toward black by `t`.
    pub fn darken(self, t: f32) -> Rgb8 {
        self.mix(Rgb8::new(0, 0, 0), t)
    }
}

fn linearize(channel: u8) -> f64 {
    let c = channel as f64 / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn delinearize(channel: f64) -> f64 {
    if channel <= 0.003_130_8 {
        channel * 12.92
    } else {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    }
}

const WHITE_X: f64 = 0.950_47;
const WHITE_Z: f64 = 1.088_83;
const EPSILON: f64 = 216.0 / 24_389.0;
const KAPPA: f64 = 24_389.0 / 27.0;

fn lab_f(t: f64) -> f64 {
    if t > EPSILON {
        t.cbrt()
    } else {
        (KAPPA * t + 16.0) / 116.0
    }
}

fn lab_f_inv(t: f64) -> f64 {
    let cubed = t * t * t;
    if cubed > EPSILON {
        cubed
    } else {
        (116.0 * t - 16.0) / KAPPA
    }
}

/// Convert sRGB to CIELAB: lightness, a\*, b\*.
pub fn lab_from_rgb(color: Rgb8) -> (f64, f64, f64) {
    let r = linearize(color.r);
    let g = linearize(color.g);
    let b = linearize(color.b);
    let x = 0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b;
    let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175_0 * b;
    let z = 0.019_333_9 * r + 0.119_192_0 * g + 0.950_304_1 * b;
    let fx = lab_f(x / WHITE_X);
    let fy = lab_f(y);
    let fz = lab_f(z / WHITE_Z);
    (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))
}

/// Convert CIELAB to sRGB, returning `None` when the color is outside the sRGB gamut.
fn rgb_from_lab(lightness: f64, a: f64, b: f64) -> Option<Rgb8> {
    let fy = (lightness + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let x = WHITE_X * lab_f_inv(fx);
    let y = lab_f_inv(fy);
    let z = WHITE_Z * lab_f_inv(fz);
    let linear_r = 3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z;
    let linear_g = -0.969_266_0 * x + 1.876_010_8 * y + 0.041_556_0 * z;
    let linear_b = 0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z;
    let mut channels = [0u8; 3];
    for (slot, value) in channels.iter_mut().zip([linear_r, linear_g, linear_b]) {
        if !(-0.000_5..=1.000_5).contains(&value) {
            return None;
        }
        *slot = (delinearize(value.clamp(0.0, 1.0)) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    Some(Rgb8::new(channels[0], channels[1], channels[2]))
}

/// A Material 3 tonal palette: one hue/chroma pair sampled across lightness.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TonalPalette {
    /// Hue angle in degrees, `0.0..360.0`.
    pub hue: f64,
    /// Chroma in CIELAB (`0.0` is a pure neutral).
    pub chroma: f64,
}

impl TonalPalette {
    pub fn new(hue: f64, chroma: f64) -> Self {
        Self {
            hue: hue.rem_euclid(360.0),
            chroma: chroma.max(0.0),
        }
    }

    /// Build a palette from `seed`, rotating the hue and scaling the chroma.
    pub fn from_seed(seed: Rgb8, hue_shift: f64, chroma_scale: f64) -> Self {
        let (_, a, b) = lab_from_rgb(seed);
        let hue = b.atan2(a).to_degrees().rem_euclid(360.0);
        let chroma = a.hypot(b);
        Self::new(hue + hue_shift, chroma * chroma_scale)
    }

    /// Sample the palette at Material `tone` (`0` black, `100` white).
    ///
    /// Chroma is bisected down until the result fits in sRGB, which keeps hue and
    /// lightness exact while staying gamut-safe.
    pub fn tone(&self, tone: f64) -> Rgb8 {
        let lightness = tone.clamp(0.0, 100.0);
        let radians = self.hue.to_radians();
        let (sin, cos) = radians.sin_cos();
        if self.chroma <= 0.0 || lightness <= 0.0 || lightness >= 100.0 {
            let gray = (lightness.clamp(0.0, 100.0) / 100.0 * 255.0).round() as u8;
            return Rgb8::new(gray, gray, gray);
        }

        let mut low = 0.0;
        let mut high = self.chroma;
        let mut best = Rgb8::new(0, 0, 0);
        for _ in 0..24 {
            let mid = (low + high) / 2.0;
            match rgb_from_lab(lightness, mid * cos, mid * sin) {
                Some(rgb) => {
                    best = rgb;
                    low = mid;
                }
                None => high = mid,
            }
        }
        best
    }
}

/// One vivid Catppuccin accent family, in both flavors.
///
/// Dynamic theming snaps an artwork seed onto the nearest family so the accent is
/// always an authentic Catppuccin pastel rather than a generated approximation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatppuccinAccent {
    /// Family name, e.g. `"Mauve"`.
    pub name: &'static str,
    /// The Mocha (dark) pastel.
    pub mocha: Rgb8,
    /// The Latte (light) accent.
    pub latte: Rgb8,
}

/// The ten vivid accent families, ordered around the hue circle.
pub const CATPPUCCIN_ACCENTS: [CatppuccinAccent; 10] = [
    CatppuccinAccent {
        name: "Mauve",
        mocha: mocha::MAUVE,
        latte: latte::MAUVE,
    },
    CatppuccinAccent {
        name: "Pink",
        mocha: mocha::PINK,
        latte: latte::PINK,
    },
    CatppuccinAccent {
        name: "Red",
        mocha: mocha::RED,
        latte: latte::RED,
    },
    CatppuccinAccent {
        name: "Peach",
        mocha: mocha::PEACH,
        latte: latte::PEACH,
    },
    CatppuccinAccent {
        name: "Yellow",
        mocha: mocha::YELLOW,
        latte: latte::YELLOW,
    },
    CatppuccinAccent {
        name: "Green",
        mocha: mocha::GREEN,
        latte: latte::GREEN,
    },
    CatppuccinAccent {
        name: "Teal",
        mocha: mocha::TEAL,
        latte: latte::TEAL,
    },
    CatppuccinAccent {
        name: "Sky",
        mocha: mocha::SKY,
        latte: latte::SKY,
    },
    CatppuccinAccent {
        name: "Blue",
        mocha: mocha::BLUE,
        latte: latte::BLUE,
    },
    CatppuccinAccent {
        name: "Lavender",
        mocha: mocha::LAVENDER,
        latte: latte::LAVENDER,
    },
];

/// CIELAB hue of a color, in degrees.
fn lab_hue(color: Rgb8) -> f64 {
    let (_, a, b) = lab_from_rgb(color);
    b.atan2(a).to_degrees().rem_euclid(360.0)
}

/// Smallest angle between two hues, in degrees.
fn hue_distance(a: f64, b: f64) -> f64 {
    let diff = (a - b).abs() % 360.0;
    diff.min(360.0 - diff)
}

/// Index of the Catppuccin accent family a seed belongs to.
///
/// Neutral seeds (near-gray artwork) fall back to Mauve; everything else snaps to
/// the family with the closest CIELAB hue.
pub fn accent_index(seed: Rgb8) -> usize {
    let (_, a, b) = lab_from_rgb(seed);
    if a.hypot(b) < NEUTRAL_CHROMA {
        return 0;
    }
    let seed_hue = lab_hue(seed);
    let mut best = 0;
    let mut best_distance = f64::MAX;
    for (index, accent) in CATPPUCCIN_ACCENTS.iter().enumerate() {
        let distance = hue_distance(seed_hue, lab_hue(accent.mocha));
        if distance < best_distance {
            best_distance = distance;
            best = index;
        }
    }
    best
}

/// The accent family a seed belongs to.
pub fn accent_family(seed: Rgb8) -> &'static CatppuccinAccent {
    &CATPPUCCIN_ACCENTS[accent_index(seed)]
}

/// Material 3 Expressive tonal role set. Every field is a resolved sRGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct M3Theme {
    pub surface: Rgb8,
    pub surface_container_lowest: Rgb8,
    pub surface_container_low: Rgb8,
    pub surface_container: Rgb8,
    pub surface_container_high: Rgb8,
    pub surface_container_highest: Rgb8,
    pub primary: Rgb8,
    pub on_primary: Rgb8,
    pub primary_container: Rgb8,
    pub on_primary_container: Rgb8,
    pub secondary: Rgb8,
    pub on_secondary: Rgb8,
    pub secondary_container: Rgb8,
    pub on_secondary_container: Rgb8,
    pub tertiary: Rgb8,
    pub tertiary_container: Rgb8,
    pub on_tertiary_container: Rgb8,
    pub on_surface: Rgb8,
    pub on_surface_variant: Rgb8,
    pub outline: Rgb8,
    pub outline_variant: Rgb8,
    pub error: Rgb8,
    /// Seed the scheme was generated from.
    pub seed: Rgb8,
    /// Whether this is the dark or light variant.
    pub is_dark: bool,
}

impl M3Theme {
    /// Catppuccin Mocha scheme for `seed`.
    pub fn dark(seed: Rgb8) -> Self {
        Self::build(seed, true)
    }

    /// Catppuccin Latte scheme for `seed`.
    pub fn light(seed: Rgb8) -> Self {
        Self::build(seed, false)
    }

    /// Scheme for the requested appearance, defaulting to Catppuccin Mauve.
    pub fn from_seed(seed: Rgb8, dark: bool) -> Self {
        if dark {
            Self::dark(seed)
        } else {
            Self::light(seed)
        }
    }

    /// Re-derive the accent seed from album artwork, preferring `bg_color` then `text_color1`.
    pub fn seed_from_artwork(artwork: &am_api::Artwork) -> Rgb8 {
        artwork
            .bg_color
            .as_deref()
            .and_then(Rgb8::from_hex)
            .or_else(|| artwork.text_color1.as_deref().and_then(Rgb8::from_hex))
            .unwrap_or(DEFAULT_SEED)
    }

    /// Scheme seeded from album artwork, falling back to [`DEFAULT_SEED`].
    pub fn from_artwork(artwork: &am_api::Artwork, dark: bool) -> Self {
        Self::from_seed(Self::seed_from_artwork(artwork), dark)
    }

    /// The Catppuccin accent family this scheme snapped onto.
    pub fn accent(&self) -> &'static CatppuccinAccent {
        accent_family(self.seed)
    }

    fn build(seed: Rgb8, is_dark: bool) -> Self {
        let index = accent_index(seed);
        let family = &CATPPUCCIN_ACCENTS[index];
        // A neighbouring Catppuccin family keeps the tertiary role on-brand.
        let tertiary_family = &CATPPUCCIN_ACCENTS[(index + 4) % CATPPUCCIN_ACCENTS.len()];
        let palette = TonalPalette::from_seed(family.mocha, 0.0, 1.0);
        let tertiary_palette = TonalPalette::from_seed(tertiary_family.mocha, 0.0, 1.0);

        if is_dark {
            Self {
                surface: mocha::BASE,
                surface_container_lowest: mocha::CRUST,
                surface_container_low: mocha::MANTLE,
                surface_container: mocha::BASE,
                surface_container_high: mocha::SURFACE0,
                surface_container_highest: mocha::SURFACE1,
                primary: family.mocha,
                on_primary: mocha::CRUST,
                primary_container: mocha::SURFACE0.mix(family.mocha, 0.18),
                on_primary_container: palette.tone(90.0),
                secondary: family.mocha.mix(mocha::TEXT, 0.22),
                on_secondary: mocha::CRUST,
                secondary_container: mocha::SURFACE1.mix(family.mocha, 0.14),
                on_secondary_container: palette.tone(92.0),
                tertiary: tertiary_family.mocha,
                tertiary_container: mocha::SURFACE1.mix(tertiary_family.mocha, 0.14),
                on_tertiary_container: tertiary_palette.tone(92.0),
                on_surface: mocha::TEXT,
                on_surface_variant: mocha::SUBTEXT0,
                outline: mocha::OVERLAY0,
                outline_variant: mocha::SURFACE1,
                error: mocha::RED,
                seed,
                is_dark,
            }
        } else {
            Self {
                surface: latte::BASE,
                surface_container_lowest: latte::CRUST,
                surface_container_low: latte::MANTLE,
                surface_container: latte::BASE,
                surface_container_high: latte::SURFACE0,
                surface_container_highest: latte::SURFACE1,
                // Tone 40 keeps `on_primary` (Latte Base) at 5:1 for every accent.
                primary: palette.tone(40.0),
                on_primary: latte::BASE,
                primary_container: latte::BASE.mix(family.latte, 0.16),
                on_primary_container: palette.tone(25.0),
                secondary: palette.tone(45.0),
                on_secondary: latte::BASE,
                secondary_container: latte::BASE.mix(family.latte, 0.12),
                on_secondary_container: palette.tone(28.0),
                tertiary: tertiary_palette.tone(42.0),
                tertiary_container: latte::BASE.mix(tertiary_family.latte, 0.10),
                on_tertiary_container: tertiary_palette.tone(25.0),
                on_surface: latte::TEXT,
                on_surface_variant: latte::SUBTEXT0,
                outline: latte::OVERLAY0,
                outline_variant: latte::SURFACE1,
                error: latte::RED,
                seed,
                is_dark,
            }
        }
    }

    /// Ambient background: Catppuccin Base in both flavors.
    pub fn canvas(&self) -> Rgb8 {
        self.surface
    }

    /// Elevation overlay color for raised containers (cards, docks).
    pub fn elevated_surface(&self) -> Rgb8 {
        if self.is_dark {
            self.surface_container_high
        } else {
            self.surface_container_low
        }
    }
}

/// Expressive corner radii in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct M3Shape {
    pub extra_small: f32,
    pub small: f32,
    pub medium: f32,
    pub large: f32,
    pub extra_large: f32,
    pub extra_extra_large: f32,
    /// Fully rounded (pill) radius; large enough to out-round any widget we draw.
    pub full: f32,
}

impl M3Shape {
    /// Expressive shape scale: rounder containers and pill-shaped interactive targets.
    pub const EXPRESSIVE: Self = Self {
        extra_small: 6.0,
        small: 12.0,
        medium: 16.0,
        large: 20.0,
        extra_large: 24.0,
        extra_extra_large: 28.0,
        full: 9_999.0,
    };

    /// Squircle-ish radius for album art tiles at `size` pixels.
    pub fn artwork_corner(&self, size: f32) -> f32 {
        (size * 0.11).clamp(self.small, self.extra_large)
    }
}

impl Default for M3Shape {
    fn default() -> Self {
        Self::EXPRESSIVE
    }
}

/// Expressive type scale in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct M3TypeScale {
    pub display_large: f32,
    pub display_medium: f32,
    pub display_small: f32,
    pub headline_large: f32,
    pub headline_medium: f32,
    pub headline_small: f32,
    pub title_large: f32,
    pub title_medium: f32,
    pub title_small: f32,
    pub body_large: f32,
    pub body_medium: f32,
    pub body_small: f32,
    pub label_large: f32,
    pub label_medium: f32,
    pub label_small: f32,
}

impl M3TypeScale {
    pub const EXPRESSIVE: Self = Self {
        display_large: 57.0,
        display_medium: 45.0,
        display_small: 36.0,
        headline_large: 32.0,
        headline_medium: 28.0,
        headline_small: 24.0,
        title_large: 22.0,
        title_medium: 16.0,
        title_small: 14.0,
        body_large: 16.0,
        body_medium: 14.0,
        body_small: 12.0,
        label_large: 14.0,
        label_medium: 12.0,
        label_small: 11.0,
    };
}

impl Default for M3TypeScale {
    fn default() -> Self {
        Self::EXPRESSIVE
    }
}

/// Expressive motion tokens: spring-driven, slightly overshooting, quick to settle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct M3Motion {
    /// Seconds for shape morphs (play/pause pill, elevated hover cards).
    pub shape_morph_secs: f32,
    /// Seconds for tonal color cross-fades when artwork changes.
    pub theme_fade_secs: f32,
    /// Milliseconds between playback position refreshes.
    pub position_tick_ms: u64,
}

impl M3Motion {
    pub const EXPRESSIVE: Self = Self {
        shape_morph_secs: 0.18,
        theme_fade_secs: 0.45,
        position_tick_ms: 200,
    };
}

impl Default for M3Motion {
    fn default() -> Self {
        Self::EXPRESSIVE
    }
}

/// Material 3 elevation shadow parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct M3Elevation {
    pub blur: f32,
    pub y_offset: f32,
    pub alpha: f32,
}

impl M3Elevation {
    /// Level 0..=5, matching Material 3's elevation overlay steps.
    pub fn level(level: u8) -> Self {
        let (blur, y_offset, alpha) = match level {
            0 => (0.0, 0.0, 0.0),
            1 => (6.0, 1.0, 0.10),
            2 => (12.0, 2.0, 0.14),
            3 => (18.0, 4.0, 0.18),
            4 => (26.0, 6.0, 0.22),
            _ => (34.0, 8.0, 0.26),
        };
        Self {
            blur,
            y_offset,
            alpha,
        }
    }
}

/// Complete Material 3 Expressive token bundle handed to every component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct M3Tokens {
    pub theme: M3Theme,
    pub shape: M3Shape,
    pub type_scale: M3TypeScale,
    pub motion: M3Motion,
}

impl M3Tokens {
    pub fn new(theme: M3Theme) -> Self {
        Self {
            theme,
            shape: M3Shape::EXPRESSIVE,
            type_scale: M3TypeScale::EXPRESSIVE,
            motion: M3Motion::EXPRESSIVE,
        }
    }

    /// Tokens for the default Catppuccin Mauve seed.
    pub fn apple_music(dark: bool) -> Self {
        Self::new(M3Theme::from_seed(DEFAULT_SEED, dark))
    }

    /// Re-seed the accent from album artwork while keeping shape/type/motion tokens.
    pub fn with_seed(self, seed: Rgb8) -> Self {
        Self {
            theme: M3Theme::from_seed(seed, self.theme.is_dark),
            ..self
        }
    }

    /// Same seed, dark or light: the Settings screen's theme toggle.
    pub fn with_dark(self, dark: bool) -> Self {
        Self {
            theme: M3Theme::from_seed(self.theme.seed, dark),
            ..self
        }
    }

    /// Whether the window is currently dark.
    pub fn is_dark(&self) -> bool {
        self.theme.is_dark
    }

    pub fn fg(&self) -> Hsla {
        self.theme.on_surface.hsla()
    }

    pub fn fg_variant(&self) -> Hsla {
        self.theme.on_surface_variant.hsla()
    }

    pub fn accent(&self) -> Hsla {
        self.theme.primary.hsla()
    }

    pub fn on_accent(&self) -> Hsla {
        self.theme.on_primary.hsla()
    }

    pub fn accent_container(&self) -> Hsla {
        self.theme.primary_container.hsla()
    }

    pub fn on_accent_container(&self) -> Hsla {
        self.theme.on_primary_container.hsla()
    }

    pub fn canvas(&self) -> Hsla {
        self.theme.canvas().hsla()
    }

    pub fn surface(&self) -> Hsla {
        self.theme.surface.hsla()
    }

    pub fn surface_low(&self) -> Hsla {
        self.theme.surface_container_low.hsla()
    }

    pub fn surface_lowest(&self) -> Hsla {
        self.theme.surface_container_lowest.hsla()
    }

    pub fn surface_high(&self) -> Hsla {
        self.theme.surface_container_high.hsla()
    }

    pub fn surface_highest(&self) -> Hsla {
        self.theme.surface_container_highest.hsla()
    }

    pub fn outline(&self) -> Hsla {
        self.theme.outline.hsla()
    }

    pub fn outline_variant(&self) -> Hsla {
        self.theme.outline_variant.hsla()
    }

    pub fn secondary_container(&self) -> Hsla {
        self.theme.secondary_container.hsla()
    }

    pub fn on_secondary_container(&self) -> Hsla {
        self.theme.on_secondary_container.hsla()
    }

    pub fn error(&self) -> Hsla {
        self.theme.error.hsla()
    }

    /// Expressive corner radii in pixels.
    pub fn radius(&self, radius: f32) -> gpui::Pixels {
        gpui::px(radius)
    }
}

impl Default for M3Tokens {
    /// Mocha by default: the window must never open in a washed-out light scheme
    /// just because the platform reports a bright appearance.
    fn default() -> Self {
        Self::apple_music(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_api::Artwork;

    fn artwork(bg: Option<&str>, text1: Option<&str>) -> Artwork {
        Artwork {
            width: None,
            height: None,
            url: "https://example.com/{w}x{h}.jpg".into(),
            bg_color: bg.map(str::to_string),
            text_color1: text1.map(str::to_string),
            text_color2: None,
            text_color3: None,
            text_color4: None,
        }
    }

    #[test]
    fn hex_parsing_accepts_common_spellings() {
        let expected = Rgb8::new(0xFA, 0x2D, 0x48);
        assert_eq!(Rgb8::from_hex("#FA2D48"), Some(expected));
        assert_eq!(Rgb8::from_hex("fa2d48"), Some(expected));
        assert_eq!(Rgb8::from_hex("  #fa2d48  "), Some(expected));
        assert_eq!(Rgb8::from_hex("#f24"), Some(Rgb8::new(0xFF, 0x22, 0x44)));
        assert_eq!(Rgb8::from_hex("#12345"), None);
        assert_eq!(Rgb8::from_hex("not-a-color"), None);
        assert_eq!(Rgb8::from_hex(""), None);
    }

    #[test]
    fn hex_round_trip() {
        let color = Rgb8::from_hex("#1db954").unwrap();
        assert_eq!(color.to_hex(), "#1db954");
        assert_eq!(Rgb8::from_hex(&color.to_hex()), Some(color));
        assert_eq!(color.to_u32(), 0x001D_B954);
    }

    #[test]
    fn lab_conversion_matches_known_values() {
        let white = lab_from_rgb(Rgb8::new(255, 255, 255));
        assert!((white.0 - 100.0).abs() < 0.5, "white L* {}", white.0);
        let black = lab_from_rgb(Rgb8::new(0, 0, 0));
        assert!(black.0.abs() < 0.5, "black L* {}", black.0);
        let base = lab_from_rgb(mocha::BASE);
        assert!((base.0 - 12.0).abs() < 1.0, "mocha base L* {}", base.0);
    }

    #[test]
    fn tonal_palette_spans_black_to_white() {
        let palette = TonalPalette::new(25.0, 60.0);
        let dark = palette.tone(0.0);
        let light = palette.tone(100.0);
        assert_eq!(dark, Rgb8::new(0, 0, 0));
        assert_eq!(light, Rgb8::new(255, 255, 255));
        let mid = palette.tone(50.0);
        assert!(!mid.is_dark() || mid.relative_luminance() > 0.05);
        assert!(mid.relative_luminance() > dark.relative_luminance());
        assert!(mid.relative_luminance() < light.relative_luminance());
    }

    #[test]
    fn tonal_palette_keeps_hue_across_tones() {
        let palette = TonalPalette::new(25.0, 50.0);
        let mid_low = lab_from_rgb(palette.tone(40.0));
        let mid_high = lab_from_rgb(palette.tone(80.0));
        let hue_low = mid_low.1.atan2(mid_low.2);
        let hue_high = mid_high.1.atan2(mid_high.2);
        assert!(
            (hue_low - hue_high).abs() < 0.35,
            "hue drifted: {hue_low} vs {hue_high}"
        );
    }

    #[test]
    fn gamut_mapping_never_produces_out_of_range_channels() {
        // Force an impossible chroma to make sure bisection clamps instead of panicking.
        let palette = TonalPalette::new(140.0, 400.0);
        for tone in [10.0, 30.0, 50.0, 70.0, 90.0] {
            let color = palette.tone(tone);
            let (l, _, _) = lab_from_rgb(color);
            assert!((l - tone).abs() < 6.0, "tone {tone} produced L* {l}");
        }
    }

    #[test]
    fn dark_scheme_is_catppuccin_mocha() {
        let theme = M3Theme::dark(DEFAULT_SEED);
        assert!(theme.is_dark);
        assert_eq!(theme.surface, mocha::BASE);
        assert_eq!(theme.canvas(), mocha::BASE);
        assert_eq!(theme.surface_container_lowest, mocha::CRUST);
        assert_eq!(theme.surface_container_low, mocha::MANTLE);
        assert_eq!(theme.surface_container, mocha::BASE);
        assert_eq!(theme.surface_container_high, mocha::SURFACE0);
        assert_eq!(theme.surface_container_highest, mocha::SURFACE1);
        assert_eq!(theme.on_surface, mocha::TEXT);
        assert_eq!(theme.on_surface_variant, mocha::SUBTEXT0);
        assert_eq!(theme.outline, mocha::OVERLAY0);
        assert_eq!(theme.outline_variant, mocha::SURFACE1);
        assert_eq!(theme.error, mocha::RED);
        assert_eq!(theme.on_primary, mocha::CRUST);
        // Mauve seed keeps the exact Catppuccin pastel as the accent.
        assert_eq!(theme.primary, mocha::MAUVE);
        assert_eq!(theme.accent().name, "Mauve");
    }

    #[test]
    fn light_scheme_is_catppuccin_latte() {
        let theme = M3Theme::light(DEFAULT_SEED);
        assert!(!theme.is_dark);
        assert_eq!(theme.surface, latte::BASE);
        assert_eq!(theme.canvas(), latte::BASE);
        assert_eq!(theme.surface_container_lowest, latte::CRUST);
        assert_eq!(theme.surface_container_low, latte::MANTLE);
        assert_eq!(theme.surface_container_high, latte::SURFACE0);
        assert_eq!(theme.surface_container_highest, latte::SURFACE1);
        assert_eq!(theme.on_surface, latte::TEXT);
        assert_eq!(theme.on_surface_variant, latte::SUBTEXT0);
        assert_eq!(theme.outline, latte::OVERLAY0);
        assert_eq!(theme.on_primary, latte::BASE);
        assert!(theme.surface.relative_luminance() > 0.85);
    }

    #[test]
    fn tokens_default_to_mocha_dark() {
        let tokens = M3Tokens::default();
        assert!(tokens.is_dark(), "the window must boot in Catppuccin Mocha");
        assert_eq!(tokens.theme.surface, mocha::BASE);
        assert_eq!(M3Tokens::apple_music(true), tokens);
        assert!(!M3Tokens::apple_music(false).is_dark());
    }

    #[test]
    fn tokens_toggle_appearance_without_losing_the_seed() {
        let tokens = M3Tokens::apple_music(true);
        assert!(tokens.is_dark());

        let light = tokens.with_dark(false);
        assert!(!light.is_dark());
        assert_eq!(light.theme.seed, tokens.theme.seed);
        assert_eq!(light.shape, tokens.shape);
        assert_ne!(light.surface(), tokens.surface());
        assert_eq!(light.theme.surface, latte::BASE);
        assert_eq!(light.theme.surface_container_high, latte::SURFACE0);

        let (re_light, re_dark) = (light.with_dark(false), light.with_dark(true));
        assert!(!re_light.is_dark());
        assert!(re_dark.is_dark());
        assert_eq!(re_dark.theme.surface, mocha::BASE);
    }

    #[test]
    fn surface_containers_step_away_from_the_base_in_dark() {
        let dark = M3Theme::dark(DEFAULT_SEED);
        let tones = [
            dark.surface_container_lowest,
            dark.surface_container_low,
            dark.surface_container,
            dark.surface_container_high,
            dark.surface_container_highest,
        ];
        for pair in tones.windows(2) {
            assert!(
                pair[0].relative_luminance() < pair[1].relative_luminance(),
                "dark containers must ascend in lightness: {:?} -> {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn surface_containers_step_away_from_the_base_in_light() {
        let light = M3Theme::light(DEFAULT_SEED);
        // Base is the brightest surface; raised containers tint darker.
        assert!(
            light.surface.relative_luminance() > light.surface_container_high.relative_luminance()
        );
        assert!(
            light.surface_container_high.relative_luminance()
                > light.surface_container_highest.relative_luminance()
        );
        // Wells (crust/mantle) sit below the base but above Surface0.
        assert!(
            light.surface_container_lowest.relative_luminance()
                < light.surface.relative_luminance()
        );
        assert!(
            light.surface_container_lowest.relative_luminance()
                > light.surface_container_high.relative_luminance()
        );
    }

    #[test]
    fn contrast_meets_material_accessibility_targets() {
        // Latte Subtext0 on Base is 4.4:1 (official Catppuccin ships it that way), so
        // the light scheme gets its own bar for secondary text.
        for (theme, variant_minimum) in [
            (M3Theme::dark(DEFAULT_SEED), 4.5),
            (M3Theme::light(DEFAULT_SEED), 4.2),
        ] {
            let tiers = [
                ("on_surface/surface", theme.on_surface, theme.surface, 7.0),
                (
                    "on_surface_variant/surface",
                    theme.on_surface_variant,
                    theme.surface,
                    variant_minimum,
                ),
                ("on_primary/primary", theme.on_primary, theme.primary, 4.5),
                (
                    "on_primary_container/primary_container",
                    theme.on_primary_container,
                    theme.primary_container,
                    4.5,
                ),
                (
                    "on_secondary_container/secondary_container",
                    theme.on_secondary_container,
                    theme.secondary_container,
                    4.5,
                ),
                (
                    "on_tertiary_container/tertiary_container",
                    theme.on_tertiary_container,
                    theme.tertiary_container,
                    4.5,
                ),
                ("outline/surface", theme.outline, theme.surface, 2.2),
            ];
            for (label, fg, bg, minimum) in tiers {
                let ratio = fg.contrast_ratio(bg);
                assert!(
                    ratio >= minimum,
                    "{label} contrast {ratio:.2} < {minimum} in {:?} mode",
                    theme.is_dark
                );
            }
        }
    }

    #[test]
    fn every_accent_family_stays_legible_in_both_flavors() {
        for accent in CATPPUCCIN_ACCENTS {
            // The app keeps one artwork seed across the appearance toggle, so both
            // flavors are derived from the same snap family.
            for (seed, dark) in [(accent.mocha, true), (accent.mocha, false)] {
                let theme = M3Theme::from_seed(seed, dark);
                assert_eq!(theme.accent().name, accent.name);
                for (label, fg, bg) in [
                    ("on_primary/primary", theme.on_primary, theme.primary),
                    (
                        "on_primary_container/primary_container",
                        theme.on_primary_container,
                        theme.primary_container,
                    ),
                    ("on_surface/surface", theme.on_surface, theme.surface),
                ] {
                    let ratio = fg.contrast_ratio(bg);
                    assert!(ratio >= 4.5, "{} {label} contrast {ratio:.2}", accent.name);
                }
            }
        }
    }

    #[test]
    fn palette_is_deterministic_and_seed_sensitive() {
        let a = M3Theme::dark(DEFAULT_SEED);
        let b = M3Theme::dark(DEFAULT_SEED);
        assert_eq!(a, b);

        let other = M3Theme::dark(Rgb8::new(0x1D, 0xB9, 0x54));
        assert_ne!(a.primary, other.primary);
        assert_eq!(other.seed, Rgb8::new(0x1D, 0xB9, 0x54));
        // Surfaces stay Catppuccin: only the accent follows the artwork.
        assert_eq!(a.surface, other.surface);
        assert_eq!(a.on_surface, other.on_surface);
    }

    #[test]
    fn seed_extracted_from_artwork_metadata() {
        let with_bg = artwork(Some("#1DB954"), Some("#FFFFFF"));
        assert_eq!(
            M3Theme::seed_from_artwork(&with_bg),
            Rgb8::new(0x1D, 0xB9, 0x54)
        );

        let text_only = artwork(None, Some("#ff2d55"));
        assert_eq!(
            M3Theme::seed_from_artwork(&text_only),
            Rgb8::new(0xFF, 0x2D, 0x55)
        );

        let invalid = artwork(Some("nope"), Some("#00ff00"));
        assert_eq!(
            M3Theme::seed_from_artwork(&invalid),
            Rgb8::new(0x00, 0xFF, 0x00)
        );

        let missing = artwork(None, None);
        assert_eq!(M3Theme::seed_from_artwork(&missing), DEFAULT_SEED);
    }

    #[test]
    fn seeds_snap_onto_catppuccin_accent_families() {
        assert_eq!(accent_family(DEFAULT_SEED).name, "Mauve");
        assert_eq!(
            accent_family(Rgb8::from_hex("#1DB954").unwrap()).name,
            "Green"
        );
        assert_eq!(
            accent_family(Rgb8::from_hex("#A81E43").unwrap()).name,
            "Red"
        );
        assert_eq!(
            accent_family(Rgb8::from_hex("#C2410C").unwrap()).name,
            "Peach"
        );
        assert_eq!(
            accent_family(Rgb8::from_hex("#1B6E7A").unwrap()).name,
            "Sky"
        );
        assert_eq!(
            accent_family(Rgb8::from_hex("#5B2C8D").unwrap()).name,
            "Mauve"
        );
        // Neutral artwork falls back to Mauve rather than an off-brand tone.
        assert_eq!(accent_family(Rgb8::new(0x30, 0x30, 0x30)).name, "Mauve");
        assert_eq!(accent_family(Rgb8::new(0xFF, 0xFF, 0xFF)).name, "Mauve");
    }

    #[test]
    fn snapped_primary_is_always_a_vivid_catppuccin_pastel() {
        for hex in [
            "#1DB954", "#2D5BFA", "#FA2D48", "#5B2C8D", "#C2410C", "#00A896", "#7B2CBF",
        ] {
            let seed = Rgb8::from_hex(hex).unwrap();
            let theme = M3Theme::dark(seed);
            assert!(
                CATPPUCCIN_ACCENTS
                    .iter()
                    .any(|accent| accent.mocha == theme.primary),
                "{hex} produced a non-Catppuccin primary {:?}",
                theme.primary
            );
            // A vivid pastel, not a muddy mid-tone.
            let chroma = {
                let (_, a, b) = lab_from_rgb(theme.primary);
                a.hypot(b)
            };
            assert!(chroma > 20.0, "{hex} primary chroma {chroma:.1} too low");
        }
    }

    #[test]
    fn theme_from_artwork_shifts_primary_with_artwork_color() {
        let purple = artwork(Some("#5B2C8D"), None);
        let green = artwork(Some("#1DB954"), None);
        let purple_theme = M3Theme::from_artwork(&purple, true);
        let green_theme = M3Theme::from_artwork(&green, true);

        assert_ne!(purple_theme.primary, green_theme.primary);
        assert!(
            hue_distance(lab_hue(purple_theme.primary), lab_hue(green_theme.primary)) > 60.0,
            "primaries must track their artwork hue"
        );
        // A purple seed must not come back green, and a green seed must not come back purple.
        assert!(purple_theme.primary.r > purple_theme.primary.g);
        assert!(green_theme.primary.g > green_theme.primary.r);
    }

    #[test]
    fn expressive_tokens_are_pill_and_rounded() {
        let shape = M3Shape::EXPRESSIVE;
        assert_eq!(shape.extra_large, 24.0);
        assert_eq!(shape.extra_extra_large, 28.0);
        assert!(shape.full >= 9_999.0);
        assert!(shape.artwork_corner(200.0) > shape.medium);
        assert!(shape.artwork_corner(40.0) == shape.small);
    }

    #[test]
    fn type_scale_is_ordered() {
        let t = M3TypeScale::EXPRESSIVE;
        assert!(t.display_large > t.display_medium);
        assert!(t.display_medium > t.display_small);
        assert!(t.display_small > t.headline_large);
        assert!(t.headline_large > t.title_large);
        assert!(t.title_large > t.body_large);
        assert!(t.body_large >= t.body_medium);
        assert!(t.body_small > 0.0);
        assert!(t.label_small > 0.0);
    }

    #[test]
    fn elevation_levels_grow() {
        let mut previous = M3Elevation::level(0);
        for level in 1..=5 {
            let current = M3Elevation::level(level);
            assert!(current.blur > previous.blur);
            assert!(current.alpha > previous.alpha);
            assert!(current.y_offset >= previous.y_offset);
            previous = current;
        }
    }

    #[test]
    fn colors_convert_to_gpui_hsla() {
        let color = Rgb8::new(0xFA, 0x2D, 0x48);
        let hsla = color.hsla();
        assert_eq!(hsla.alpha, 1.0);
        let translucent = color.hsla_alpha(0.5);
        assert!((translucent.alpha - 0.5).abs() < f32::EPSILON);
    }
}
