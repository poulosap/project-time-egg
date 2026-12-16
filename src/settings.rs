//! The player's settings (`settings.ini` next to the exe), changed from the window's menu bar.
//! They only affect how the game is shown, heard and watched, never what the game does, so the
//! preserved edition stays faithful.

use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    Stacked,
    SideBySide,
    /// One screen fills the window; the other is a small picture-in-picture.
    Single,
    /// Each screen in its own window.
    Detached,
}

impl Layout {
    fn name(self) -> &'static str {
        match self {
            Layout::Stacked => "stacked",
            Layout::SideBySide => "side_by_side",
            Layout::Single => "single_pip",
            Layout::Detached => "detached",
        }
    }
}

/// Relative sizes of the two screens in the stacked and side-by-side layouts, as
/// (top screen, touch screen) weights: any pair (the Sliders window), or one of the presets.
pub type Sizes = (u32, u32);

/// The screen-size presets offered in the menu: (weights, name in settings.ini).
pub const SIZE_PRESETS: [(Sizes, &str); 5] = [((1, 1), "equal"), ((3, 2), "top_larger"), ((2, 1), "top_much_larger"), ((2, 3), "bottom_larger"), ((1, 2), "bottom_much_larger")];

/// Whether two weight pairs give the same proportions (3:2 = 150:100).
pub fn same_sizes(a: Sizes, b: Sizes) -> bool {
    u64::from(a.0) * u64::from(b.1) == u64::from(a.1) * u64::from(b.0)
}

/// The slider position for a weight pair: 0 equal, +50 the top screen twice the touch screen,
/// -50 the reverse.
pub fn sizes_to_slider(z: Sizes) -> i32 {
    let (t, b) = (f64::from(z.0.max(1)), f64::from(z.1.max(1)));
    let v = if t >= b { 100.0 - 100.0 * b / t } else { -(100.0 - 100.0 * t / b) };
    (v.round() as i32).clamp(-50, 50)
}

pub fn slider_to_sizes(v: i32) -> Sizes {
    let v = v.clamp(-50, 50);
    if v >= 0 { (100, (100 - v) as u32) } else { ((100 + v) as u32, 100) }
}

fn sizes_name(z: Sizes) -> String {
    SIZE_PRESETS.iter().find(|(p, _)| *p == z).map_or_else(|| format!("{}:{}", z.0, z.1), |(_, n)| (*n).to_string())
}

fn sizes_from(v: &str) -> Sizes {
    if let Some((_, z)) = SIZE_PRESETS.iter().map(|(z, n)| (n, *z)).find(|(n, _)| n.eq_ignore_ascii_case(v)) {
        return z;
    }
    let parsed = v.split_once(':').and_then(|(a, b)| Some((a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?)));
    match parsed {
        // Kept within the slider's range: neither screen under half the other.
        Some((t, b)) if t > 0 && b > 0 && t <= 2 * b && b <= 2 * t => (t, b),
        _ => (1, 1),
    }
}

/// Picture-in-picture corner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub const ALL: [Corner; 4] = [Corner::TopLeft, Corner::TopRight, Corner::BottomLeft, Corner::BottomRight];

    fn name(self) -> &'static str {
        match self {
            Corner::TopLeft => "top_left",
            Corner::TopRight => "top_right",
            Corner::BottomLeft => "bottom_left",
            Corner::BottomRight => "bottom_right",
        }
    }
}

/// How much sound is kept queued, in 512-sample buffers (about 16 ms each): less delay, or
/// more protection against stutter. Presets: low delay, normal, safe; the Sliders window sets
/// any value in `BUFFER_RANGE`.
pub const BUFFER_LOW: u32 = 3;
pub const BUFFER_NORMAL: u32 = 4;
pub const BUFFER_SAFE: u32 = 8;
pub const BUFFER_RANGE: std::ops::RangeInclusive<u32> = 2..=12;

pub const BUFFER_PRESETS: [u32; 3] = [BUFFER_LOW, BUFFER_NORMAL, BUFFER_SAFE];
pub const VOLUME_PRESETS: [u32; 4] = [100, 75, 50, 25];
pub const PIP_SIZE_PRESETS: [u32; 3] = [25, 33, 50];
pub const PIP_OPACITY_PRESETS: [u32; 4] = [25, 50, 75, 100];

/// The settings that can have a slider (analog ones), in the Sliders window's order.
pub const SLIDER_VOLUME: usize = 0;
pub const SLIDER_BUFFER: usize = 1;
pub const SLIDER_SIZES: usize = 2;
pub const SLIDER_PIP_SIZE: usize = 3;
pub const SLIDER_PIP_OPACITY: usize = 4;
/// Their names in settings.ini (`custom = ...`).
const SLIDER_NAMES: [&str; 5] = ["volume", "sound_buffer", "screen_sizes", "pip_size", "pip_opacity"];

