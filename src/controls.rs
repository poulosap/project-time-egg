//! Controls: which keyboard key and which controller button press each DS button, reading
//! controllers (XInput: Xbox-style pads and most modern pads), and the `controls.ini` file next
//! to the exe that remembers the choices (changed in the Controls window, see `menubar`).

#![allow(unsafe_code)]

use crate::runtime::key_bit;
use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};
use winit::keyboard::KeyCode;

/// The DS buttons in menu order: (name used by `key_bit` and the ini file, label).
pub const BUTTONS: [(&str, &str); 12] = [
    ("a", "A"),
    ("b", "B"),
    ("x", "X"),
    ("y", "Y"),
    ("l", "L"),
    ("r", "R"),
    ("start", "Start"),
    ("select", "Select"),
    ("up", "Up"),
    ("down", "Down"),
    ("left", "Left"),
    ("right", "Right"),
];

/// Controller inputs as bits: XInput's button bits, plus triggers and left-stick directions.
pub const PAD: [(u32, &str); 20] = [
    (0x0001, "DPadUp"),
    (0x0002, "DPadDown"),
    (0x0004, "DPadLeft"),
    (0x0008, "DPadRight"),
    (0x0010, "Start"),
    (0x0020, "Back"),
    (0x0040, "LS"),
    (0x0080, "RS"),
    (0x0100, "LB"),
    (0x0200, "RB"),
    (0x1000, "A"),
    (0x2000, "B"),
    (0x4000, "X"),
    (0x8000, "Y"),
    (1 << 16, "LT"),
    (1 << 17, "RT"),
    (1 << 18, "LStickUp"),
    (1 << 19, "LStickDown"),
    (1 << 20, "LStickLeft"),
    (1 << 21, "LStickRight"),
];

macro_rules! keys {
    ($($k:ident),* $(,)?) => {
        /// Keys that can be bound (F1, F11 and Escape are kept for the menu and bookmarks).
        const KEYS: &[(KeyCode, &str)] = &[$((KeyCode::$k, stringify!($k))),*];
    };
}
keys!(
    KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS,
    KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ, Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8,
    Digit9, ArrowUp, ArrowDown, ArrowLeft, ArrowRight, Enter, Space, Backspace, Tab, ShiftLeft, ShiftRight,
    ControlLeft, ControlRight, AltLeft, AltRight, Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6,
    Numpad7, Numpad8, Numpad9, NumpadEnter, NumpadAdd, NumpadSubtract, NumpadMultiply, NumpadDivide, NumpadDecimal,
    Comma, Period, Slash, Semicolon, Quote, BracketLeft, BracketRight, Backslash, Minus, Equal, Backquote, Insert,
    Delete, Home, End, PageUp, PageDown, F2, F3, F4, F5, F6, F7, F8, F9, F10, F12,
);

pub fn key_name(k: KeyCode) -> Option<&'static str> {
    KEYS.iter().find(|(c, _)| *c == k).map(|(_, n)| *n)
}

fn key_from(name: &str) -> Option<KeyCode> {
    KEYS.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(c, _)| *c)
}

/// A key's name as shown in the menu: "KeyX" → "X", "Digit1" → "1".
pub fn key_label(k: Option<KeyCode>) -> String {
    match k.and_then(key_name) {
        Some(n) => match n {
            "ArrowUp" => "↑".into(),
            "ArrowDown" => "↓".into(),
            "ArrowLeft" => "←".into(),
            "ArrowRight" => "→".into(),
            _ => n.strip_prefix("Key").or_else(|| n.strip_prefix("Digit")).unwrap_or(n).to_string(),
        },
        None => "-".into(),
    }
}

