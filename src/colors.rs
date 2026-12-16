//! Colours mode: show the game's colours as a particular DS screen showed them. The game's
//! colours are 15-bit; each mode is a 32768-entry lookup table applied only when drawing, so
//! the game itself is untouched. "As stored" shows the colour values exactly.
//!
//! Each screen profile is a small model of that screen: gamma (how dark mid-tones look), a
//! colour mix (how much each primary bleeds into the others, i.e. saturation and tint) and a
//! brightness. The numbers approximate the known look of each screen; they are not
//! measurements and can be tuned.

use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColorMode {
    Stored,
    Ds,
    DsLite,
    Dsi,
    ThreeDs,
}

impl ColorMode {
    pub const ALL: [ColorMode; 5] = [ColorMode::Stored, ColorMode::Ds, ColorMode::DsLite, ColorMode::Dsi, ColorMode::ThreeDs];

    pub fn name(self) -> &'static str {
        match self {
            ColorMode::Stored => "stored",
            ColorMode::Ds => "ds",
            ColorMode::DsLite => "ds_lite",
            ColorMode::Dsi => "dsi",
            ColorMode::ThreeDs => "3ds",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ColorMode::Stored => "As stored (exact colour values)",
            ColorMode::Ds => "Original DS screen",
            ColorMode::DsLite => "DS Lite screen",
            ColorMode::Dsi => "DSi screen",
            ColorMode::ThreeDs => "3DS screen (DS games)",
        }
    }

    pub fn from_name(v: &str) -> ColorMode {
        ColorMode::ALL.into_iter().find(|m| m.name().eq_ignore_ascii_case(v)).unwrap_or(ColorMode::Stored)
    }

    /// (gamma of the screen, colour mix rows for R G B, brightness).
    fn profile(self) -> (f32, [[f32; 3]; 3], f32) {
        match self {
            ColorMode::Stored => (2.2, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], 1.0),
            // Front-lit TN panel: darker mid-tones, washed-out colours, a little dim.
            ColorMode::Ds => (2.55, [[0.80, 0.14, 0.06], [0.10, 0.78, 0.12], [0.06, 0.16, 0.78]], 0.93),
            // Brighter back-light, livelier colours, slightly cool.
            ColorMode::DsLite => (2.35, [[0.90, 0.08, 0.02], [0.05, 0.89, 0.06], [0.02, 0.08, 0.92]], 1.0),
            // Similar to the Lite, a touch warmer and softer.
            ColorMode::Dsi => (2.4, [[0.89, 0.09, 0.02], [0.07, 0.86, 0.07], [0.03, 0.11, 0.86]], 0.98),
            // DS games on a 3DS: close to the data, slightly warm and less saturated.
            ColorMode::ThreeDs => (2.3, [[0.93, 0.06, 0.01], [0.04, 0.92, 0.04], [0.02, 0.07, 0.91]], 0.99),
        }
    }
}

/// The lookup table for a mode: index = 5-bit red << 10 | green << 5 | blue, value = 0x00RRGGBB.
fn table(mode: ColorMode) -> &'static [u32] {
    static TABLES: [OnceLock<Vec<u32>>; 5] = [OnceLock::new(), OnceLock::new(), OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let i = ColorMode::ALL.iter().position(|m| *m == mode).unwrap_or(0);
    TABLES[i].get_or_init(|| {
        let (gamma, mix, bright) = mode.profile();
        (0..32768u32)
            .map(|c| {
                let lin = |v: u32| (v as f32 / 31.0).powf(gamma);
                let (r, g, b) = (lin(c >> 10), lin((c >> 5) & 31), lin(c & 31));
                let out = |row: [f32; 3]| {
                    let v = (row[0] * r + row[1] * g + row[2] * b) * bright;
                    (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0 + 0.5) as u32
                };
                (out(mix[0]) << 16) | (out(mix[1]) << 8) | out(mix[2])
            })
            .collect()
    })
}

/// The pixels (0x00RRGGBB, made from 15-bit colours) as shown in this mode.
pub fn apply(mode: ColorMode, px: &[u32]) -> Vec<u32> {
    let t = table(mode);
    px.iter().map(|&c| t[(((c >> 19) & 31) << 10 | ((c >> 11) & 31) << 5 | ((c >> 3) & 31)) as usize]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_keeps_the_colours() {
        let px = [0x00F8_F8F8, 0x0000_0000, 0x00F8_0000, 0x0008_1018];
        let out = apply(ColorMode::Stored, &px);
        // Same colour, re-expanded from 5 bits (top bits kept).
        for (a, b) in px.iter().zip(&out) {
            for sh in [16, 8, 0] {
                assert_eq!((a >> sh) & 0xF8, (b >> sh) & 0xF8);
            }
        }
    }

    #[test]
    fn original_ds_is_darker_and_softer() {
        let red = 0x00F8_0000;
        let out = apply(ColorMode::Ds, &[red, 0x0080_8080])[..].to_vec();
        assert!((out[0] >> 16) & 255 < 0xF8 && (out[0] >> 8) & 255 > 0); // less pure red
        assert!((out[1] >> 16) & 255 < 0x80); // darker mid-grey
    }
}