fn nearest(v: u32, presets: &[u32]) -> u32 {
    presets.iter().copied().min_by_key(|p| p.abs_diff(v)).unwrap_or(v)
}

/// (target, refill-below) in 512-sample buffers.
pub fn buffer_levels(target: u32) -> (usize, usize) {
    let t = target.clamp(*BUFFER_RANGE.start(), *BUFFER_RANGE.end()) as usize;
    (t, (t / 2).max(1))
}

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub pause_unfocused: bool,
    /// Window size at start, as a multiple of the DS screens (0: the largest that fits).
    pub window_scale: u32,
    /// Draw with Direct3D 11 (opt-in; from the next start) instead of the standard renderer.
    pub renderer_d3d: bool,
    pub fullscreen: bool,
    pub integer_scaling: bool,
    /// Blend pixels when scaling (softer) instead of sharp blocks.
    pub smooth: bool,
    /// Show the colours as a particular DS screen did.
    pub colors: crate::colors::ColorMode,
    pub layout: Layout,
    pub swap_screens: bool,
    pub sizes: Sizes,
    pub pip_corner: Corner,
    /// Picture-in-picture width, percent of the main screen's width.
    pub pip_size: u32,
    /// Picture-in-picture opacity, percent.
    pub pip_opacity: u32,
    /// Size of the detached touch-screen window at start, as a multiple of the DS screen.
    pub second_scale: u32,
    pub perf_overlay: bool,
    /// 0–100.
    pub volume: u32,
    pub mute: bool,
    /// Sound queued, in 512-sample buffers (see `buffer_levels`).
    pub buffer: u32,
    /// Sliders allowed at all (off: every analog setting uses its menu presets only).
    pub sliders: bool,
    /// Per analog setting (`SLIDER_*`): set with its slider (custom) instead of the presets.
    pub custom: [bool; 5],
    pub game_priority: bool,
    /// Run the sound processor's (ARM7's) recompiled code instead of interpreting it: lighter
    /// on the CPU, same results. Off by default.
    pub sound_recompiled: bool,
    pub session_reports: bool,
    pub crash_reports: bool,
    /// Record every input from the start, so a problem can be replayed exactly.
    pub replay_log: bool,
    /// Code addresses remembered per processor for reports.
    pub history: u32,
    pub watchdog: bool,
    pub event_log: bool,
    /// Keep only this many newest report/crash folders and save backups.
    pub keep: u32,
    pub save_backups: bool,
    /// The one-time "below the minimum for smooth play" message has been shown on this PC.
    pub min_spec_noticed: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            pause_unfocused: false,
            window_scale: 2,
            renderer_d3d: false,
            fullscreen: false,
            integer_scaling: false,
            smooth: false,
            colors: crate::colors::ColorMode::Stored,
            layout: Layout::Stacked,
            swap_screens: false,
            sizes: (1, 1),
            pip_corner: Corner::BottomRight,
            pip_size: 33,
            pip_opacity: 100,
            second_scale: 2,
            perf_overlay: false,
            volume: 100,
            mute: false,
            buffer: BUFFER_NORMAL,
            sliders: false,
            custom: [false; 5],
            game_priority: true,
            sound_recompiled: false,
            session_reports: true,
            crash_reports: true,
            replay_log: true,
            history: 4096,
            watchdog: true,
            event_log: true,
            keep: 30,
            save_backups: true,
            min_spec_noticed: false,
        }
    }
}

fn yes(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "on" | "yes" | "true" | "1" => Some(true),
        "off" | "no" | "false" | "0" => Some(false),
        _ => None,
    }
}