pub fn pad_label(mask: u32) -> String {
    // Short forms so a row fits: D↑ = D-pad up, LS↑ = left stick up.
    let short = |n: &str| -> String {
        let arrow = |d: &str| match d {
            "Up" => "↑",
            "Down" => "↓",
            "Left" => "←",
            _ => "→",
        };
        if let Some(d) = n.strip_prefix("DPad") {
            format!("D{}", arrow(d))
        } else if let Some(d) = n.strip_prefix("LStick") {
            format!("LS{}", arrow(d))
        } else {
            // The connected pad's own name for it (Cross, Circle, L1 ... on PlayStation).
            crate::gamepads::label(n).to_string()
        }
    };
    let names: Vec<String> = PAD.iter().filter(|(b, _)| mask & b != 0).map(|(_, n)| short(n)).collect();
    if names.is_empty() { "-".into() } else { names.join(" ") }
}

/// A spot on the touch screen tapped by a key or controller button.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TouchPoint {
    pub x: u8,
    pub y: u8,
    pub key: Option<KeyCode>,
    pub pad: u32,
}

/// The "3×3 grid on the number pad" preset: nine spots (corners, edge middles, centre) on
/// Numpad 1–9, laid out like the number pad (7 top left, 5 centre, 3 bottom right).
pub fn numpad_grid() -> Vec<TouchPoint> {
    use KeyCode::*;
    let rows = [(24u8, [Numpad7, Numpad8, Numpad9]), (96, [Numpad4, Numpad5, Numpad6]), (168, [Numpad1, Numpad2, Numpad3])];
    rows.iter()
        .flat_map(|&(y, keys)| keys.into_iter().zip([32u8, 128, 224]).map(move |(k, x)| TouchPoint { x, y, key: Some(k), pad: 0 }))
        .collect()
}

/// Controller inputs from names separated by commas, slashes or spaces.
fn pad_bits(value: &str) -> u32 {
    value
        .split([',', '/', ' '])
        .filter_map(|v| PAD.iter().find(|(_, n)| n.eq_ignore_ascii_case(v.trim())).map(|(bit, _)| *bit))
        .fold(0, |m, bit| m | bit)
}

fn pad_names(mask: u32, sep: &str) -> String {
    let names: Vec<&str> = PAD.iter().filter(|(b, _)| mask & b != 0).map(|(_, n)| *n).collect();
    if names.is_empty() { "none".into() } else { names.join(sep) }
}

/// One key and a set of controller inputs for each DS button (in `BUTTONS` order), plus touch
/// points and the controller stylus.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Bindings {
    pub key: [Option<KeyCode>; 12],
    pub pad: [u32; 12],
    pub touch: Vec<TouchPoint>,
    /// The right stick moves a stylus pointer over the touch screen.
    pub stylus: bool,
    /// Controller input that taps with the stylus pointer.
    pub stylus_tap: u32,
}

/// The right stick, as `PAD`-style bits are not enough: its position, each axis −1..1.
pub type Stick = (f32, f32);

impl Default for Bindings {
    fn default() -> Bindings {
        use KeyCode::*;
        Bindings {
            key: [
                Some(KeyX),
                Some(KeyZ),
                Some(KeyS),
                Some(KeyA),
                Some(KeyQ),
                Some(KeyW),
                Some(Enter),
                Some(Backspace),
                Some(ArrowUp),
                Some(ArrowDown),
                Some(ArrowLeft),
                Some(ArrowRight),
            ],
            // By position, as on the DS: its A is the right face button (B on an Xbox pad).
            pad: [
                0x2000,
                0x1000,
                0x8000,
                0x4000,
                0x0100 | 1 << 16,
                0x0200 | 1 << 17,
                0x0010,
                0x0020,
                0x0001 | 1 << 18,
                0x0002 | 1 << 19,
                0x0004 | 1 << 20,
                0x0008 | 1 << 21,
            ],
            touch: Vec::new(),
            stylus: true,
            stylus_tap: 0x0080, // right stick click
        }
    }
}

impl Bindings {
    /// The DS key-register value (a 0 bit = pressed) for these held keys and controller inputs.
    pub fn ds_keys(&self, held: &HashSet<KeyCode>, pad: u32) -> u32 {
        let mut word = 0x0FFF;
        for (i, (name, _)) in BUTTONS.iter().enumerate() {
            let pressed = self.key[i].is_some_and(|k| held.contains(&k)) || self.pad[i] & pad != 0;
            if pressed && let Some(bit) = key_bit(name) {
                word &= !u32::from(bit);
            }
        }
        word
    }