fn on(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

impl Settings {
    pub fn load(path: &Path) -> Settings {
        let mut s = Settings::default();
        let Ok(text) = std::fs::read_to_string(path) else { return s };
        for line in text.lines().map(str::trim) {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let num = v.parse::<u32>().ok();
            match k {
                "pause_when_inactive" => s.pause_unfocused = yes(v).unwrap_or(s.pause_unfocused),
                "window_scale" => s.window_scale = num.unwrap_or(s.window_scale).min(8),
                "renderer" => s.renderer_d3d = v.eq_ignore_ascii_case("direct3d11"),
                "fullscreen" => s.fullscreen = yes(v).unwrap_or(s.fullscreen),
                "integer_scaling" => s.integer_scaling = yes(v).unwrap_or(s.integer_scaling),
                "smooth_scaling" => s.smooth = yes(v).unwrap_or(s.smooth),
                "colors" => s.colors = crate::colors::ColorMode::from_name(v),
                "layout" => {
                    s.layout = [Layout::Stacked, Layout::SideBySide, Layout::Single, Layout::Detached]
                        .into_iter()
                        .find(|l| l.name().eq_ignore_ascii_case(v))
                        .unwrap_or(Layout::Stacked)
                }
                "screen_sizes" => s.sizes = sizes_from(v),
                "pip_corner" => s.pip_corner = Corner::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(v)).unwrap_or(Corner::BottomRight),
                "pip_size" => s.pip_size = num.unwrap_or(s.pip_size).clamp(15, 60),
                "pip_opacity" => s.pip_opacity = num.unwrap_or(s.pip_opacity).clamp(10, 100),
                "second_window_scale" => s.second_scale = num.unwrap_or(s.second_scale).clamp(1, 4),
                "swap_screens" => s.swap_screens = yes(v).unwrap_or(s.swap_screens),
                "performance_overlay" => s.perf_overlay = yes(v).unwrap_or(s.perf_overlay),
                "volume" => s.volume = num.unwrap_or(s.volume).min(100),
                "mute" => s.mute = yes(v).unwrap_or(s.mute),
                "sound_buffer" => {
                    s.buffer = match v.to_ascii_lowercase().as_str() {
                        "low" => BUFFER_LOW,
                        "safe" => BUFFER_SAFE,
                        "normal" => BUFFER_NORMAL,
                        _ => num.unwrap_or(BUFFER_NORMAL).clamp(*BUFFER_RANGE.start(), *BUFFER_RANGE.end()),
                    }
                }
                "sliders" => s.sliders = yes(v).unwrap_or(s.sliders),
                "custom" => {
                    for (i, name) in SLIDER_NAMES.iter().enumerate() {
                        s.custom[i] = v.split(',').any(|x| x.trim().eq_ignore_ascii_case(name));
                    }
                }
                "game_priority" => s.game_priority = yes(v).unwrap_or(s.game_priority),
                "sound_processor" => s.sound_recompiled = v.eq_ignore_ascii_case("recompiled"),
                "session_reports" => s.session_reports = yes(v).unwrap_or(s.session_reports),
                "crash_reports" => s.crash_reports = yes(v).unwrap_or(s.crash_reports),
                "replay_log" => s.replay_log = yes(v).unwrap_or(s.replay_log),
                "history" => s.history = num.unwrap_or(s.history).clamp(256, 65_536),
                "hang_watchdog" => s.watchdog = yes(v).unwrap_or(s.watchdog),
                "event_log" => s.event_log = yes(v).unwrap_or(s.event_log),
                "keep_newest" => s.keep = num.unwrap_or(s.keep).clamp(1, 1000),
                "save_backups" => s.save_backups = yes(v).unwrap_or(s.save_backups),
                "min_spec_noticed" => s.min_spec_noticed = yes(v).unwrap_or(s.min_spec_noticed),
                _ => {}
            }
        }
        s.snap_to_presets();
        s
    }

    /// Whether this analog setting (`SLIDER_*`) is set by its slider.
    pub fn is_custom(&self, i: usize) -> bool {
        self.sliders && self.custom[i]
    }

    /// Put every analog setting that isn't custom on its nearest menu preset.
    pub fn snap_to_presets(&mut self) {
        if !self.is_custom(SLIDER_VOLUME) {
            self.volume = nearest(self.volume, &VOLUME_PRESETS);
        }
        if !self.is_custom(SLIDER_BUFFER) {
            self.buffer = nearest(self.buffer, &BUFFER_PRESETS);
        }
        if !self.is_custom(SLIDER_SIZES) && !SIZE_PRESETS.iter().any(|(z, _)| same_sizes(*z, self.sizes)) {
            let v = sizes_to_slider(self.sizes);
            self.sizes = SIZE_PRESETS.iter().map(|(z, _)| *z).min_by_key(|z| sizes_to_slider(*z).abs_diff(v)).unwrap_or((1, 1));
        }
        if !self.is_custom(SLIDER_PIP_SIZE) {
            self.pip_size = nearest(self.pip_size, &PIP_SIZE_PRESETS);
        }
        if !self.is_custom(SLIDER_PIP_OPACITY) {
            self.pip_opacity = nearest(self.pip_opacity, &PIP_OPACITY_PRESETS);
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let layout = self.layout.name();
        let buffer = match self.buffer {
            BUFFER_LOW => "low".to_string(),
            BUFFER_NORMAL => "normal".to_string(),
            BUFFER_SAFE => "safe".to_string(),
            n => n.to_string(),
        };
        let text = format!(
            "; Settings for this game, changed from the window's menu bar (or edit here).\n\
             ; They change only how the game is shown, heard and watched, never the game itself.\n\n\
             [game]\npause_when_inactive = {}\n\n\
             [view]\nwindow_scale = {}\nrenderer = {}\nfullscreen = {}\ninteger_scaling = {}\nsmooth_scaling = {}\nperformance_overlay = {}\ncolors = {}\n\n\
             [screens]\nlayout = {layout}\nswap_screens = {}\nscreen_sizes = {}\npip_corner = {}\n\
             pip_size = {}\npip_opacity = {}\nsecond_window_scale = {}\n\n\
             [sound]\nvolume = {}\nmute = {}\nsound_buffer = {buffer}\n\n\
             [sliders]\nsliders = {}\ncustom = {}\n\n\
             [advanced]\ngame_priority = {}\nsound_processor = {}\nsession_reports = {}\nsave_backups = {}\n\n\
             [diagnostics]\ncrash_reports = {}\nreplay_log = {}\nhistory = {}\nhang_watchdog = {}\n\
             event_log = {}\nkeep_newest = {}\nmin_spec_noticed = {}\n",
            on(self.pause_unfocused),
            self.window_scale,
            if self.renderer_d3d { "direct3d11" } else { "standard" },
            on(self.fullscreen),
            on(self.integer_scaling),
            on(self.smooth),
            on(self.perf_overlay),
            self.colors.name(),
            on(self.swap_screens),
            sizes_name(self.sizes),
            self.pip_corner.name(),
            self.pip_size,
            self.pip_opacity,
            self.second_scale,
            self.volume,
            on(self.mute),
            on(self.sliders),
            SLIDER_NAMES.iter().zip(self.custom).filter(|(_, c)| *c).map(|(n, _)| *n).collect::<Vec<_>>().join(", "),
            on(self.game_priority),
            if self.sound_recompiled { "recompiled" } else { "interpreted" },
            on(self.session_reports),
            on(self.save_backups),
            on(self.crash_reports),
            on(self.replay_log),
            self.history,
            on(self.watchdog),
            on(self.event_log),
            self.keep,
            on(self.min_spec_noticed),
        );
        std::fs::write(path, text)
    }
}

impl Settings {
    /// Put the screen arrangement back to the original (stacked, top above the touch screen).
    pub fn reset_screens(&mut self) {
        let d = Settings::default();
        self.layout = d.layout;
        self.swap_screens = d.swap_screens;
        self.sizes = d.sizes;
        self.pip_corner = d.pip_corner;
        self.pip_size = d.pip_size;
        self.pip_opacity = d.pip_opacity;
        self.second_scale = d.second_scale;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_size_slider() {
        // Presets land on the expected slider positions; positions map back to the same proportions.
        assert_eq!(sizes_to_slider((1, 1)), 0);
        assert_eq!(sizes_to_slider((2, 1)), 50);
        assert_eq!(sizes_to_slider((1, 2)), -50);
        assert_eq!(sizes_to_slider((3, 2)), 33);
        for v in -50..=50 {
            assert_eq!(sizes_to_slider(slider_to_sizes(v)), v);
        }
        assert!(same_sizes(slider_to_sizes(50), (2, 1)));
        assert!(same_sizes(slider_to_sizes(-50), (1, 2)));
    }

    #[test]
    fn ini_values_old_and_new() {
        let dir = std::env::temp_dir().join(format!("nds-recomp-settings-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("settings.ini");
        // Old preset names still read.
        std::fs::write(&p, "screen_sizes = top_much_larger\nsound_buffer = safe\n").unwrap();
        let s = Settings::load(&p);
        assert_eq!((s.sizes, s.buffer), ((2, 1), BUFFER_SAFE));
        // Slider values are written and read back; out-of-range values fall back safely.
        let s = Settings { sizes: (100, 80), buffer: 6, sliders: true, custom: [false, true, true, false, false], ..Default::default() };
        s.save(&p).unwrap();
        let back = Settings::load(&p);
        assert_eq!((back.sizes, back.buffer, back.sliders, back.custom), ((100, 80), 6, true, [false, true, true, false, false]));
        // Without sliders, the same values go to the nearest presets.
        std::fs::write(&p, "screen_sizes = 100:80\nsound_buffer = 6\nvolume = 60\n").unwrap();
        let s = Settings::load(&p);
        assert_eq!((s.sizes, s.buffer, s.volume), ((3, 2), BUFFER_NORMAL, 50));
        std::fs::write(&p, "sliders = on\ncustom = screen_sizes, sound_buffer\nscreen_sizes = 9:1\nsound_buffer = 99\n").unwrap();
        let s = Settings::load(&p);
        assert_eq!((s.sizes, s.buffer), ((1, 1), 12));
        assert_eq!(buffer_levels(BUFFER_LOW), (3, 1));
        assert_eq!(buffer_levels(BUFFER_SAFE), (8, 4));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