    /// The touch-screen spot pressed by a held key or controller input, if any.
    pub fn touch_from(&self, held: &HashSet<KeyCode>, pad: u32) -> Option<(u8, u8)> {
        self.touch.iter().find(|t| t.key.is_some_and(|k| held.contains(&k)) || t.pad & pad != 0).map(|t| (t.x, t.y))
    }

    /// Bind `key` to button `i`; a button that had it before gets button `i`'s old key.
    pub fn set_key(&mut self, i: usize, key: KeyCode) {
        let old = self.key[i];
        for k in &mut self.key {
            if *k == Some(key) {
                *k = old;
            }
        }
        self.key[i] = Some(key);
    }

    pub fn load(path: &Path) -> Bindings {
        let mut b = Bindings::default();
        let Ok(text) = std::fs::read_to_string(path) else { return b };
        let mut section = "";
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                section = match line.to_ascii_lowercase().as_str() {
                    "[keys]" => "keys",
                    "[touch]" => "touch",
                    _ => "controller",
                };
                if section == "touch" {
                    b.touch.clear();
                }
                continue;
            }
            let Some((name, value)) = line.split_once('=') else { continue };
            if section == "touch" {
                let (name, value) = (name.trim(), value.trim());
                match name {
                    "stylus" => b.stylus = !matches!(value.to_ascii_lowercase().as_str(), "off" | "no" | "false" | "0"),
                    "stylus_tap" => b.stylus_tap = pad_bits(value),
                    "point" => {
                        // point = x, y, key, controller inputs (separated by spaces)
                        let parts: Vec<&str> = value.split(',').map(str::trim).collect();
                        if let (Some(Ok(x)), Some(Ok(y))) = (parts.first().map(|v| v.parse::<u8>()), parts.get(1).map(|v| v.parse::<u8>()))
                            && y < 192
                        {
                            let key = parts.get(2).and_then(|k| key_from(k));
                            let pad = parts.get(3).map_or(0, |p| pad_bits(p));
                            b.touch.push(TouchPoint { x, y, key, pad });
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let Some(i) = BUTTONS.iter().position(|(n, _)| n.eq_ignore_ascii_case(name.trim())) else { continue };
            let value = value.trim();
            if section == "keys" {
                b.key[i] = key_from(value);
            } else {
                b.pad[i] = pad_bits(value);
            }
        }
        b
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut s = String::from(
            "; Controls for this game. Change them in the game with F1, or edit here.\n\
             ; Keys use names like KeyX, Digit1, ArrowUp, Enter, Space, ShiftLeft, Numpad0.\n\
             ; Controller: A B X Y LB RB LT RT Start Back LS RS DPadUp/Down/Left/Right,\n\
             ; LStickUp/Down/Left/Right; several separated by commas; none = not bound.\n\n[keys]\n",
        );
        for (i, (name, _)) in BUTTONS.iter().enumerate() {
            s += &format!("{name} = {}\n", self.key[i].and_then(key_name).unwrap_or("none"));
        }
        s += "\n[controller]\n";
        for (i, (name, _)) in BUTTONS.iter().enumerate() {
            s += &format!("{name} = {}\n", pad_names(self.pad[i], ", "));
        }
        s += "\n; Touch screen: point = x (0-255), y (0-191), key, controller inputs (space separated).\n";
        s += "; The right stick moves a stylus pointer (stylus = on/off); stylus_tap taps with it.\n[touch]\n";
        s += &format!("stylus = {}\nstylus_tap = {}\n", if self.stylus { "on" } else { "off" }, pad_names(self.stylus_tap, " "));
        for t in &self.touch {
            s += &format!("point = {}, {}, {}, {}\n", t.x, t.y, t.key.and_then(key_name).unwrap_or("none"), pad_names(t.pad, " "));
        }
        std::fs::write(path, s)
    }
}

/// Reads the first connected controller: an Xbox-style one through XInput, otherwise any other
/// (PlayStation, Switch Pro, ...) through Windows.Gaming.Input and its profile (`gamepads`).
/// Looks for one every 2 s while none is connected (asking about empty slots is slow).
pub struct Pad {
    slot: Option<u32>,
    raw: Option<crate::gamepads::RawPad>,
    next_scan: Instant,
    stick: Stick,
}

impl Default for Pad {
    fn default() -> Pad {
        Pad { slot: None, raw: None, next_scan: Instant::now(), stick: (0.0, 0.0) }
    }
}

impl Pad {
    pub fn connected(&self) -> bool {
        self.slot.is_some() || self.raw.is_some()
    }

    /// The connected non-Xbox controller, if that is what is connected (for teaching it).
    pub fn raw_pad(&mut self) -> Option<&mut crate::gamepads::RawPad> {
        self.raw.as_mut()
    }

    /// What is connected, for the Controls window.
    pub fn describe(&self) -> Option<String> {
        if let Some(s) = self.slot {
            return Some(format!("Xbox-style controller (XInput slot {})", s + 1));
        }
        self.raw.as_ref().map(crate::gamepads::RawPad::describe)
    }

    /// The right stick's position as of the last `poll` (each axis −1..1, up is negative y,
    /// with a dead zone).
    pub fn stick(&self) -> Stick {
        self.stick
    }

    /// The inputs held now, as `PAD` bits (0 without a controller).
    pub fn poll(&mut self) -> u32 {
        self.stick = (0.0, 0.0);
        if let Some(s) = self.slot {
            if let Some((v, st)) = read(s) {
                self.stick = st;
                return v;
            }
            self.slot = None;
            self.next_scan = Instant::now() + Duration::from_secs(2);
            return 0;
        }
        if let Some(raw) = self.raw.as_mut() {
            if let Some(r) = raw.read() {
                let (v, st) = raw.profile.apply(&r);
                self.stick = st;
                return v;
            }
            self.raw = None;
            self.next_scan = Instant::now() + Duration::from_secs(2);
            return 0;
        }
        if Instant::now() >= self.next_scan {
            self.next_scan = Instant::now() + Duration::from_secs(2);
            for s in 0..4 {
                if let Some((v, st)) = read(s) {
                    self.slot = Some(s);
                    crate::gamepads::set_style(crate::gamepads::Style::Xbox);
                    self.stick = st;
                    return v;
                }
            }
            self.raw = crate::gamepads::RawPad::find();
        }
        0
    }
}

/// A stick axis −32768..32767 as −1..1 with a dead zone.
fn axis(v: i16) -> f32 {
    let f = f32::from(v) / 32768.0;
    const DEAD: f32 = 0.24;
    if f.abs() < DEAD { 0.0 } else { (f.abs() - DEAD) / (1.0 - DEAD) * f.signum() }
}

fn read(slot: u32) -> Option<(u32, Stick)> {
    use windows_sys::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState};
    // SAFETY: zero is a valid XINPUT_STATE; XInputGetState fills it for slot 0..=3.
    let mut st: XINPUT_STATE = unsafe { std::mem::zeroed() };
    if unsafe { XInputGetState(slot, &mut st) } != 0 {
        return None;
    }
    let g = st.Gamepad;
    let mut v = u32::from(g.wButtons as u16);
    if g.bLeftTrigger > 40 {
        v |= 1 << 16;
    }
    if g.bRightTrigger > 40 {
        v |= 1 << 17;
    }
    const DEAD: i16 = 12_000;
    if g.sThumbLY > DEAD {
        v |= 1 << 18;
    }
    if g.sThumbLY < -DEAD {
        v |= 1 << 19;
    }
    if g.sThumbLX < -DEAD {
        v |= 1 << 20;
    }
    if g.sThumbLX > DEAD {
        v |= 1 << 21;
    }
    Some((v, (axis(g.sThumbRX), -axis(g.sThumbRY))))
}
