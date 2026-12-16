//! The window's Windows menu bar (Game, View, Sound, Controls, Advanced, Help) and the
//! Controls window, a separate settings window for keys and controller buttons. Both live
//! outside the game picture and run on the window thread; the game runs and draws on its own
//! thread, so opening a menu never stalls it.

#![allow(unsafe_code)]

use crate::controls::{BUTTONS, Bindings, Pad};
use crate::settings::{Layout, Settings};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use winit::event_loop::EventLoopProxy;

/// Menu command numbers.
pub mod id {
    pub const PAUSE: u16 = 100;
    pub const PAUSE_INACTIVE: u16 = 101;
    pub const BACKUP_SAVE: u16 = 102;
    pub const OPEN_SAVES: u16 = 103;
    pub const EXIT: u16 = 104;
    pub const SIZE1: u16 = 110; // 110..=113: 1x..4x
    /// Bigger windows for large and 4K screens (capped to the screen), and "largest that fits".
    pub const SIZE5: u16 = 116 + 1000;
    pub const SIZE6: u16 = 117 + 1000;
    pub const SIZE8: u16 = 118 + 1000;
    pub const SIZE_FIT: u16 = 119 + 1000;
    pub const RENDER_STANDARD: u16 = 1120;
    pub const RENDER_D3D: u16 = 1121;
    pub const FULLSCREEN: u16 = 114;
    pub const INTEGER: u16 = 115;
    pub const SMOOTH: u16 = 116;
    pub const PERF: u16 = 119;
    pub const VOL100: u16 = 120; // 120..=123: 100, 75, 50, 25 %
    pub const MUTE: u16 = 124;
    pub const BUF_LOW: u16 = 125;
    pub const BUF_NORMAL: u16 = 126;
    pub const BUF_SAFE: u16 = 127;
    pub const CONTROLS: u16 = 130;
    pub const PRIORITY: u16 = 140;
    pub const SESSION_REPORTS: u16 = 141;
    pub const OPEN_REPORTS: u16 = 142;
    pub const SAVE_BACKUPS: u16 = 143;
    pub const CRASH: u16 = 150;
    pub const REPLAY_LOG: u16 = 151;
    pub const HIST_1K: u16 = 152;
    pub const HIST_4K: u16 = 153;
    pub const HIST_16K: u16 = 154;
    pub const WATCHDOG: u16 = 155;
    pub const EVENT_LOG: u16 = 156;
    pub const DUMP_NOW: u16 = 157;
    pub const OPEN_CRASHES: u16 = 158;
    pub const KEEP_10: u16 = 159;
    pub const KEEP_30: u16 = 160;
    pub const KEEP_100: u16 = 161;
    // Tweaks > Screens
    pub const L_STACKED: u16 = 200; // 200..=203: stacked, side by side, single + PiP, detached
    pub const L_DETACHED: u16 = 203;
    pub const SWAP: u16 = 204;
    pub const SIZES: u16 = 205; // 205..=209: settings::Sizes::ALL
    pub const PIP_CORNER: u16 = 210; // 210..=213: settings::Corner::ALL
    pub const PIP_SIZE: u16 = 214; // 214..=216: 25, 33, 50 %
    pub const PIP_OPACITY: u16 = 217; // 217..=220: 25, 50, 75, 100 %
    pub const SECOND_SIZE: u16 = 221; // 221..=224: 1x..4x
    pub const RESET_SCREENS: u16 = 225;
    pub const COLORS: u16 = 230; // 230..=234: colors::ColorMode::ALL
    pub const SOUND_INTERP: u16 = 144;
    pub const SOUND_NATIVE: u16 = 145;
    pub const SLIDERS: u16 = 240;
    /// From the Sliders window: a slider moved (see `slider_values`), or Reset.
    pub const SLIDERS_CHANGED: u16 = 241;
    pub const SLIDERS_RESET: u16 = 242;
    /// Sliders on/off overall (Advanced menu and the Sliders window).
    pub const SLIDERS_ALLOW: u16 = 243;
    /// 250..=254: switch one analog setting (`settings::SLIDER_*`) between custom and presets.
    pub const SLIDER_CUSTOM: u16 = 250;
    pub const HELP_KEYS: u16 = 170;
    pub const ABOUT: u16 = 171;
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn item(menu: HMENU, cmd: u16, text: &str) {
    let t = wide(text);
    // SAFETY: `menu` is a live menu handle; `t` is NUL-terminated.
    unsafe { AppendMenuW(menu, MF_STRING, cmd as usize, t.as_ptr()) };
}

fn sep(menu: HMENU) {
    // SAFETY: `menu` is a live menu handle.
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null()) };
}

fn sub(parent: HMENU, text: &str) -> HMENU {
    // SAFETY: creating a popup menu and attaching it to a live parent menu.
    unsafe {
        let m = CreatePopupMenu();
        let t = wide(text);
        AppendMenuW(parent, MF_POPUP, m as usize, t.as_ptr());
        m
    }
}

/// Build the menu bar (not yet attached to a window).
pub fn build() -> HMENU {
    // SAFETY: plain menu creation.
    let bar = unsafe { CreateMenu() };
    let game = sub(bar, "&Game");
    item(game, id::PAUSE, "&Pause\tCtrl+P");
    item(game, id::PAUSE_INACTIVE, "Pause when &inactive");
    sep(game);
    item(game, id::BACKUP_SAVE, "&Back up save now");
    item(game, id::OPEN_SAVES, "Open &saves folder");
    sep(game);
    item(game, id::EXIT, "E&xit");

    let view = sub(bar, "&View");
    let size = sub(view, "Window &size");
    for n in 0..4u16 {
        item(size, id::SIZE1 + n, &format!("&{}x", n + 1));
    }
    sep(size);
    item(size, id::SIZE5, "&5x (large screens)");
    item(size, id::SIZE6, "&6x (large screens)");
    item(size, id::SIZE8, "&8x (4K screens)");
    item(size, id::SIZE_FIT, "&Largest that fits the screen");
    item(view, id::FULLSCREEN, "&Fullscreen\tAlt+Enter");
    sep(view);
    item(view, id::INTEGER, "Sharp &whole-number scaling");
    item(view, id::SMOOTH, "S&mooth scaling (softer pixels)");
    sep(view);
    item(view, id::PERF, "&Performance overlay");

    let sound = sub(bar, "&Sound");
    let vol = sub(sound, "&Volume");
    for (i, v) in [100, 75, 50, 25].iter().enumerate() {
        item(vol, id::VOL100 + i as u16, &format!("{v}%"));
    }
    item(sound, id::MUTE, "&Mute\tCtrl+M");
    sep(sound);
    item(sound, id::BUF_LOW, "Sound buffer: &Low delay");
    item(sound, id::BUF_NORMAL, "Sound buffer: &Normal");
    item(sound, id::BUF_SAFE, "Sound buffer: &Safe (slower PCs)");
    sep(sound);
    item(sound, id::SLIDERS, "Fine-tune with s&liders...");

    let controls = sub(bar, "&Controls");
    item(controls, id::CONTROLS, "&Configure keys and controller...\tF1");

    // Tweaks: presentation only (Preserved edition: the game's own pixels, never redrawn).
    let tweaks = sub(bar, "&Tweaks");
    let screens = sub(tweaks, "&Screens");
    for (i, name) in ["&Stacked (original)", "Side by &side", "Single screen + &picture-in-picture", "&Detached (each screen in its own window)"].iter().enumerate() {
        item(screens, id::L_STACKED + i as u16, name);
    }
    sep(screens);
    item(screens, id::SWAP, "S&wap screens");
    let sizes = sub(screens, "Screen si&zes");
    for (i, name) in ["Equal (original)", "Top larger", "Top much larger", "Touch screen larger", "Touch screen much larger"].iter().enumerate() {
        item(sizes, id::SIZES + i as u16, name);
    }
    let pip = sub(screens, "&Picture-in-picture");
    for (i, name) in ["Top left", "Top right", "Bottom left", "Bottom right"].iter().enumerate() {
        item(pip, id::PIP_CORNER + i as u16, name);
    }
    sep(pip);
    for (i, v) in [25, 33, 50].iter().enumerate() {
        item(pip, id::PIP_SIZE + i as u16, &format!("Size {v}%"));
    }
    sep(pip);
    for (i, v) in [25, 50, 75, 100].iter().enumerate() {
        item(pip, id::PIP_OPACITY + i as u16, &format!("Opacity {v}%"));
    }
    let second = sub(screens, "&Touch-screen window size");
    for n in 0..4u16 {
        item(second, id::SECOND_SIZE + n, &format!("&{}x", n + 1));
    }
    sep(screens);
    item(screens, id::SLIDERS, "Fine-tune with s&liders...");
    item(screens, id::RESET_SCREENS, "&Reset screens to original");
    let render = sub(tweaks, "&Renderer (from next start)");
    item(render, id::RENDER_STANDARD, "&Standard (default)");
    item(render, id::RENDER_D3D, "&Direct3D 11 (for 4K and large screens)");
    let colors = sub(tweaks, "&Colours");
    for (i, m) in crate::colors::ColorMode::ALL.iter().enumerate() {
        item(colors, id::COLORS + i as u16, m.label());
    }

    let adv = sub(bar, "&Advanced");
    item(adv, id::PRIORITY, "&Game priority (smoother when the PC is busy)");
    let snd = sub(adv, "S&ound processor");
    item(snd, id::SOUND_INTERP, "&Interpreted (default)");
    item(snd, id::SOUND_NATIVE, "&Recompiled (lighter on the CPU, same sound)");
    item(adv, id::SLIDERS_ALLOW, "Allow s&liders (custom values beside the presets)");
    item(adv, id::SAVE_BACKUPS, "Automatic save &backups");
    item(adv, id::SESSION_REPORTS, "&Session reports");
    item(adv, id::OPEN_REPORTS, "Open &reports folder");
    let diag = sub(adv, "&Diagnostics");
    item(diag, id::CRASH, "&Crash reports: save one when something goes wrong");
    item(diag, id::REPLAY_LOG, "Record inputs for exact &replay (from next start)");
    let hist = sub(diag, "Recent-code &history (from next start)");
    item(hist, id::HIST_1K, "1,024 places");
    item(hist, id::HIST_4K, "4,096 places");
    item(hist, id::HIST_16K, "16,384 places");
    item(diag, id::WATCHDOG, "&Hang watchdog: report if the game freezes for 5 s");
    item(diag, id::EVENT_LOG, "&Event log in reports");
    sep(diag);
    item(diag, id::DUMP_NOW, "&Save a diagnostic report now\tCtrl+F11");
    item(diag, id::OPEN_CRASHES, "&Open the crashes folder");
    let keep = sub(diag, "&Keep the newest reports and backups");
    item(keep, id::KEEP_10, "10");
    item(keep, id::KEEP_30, "30");
    item(keep, id::KEEP_100, "100");

    let help = sub(bar, "&Help");
    item(help, id::HELP_KEYS, "&Keys and shortcuts");
    item(help, id::ABOUT, "&About");
    bar
}

fn check(menu: HMENU, cmd: u16, on: bool) {
    // SAFETY: `menu` is a live menu; items are found by command anywhere in its submenus.
    unsafe { CheckMenuItem(menu, u32::from(cmd), MF_BYCOMMAND | if on { MF_CHECKED } else { MF_UNCHECKED }) };
}

/// Show the settings as check marks.
pub fn sync(menu: HMENU, s: &Settings, paused: bool) {
    check(menu, id::PAUSE, paused);
    check(menu, id::PAUSE_INACTIVE, s.pause_unfocused);
    for n in 0..4 {
        check(menu, id::SIZE1 + n as u16, s.window_scale == n + 1);
    }
    check(menu, id::SIZE5, s.window_scale == 5);
    check(menu, id::SIZE6, s.window_scale == 6);
    check(menu, id::SIZE8, s.window_scale == 8);
    check(menu, id::SIZE_FIT, s.window_scale == 0);
    check(menu, id::RENDER_STANDARD, !s.renderer_d3d);
    check(menu, id::RENDER_D3D, s.renderer_d3d);
    check(menu, id::FULLSCREEN, s.fullscreen);
    check(menu, id::INTEGER, s.integer_scaling);
    check(menu, id::SMOOTH, s.smooth);
    for (i, l) in [Layout::Stacked, Layout::SideBySide, Layout::Single, Layout::Detached].iter().enumerate() {
        check(menu, id::L_STACKED + i as u16, s.layout == *l);
    }
    check(menu, id::SWAP, s.swap_screens);
    for (i, m) in crate::colors::ColorMode::ALL.iter().enumerate() {
        check(menu, id::COLORS + i as u16, s.colors == *m);
    }
    for (i, (z, _)) in crate::settings::SIZE_PRESETS.iter().enumerate() {
        check(menu, id::SIZES + i as u16, crate::settings::same_sizes(s.sizes, *z));
    }
    for (i, c) in crate::settings::Corner::ALL.iter().enumerate() {
        check(menu, id::PIP_CORNER + i as u16, s.pip_corner == *c);
    }
    for (i, v) in [25, 33, 50].iter().enumerate() {
        check(menu, id::PIP_SIZE + i as u16, s.pip_size == *v);
    }
    for (i, v) in [25, 50, 75, 100].iter().enumerate() {
        check(menu, id::PIP_OPACITY + i as u16, s.pip_opacity == *v);
    }
    for n in 0..4 {
        check(menu, id::SECOND_SIZE + n as u16, s.second_scale == n + 1);
    }
    check(menu, id::PERF, s.perf_overlay);
    for (i, v) in [100, 75, 50, 25].iter().enumerate() {
        check(menu, id::VOL100 + i as u16, s.volume == *v);
    }
    check(menu, id::MUTE, s.mute);
    check(menu, id::BUF_LOW, s.buffer == crate::settings::BUFFER_LOW);
    check(menu, id::BUF_NORMAL, s.buffer == crate::settings::BUFFER_NORMAL);
    check(menu, id::BUF_SAFE, s.buffer == crate::settings::BUFFER_SAFE);
    check(menu, id::PRIORITY, s.game_priority);
    check(menu, id::SOUND_INTERP, !s.sound_recompiled);
    check(menu, id::SOUND_NATIVE, s.sound_recompiled);
    check(menu, id::SLIDERS_ALLOW, s.sliders);
    check(menu, id::SAVE_BACKUPS, s.save_backups);
    check(menu, id::SESSION_REPORTS, s.session_reports);
    check(menu, id::CRASH, s.crash_reports);
    check(menu, id::REPLAY_LOG, s.replay_log);
    check(menu, id::HIST_1K, s.history == 1024);
    check(menu, id::HIST_4K, s.history == 4096);
    check(menu, id::HIST_16K, s.history == 16_384);
    check(menu, id::WATCHDOG, s.watchdog);
    check(menu, id::EVENT_LOG, s.event_log);
    check(menu, id::KEEP_10, s.keep == 10);
    check(menu, id::KEEP_30, s.keep == 30);
    check(menu, id::KEEP_100, s.keep == 100);
}

// ---- Receiving menu commands from winit's window ------------------------------------------

static OLD_PROC: AtomicIsize = AtomicIsize::new(0);
static COMMANDS: Mutex<Vec<u16>> = Mutex::new(Vec::new());
static WAKE: Mutex<Option<EventLoopProxy<()>>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Queue a command as if it were chosen from the menu (also used for keyboard shortcuts and
/// by the test aid), and wake the window thread to carry it out.
pub fn post(cmd: u16) {
    lock(&COMMANDS).push(cmd);
    if let Some(w) = lock(&WAKE).as_ref() {
        let _ = w.send_event(());
    }
}

/// Commands chosen since the last call.
pub fn take() -> Vec<u16> {
    std::mem::take(&mut *lock(&COMMANDS))
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_COMMAND && (wp >> 16) & 0xFFFF == 0 {
        post((wp & 0xFFFF) as u16);
        return 0;
    }
    let old = OLD_PROC.load(Ordering::Acquire);
    // SAFETY: `old` is winit's window procedure, saved by `attach` before ours replaced it.
    unsafe {
        let f: WNDPROC = std::mem::transmute::<isize, WNDPROC>(old);
        CallWindowProcW(f, hwnd, msg, wp, lp)
    }
}

/// Put the menu bar on the window and start receiving its commands.
pub fn attach(hwnd: HWND, menu: HMENU, wake: EventLoopProxy<()>) {
    *lock(&WAKE) = Some(wake);
    // SAFETY: `hwnd` is winit's live window on this thread; our procedure forwards everything
    // it doesn't handle to winit's, saved first.
    unsafe {
        SetMenu(hwnd, menu);
        let old = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, main_proc as *const () as usize as isize);
        OLD_PROC.store(old, Ordering::Release);
    }
}

pub fn message(hwnd: HWND, title: &str, text: &str) {
    let (t, c) = (wide(text), wide(title));
    // SAFETY: NUL-terminated strings; `hwnd` is the owner window (or 0).
    unsafe { MessageBoxW(hwnd, t.as_ptr(), c.as_ptr(), MB_OK | MB_ICONINFORMATION) };
}

/// Open one of our folders in File Explorer. Only ever a folder: if something else has that
/// name, nothing is opened.
pub fn open_folder(path: &std::path::Path) {
    let _ = std::fs::create_dir_all(path);
    if !path.is_dir() {
        return;
    }
    let (op, p) = (wide("open"), wide(&path.display().to_string()));
    // SAFETY: NUL-terminated strings; opens the folder in File Explorer.
    unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(0, op.as_ptr(), p.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL)
    };
}

// ---- The Controls window -------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Capture {
    Key,
    Pad,
    TouchKey,
    TouchPad,
    StylusTap,
}

/// What the Controls window works on, shared with the game window.
#[derive(Clone)]
pub struct ControlsLink {
    pub binds: Arc<Mutex<Bindings>>,
    /// Set while the Controls window is open (the game waits).
    pub open: Arc<AtomicBool>,
    pub ini: Option<std::path::PathBuf>,
    /// The game's latest frame (top screen, then touch screen), for the touch-screen picture.
    pub frame: Arc<Mutex<Vec<u32>>>,
}

struct Ctl {
    hwnd: HWND,
    list: HWND,
    tlist: HWND,
    status: HWND,
    pad_label: HWND,
    stylus_check: HWND,
    stylus_label: HWND,
    /// The touch-screen picture with the touch points on it.
    preview: HWND,
    /// The touch point being dragged in the picture.
    drag: Option<usize>,
    capture: Option<Capture>,
    pad: Pad,
    pad_prev: u32,
    pad_seen: Option<bool>,
    /// Teaching a controller its buttons, step by step (see `gamepads::TEACH`).
    teach: Option<Teach>,
    link: ControlsLink,
    font: isize,
}

struct Teach {
    step: usize,
    /// The controller's reading at rest (nothing pressed).
    rest: crate::gamepads::Raw,
    learned: Vec<Option<crate::gamepads::Source>>,
    /// Waiting for the last input to be let go before asking for the next.
    waiting_release: bool,
}

fn teach_prompt(step: usize) -> String {
    format!(
        "Setting up this controller ({} of {}): press {}.  (Esc skips this one)",
        step + 1,
        crate::gamepads::TEACH.len(),
        crate::gamepads::TEACH[step].1
    )
}

static CTL: Mutex<Option<Ctl>> = Mutex::new(None);

const B_KEY: usize = 1;
const B_PAD: usize = 2;
const B_CLEAR: usize = 3;
const B_RESET: usize = 4;
const B_CLOSE: usize = 5;
const B_T_ADD: usize = 6;
const B_T_KEY: usize = 7;
const B_T_PAD: usize = 8;
const B_T_REMOVE: usize = 9;
const LIST_ID: usize = 10;
const B_STYLUS: usize = 11;
const B_STYLUS_TAP: usize = 12;
const TLIST_ID: usize = 13;
const B_PRESETS: usize = 14;
const B_TEACH: usize = 15;
/// Touch points allowed.
const MAX_POINTS: usize = 32;

const LVM_DELETEALLITEMS: u32 = 0x1009;
const LVM_GETNEXTITEM: u32 = 0x100C;
const LVM_INSERTCOLUMNW: u32 = 0x1061;
const LVM_INSERTITEMW: u32 = 0x104D;
const LVM_SETITEMTEXTW: u32 = 0x1074;
const LVM_SETITEMSTATE: u32 = 0x102B;
const LVM_SETEXTENDEDLISTVIEWSTYLE: u32 = 0x1036;
const LVM_ENSUREVISIBLE: u32 = 0x1013;
const NM_DBLCLK: u32 = 0xFFFF_FFFD;
const LVN_ITEMCHANGED: u32 = 0xFFFF_FF9B;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;

/// The Controls window, if open.
pub fn controls_hwnd() -> HWND {
    lock(&CTL).as_ref().map_or(0, |c| c.hwnd)
}

fn send(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    // SAFETY: plain message to a live child window.
    unsafe { SendMessageW(h, msg, wp, lp) }
}

fn set_text(h: HWND, s: &str) {
    let t = wide(s);
    // SAFETY: NUL-terminated string to a live window.
    unsafe { SetWindowTextW(h, t.as_ptr()) };
}

/// The selected row, if any.
fn selected(list: HWND) -> Option<usize> {
    let i = send(list, LVM_GETNEXTITEM, usize::MAX, 2 /* LVNI_SELECTED */);
    (i >= 0).then_some(i as usize)
}

fn select(list: HWND, i: usize) {
    use windows_sys::Win32::UI::Controls::LVITEMW;
    // SAFETY: zero is a valid LVITEMW; only state fields are used.
    let mut it: LVITEMW = unsafe { std::mem::zeroed() };
    it.stateMask = 3; // LVIS_SELECTED | LVIS_FOCUSED
    it.state = 3;
    send(list, LVM_SETITEMSTATE, i, &mut it as *mut _ as isize);
    send(list, LVM_ENSUREVISIBLE, i, 0);
}

/// Replace a list's rows (each a set of cells) and select row `keep` if it exists.
fn set_rows(list: HWND, rows: &[[String; 3]], keep: Option<usize>) {
    use windows_sys::Win32::UI::Controls::LVITEMW;
    send(list, LVM_DELETEALLITEMS, 0, 0);
    for (i, cells) in rows.iter().enumerate() {
        for (col, text) in cells.iter().enumerate() {
            let mut t = wide(text);
            // SAFETY: zero is a valid LVITEMW; `t` outlives the call.
            let mut it: LVITEMW = unsafe { std::mem::zeroed() };
            it.mask = 1; // LVIF_TEXT
            it.iItem = i as i32;
            it.iSubItem = col as i32;
            it.pszText = t.as_mut_ptr();
            let msg = if col == 0 { LVM_INSERTITEMW } else { LVM_SETITEMTEXTW };
            send(list, msg, i, &mut it as *mut _ as isize);
        }
    }
    if let Some(k) = keep.filter(|&k| k < rows.len()) {
        select(list, k);
    }
}

fn button_rows(b: &Bindings) -> Vec<[String; 3]> {
    BUTTONS
        .iter()
        .enumerate()
        .map(|(i, (_, label))| [label.to_string(), crate::controls::key_label(b.key[i]), crate::controls::pad_label(b.pad[i])])
        .collect()
}

fn touch_rows(b: &Bindings) -> Vec<[String; 3]> {
    b.touch.iter().map(|t| [format!("{}, {}", t.x, t.y), crate::controls::key_label(t.key), crate::controls::pad_label(t.pad)]).collect()
}

fn status(text: &str) {
    let h = lock(&CTL).as_ref().map(|c| c.status);
    if let Some(h) = h {
        set_text(h, text);
    }
}

/// Redraw both lists and the stylus line from the bindings, keeping the selections.
fn refresh(keep: Option<usize>, tkeep: Option<usize>, note: &str) {
    let got = lock(&CTL).as_ref().map(|c| (c.list, c.tlist, c.stylus_check, c.stylus_label, c.link.binds.clone()));
    if let Some((list, tlist, check, label, binds)) = got {
        let b = lock(&binds).clone();
        set_rows(list, &button_rows(&b), keep);
        set_rows(tlist, &touch_rows(&b), tkeep);
        send(check, BM_SETCHECK, usize::from(b.stylus), 0);
        set_text(label, &format!("Stylus tap button: {}", crate::controls::pad_label(b.stylus_tap)));
    }
    redraw_preview();
    status(note);
}

fn redraw_preview() {
    let h = lock(&CTL).as_ref().map_or(0, |c| c.preview);
    if h != 0 {
        // SAFETY: a live child window of ours; it repaints itself.
        unsafe { windows_sys::Win32::Graphics::Gdi::InvalidateRect(h, std::ptr::null(), 0) };
    }
}

/// Add a touch point at (x, y), select it, and say so.
fn add_point(x: u8, y: u8, note: &str) {
    let got = lock(&CTL).as_ref().map(|c| (c.list, c.link.binds.clone()));
    let Some((list, binds)) = got else { return };
    let n = {
        let mut b = lock(&binds);
        if b.touch.len() >= MAX_POINTS {
            None
        } else {
            b.touch.push(crate::controls::TouchPoint { x, y, key: None, pad: 0 });
            Some(b.touch.len() - 1)
        }
    };
    match n {
        Some(n) => refresh(selected(list), Some(n), note),
        None => status(&format!("That's the most touch points ({MAX_POINTS}). Remove one first.")),
    }
}

/// The Presets menu under its button: the number-pad grid, or clearing every touch point.
fn presets(hwnd: HWND) {
    let got = lock(&CTL).as_ref().map(|c| (c.list, c.link.binds.clone()));
    let Some((list, binds)) = got else { return };
    // SAFETY: a popup menu shown and destroyed here, on our own window's thread.
    let choice = unsafe {
        let m = CreatePopupMenu();
        let (a, b) = (wide("3x3 grid on the number pad (Numpad 1-9)"), wide("Clear all touch points..."));
        AppendMenuW(m, MF_STRING, 1, a.as_ptr());
        AppendMenuW(m, MF_STRING, 2, b.as_ptr());
        let mut pt = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let c = TrackPopupMenu(m, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null());
        DestroyMenu(m);
        c
    };
    match choice {
        1 => {
            let grid = crate::controls::numpad_grid();
            let mut b = lock(&binds);
            // Replace earlier grid points (same keys), keep the player's own points.
            b.touch.retain(|t| !grid.iter().any(|g| g.key == t.key));
            let room = MAX_POINTS.saturating_sub(b.touch.len());
            let added = grid.len().min(room);
            b.touch.extend(grid.into_iter().take(room));
            let n = b.touch.len();
            drop(b);
            refresh(selected(list), n.checked_sub(1), &format!("Added {added} touch points on Numpad 1-9, laid out like the number pad."));
        }
        2 => {
            let (t, c) = (wide("Remove every touch point?"), wide("Touch points"));
            // SAFETY: a modal question box owned by our window.
            let yes = unsafe { MessageBoxW(hwnd, t.as_ptr(), c.as_ptr(), MB_YESNO | MB_ICONQUESTION) } == IDYES;
            if yes {
                lock(&binds).touch.clear();
                refresh(selected(list), None, "All touch points removed.");
            }
        }
        _ => {}
    }
}

/// The preview's size in pixels.
fn client(h: HWND) -> (i32, i32) {
    let mut r = windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: `r` is a valid RECT; `h` is a live window.
    unsafe { GetClientRect(h, &mut r) };
    (r.right - r.left, r.bottom - r.top)
}

/// The touch point under preview pixel (px, py), if any (the nearest within reach).
fn point_at(b: &Bindings, size: (i32, i32), px: i32, py: i32) -> Option<usize> {
    let reach = (size.0 / 24).max(8);
    b.touch
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let (x, y) = (i32::from(t.x) * size.0 / 256, i32::from(t.y) * size.1 / 192);
            (i, (x - px).pow(2) + (y - py).pow(2))
        })
        .filter(|&(_, d)| d <= reach * reach)
        .min_by_key(|&(_, d)| d)
        .map(|(i, _)| i)
}

/// The touch-screen spot under preview pixel (px, py).
fn spot(size: (i32, i32), px: i32, py: i32) -> (u8, u8) {
    let x = (px * 256 / size.0.max(1)).clamp(0, 255);
    let y = (py * 192 / size.1.max(1)).clamp(0, 191);
    (x as u8, y as u8)
}

/// The touch-screen picture: the game's touch screen with the touch points on it (the
/// selected one large and yellow). Click an empty spot to add a point, click a point to select
/// it, drag a point to move it.
unsafe extern "system" fn preview_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    let mouse = |lp: LPARAM| (i32::from((lp & 0xFFFF) as u16 as i16), i32::from(((lp >> 16) & 0xFFFF) as u16 as i16));
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let got = lock(&CTL).as_ref().map(|c| (c.tlist, c.link.binds.clone(), c.link.frame.clone()));
            let Some((tlist, binds, frame)) = got else { return 0 };
            let points = lock(&binds).touch.clone();
            let px: Vec<u32> = {
                let f = lock(&frame);
                f.get(256 * 192..256 * 192 * 2).map(<[u32]>::to_vec).unwrap_or_else(|| vec![0; 256 * 192])
            };
            let sel = selected(tlist);
            let size = client(hwnd);
            // SAFETY: standard paint cycle on our own window; every GDI object made here is
            // deleted before returning; `px` holds 256x192 32-bit pixels matching `info`.
            unsafe {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                let mem = CreateCompatibleDC(dc);
                let bmp = CreateCompatibleBitmap(dc, size.0, size.1);
                let old = SelectObject(mem, bmp);
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = 256;
                info.bmiHeader.biHeight = -192;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                info.bmiHeader.biCompression = BI_RGB;
                SetStretchBltMode(mem, COLORONCOLOR);
                StretchDIBits(mem, 0, 0, size.0, size.1, 0, 0, 256, 192, px.as_ptr().cast(), &info, DIB_RGB_COLORS, SRCCOPY);
                let r = (size.0 / 40).max(5);
                let black = GetStockObject(BLACK_PEN);
                SetBkMode(mem, TRANSPARENT as _);
                for (i, t) in points.iter().enumerate() {
                    let (x, y) = (i32::from(t.x) * size.0 / 256, i32::from(t.y) * size.1 / 192);
                    let chosen = sel == Some(i);
                    let rr = if chosen { r + r / 2 } else { r };
                    let brush = CreateSolidBrush(if chosen { 0x0000_E0FF } else { 0x00FF_FFFF });
                    let ob = SelectObject(mem, brush);
                    let op = SelectObject(mem, black);
                    Ellipse(mem, x - rr, y - rr, x + rr + 1, y + rr + 1);
                    SelectObject(mem, op);
                    SelectObject(mem, ob);
                    DeleteObject(brush);
                    let label: Vec<u16> = (i + 1).to_string().encode_utf16().collect();
                    SetTextColor(mem, 0);
                    TextOutW(mem, x + rr + 2, y - rr - 2, label.as_ptr(), label.len() as i32);
                    SetTextColor(mem, 0x00FF_FFFF);
                    TextOutW(mem, x + rr + 1, y - rr - 3, label.as_ptr(), label.len() as i32);
                }
                BitBlt(dc, 0, 0, size.0, size.1, mem, 0, 0, SRCCOPY);
                SelectObject(mem, old);
                DeleteObject(bmp);
                DeleteDC(mem);
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let (mx, my) = mouse(lp);
            let size = client(hwnd);
            let got = lock(&CTL).as_ref().map(|c| (c.list, c.tlist, c.link.binds.clone()));
            let Some((list, tlist, binds)) = got else { return 0 };
            let hit = point_at(&lock(&binds), size, mx, my);
            match hit {
                Some(i) => {
                    select(tlist, i);
                    if let Some(c) = lock(&CTL).as_mut() {
                        c.drag = Some(i);
                    }
                    // SAFETY: follow the mouse while dragging, on our own window.
                    unsafe { SetCapture(hwnd) };
                    redraw_preview();
                    status(&format!("Touch point {} selected: set its key or controller button, or drag it.", i + 1));
                }
                None => {
                    let (x, y) = spot(size, mx, my);
                    add_point(x, y, &format!("Touch point added at {x}, {y}. Now set a key or controller button for it."));
                    let _ = list;
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            let drag = lock(&CTL).as_ref().and_then(|c| c.drag.map(|d| (d, c.link.binds.clone())));
            if let Some((i, binds)) = drag
                && wp & 1 != 0
            {
                let (mx, my) = mouse(lp);
                let (x, y) = spot(client(hwnd), mx, my);
                if let Some(t) = lock(&binds).touch.get_mut(i) {
                    t.x = x;
                    t.y = y;
                }
                redraw_preview();
            }
            0
        }
        WM_LBUTTONUP => {
            let drag = lock(&CTL).as_mut().and_then(|c| c.drag.take().map(|d| (d, c.list, c.link.binds.clone())));
            // SAFETY: end the mouse capture started on button down.
            unsafe { ReleaseCapture() };
            if let Some((i, list, binds)) = drag {
                let at = lock(&binds).touch.get(i).map(|t| (t.x, t.y));
                if let Some((x, y)) = at {
                    refresh(selected(list), Some(i), &format!("Touch point {} is at {x}, {y}.", i + 1));
                }
            }
            0
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// After a teaching step: ask for the next input, or save the profile when all are done.
fn teach_advance() {
    let done = lock(&CTL).as_mut().and_then(|c| {
        let t = c.teach.as_ref()?;
        if t.step < crate::gamepads::TEACH.len() {
            return Some(Err(t.step));
        }
        let t = c.teach.take()?;
        let raw = c.pad.raw_pad()?;
        let p = crate::gamepads::taught_profile(&raw.profile, &t.learned);
        Some(Ok((raw.vid, raw.pid, p)))
    });
    match done {
        Some(Err(step)) => status(&teach_prompt(step)),
        Some(Ok((vid, pid, p))) => {
            let note = match crate::gamepads::save_taught(vid, pid, &p) {
                Ok(()) => format!("Done: this controller ({vid:04X}:{pid:04X}) is set up and remembered in controllers.ini. Its buttons now work by position, like an Xbox pad's."),
                Err(e) => format!("Couldn't save the controller set-up: {e}"),
            };
            if let Some(c) = lock(&CTL).as_mut() {
                c.pad_seen = None; // show the new profile in the label
            }
            status(&note);
        }
        None => status("The controller was disconnected; set-up stopped."),
    }
}

fn close_controls() {
    let got = lock(&CTL).as_ref().map(|c| (c.hwnd, c.link.clone()));
    let Some((hwnd, link)) = got else { return };
    if let Some(p) = &link.ini
        && let Err(e) = lock(&link.binds).save(p)
    {
        message(hwnd, "Controls", &format!("Couldn't save the controls: {e}"));
    }
    // SAFETY: destroying our own window on its thread.
    unsafe { DestroyWindow(hwnd) };
}

/// Wait for a key or controller button, giving our window the keyboard.
fn start_capture(hwnd: HWND, what: Capture, prompt: &str) {
    if let Some(c) = lock(&CTL).as_mut() {
        c.capture = Some(what);
        c.pad_prev = u32::MAX; // ignore controller buttons already held
    }
    status(prompt);
    // SAFETY: give our window the keyboard so the next key press comes here.
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd) };
}

unsafe extern "system" fn ctl_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let got = lock(&CTL).as_ref().map(|c| (c.list, c.tlist, c.stylus_check, c.link.clone()));
            let Some((list, tlist, check, link)) = got else { return 0 };
            let i = selected(list);
            let ti = selected(tlist);
            match wp & 0xFFFF {
                B_KEY | B_PAD | B_CLEAR if i.is_none() => status("Choose a DS button in the list first."),
                B_KEY => start_capture(hwnd, Capture::Key, &format!("Press the key for {}...  (Esc cancels)", BUTTONS[i.unwrap_or(0)].1)),
                B_PAD => start_capture(hwnd, Capture::Pad, &format!("Press a controller button for {}...  (Esc cancels)", BUTTONS[i.unwrap_or(0)].1)),
                B_CLEAR => {
                    let i = i.unwrap_or(0);
                    lock(&link.binds).pad[i] = 0;
                    refresh(Some(i), ti, &format!("Controller button cleared for {}.", BUTTONS[i].1));
                }
                B_RESET => {
                    *lock(&link.binds) = Bindings::default();
                    refresh(i, None, "All keys, controller buttons and touch settings are back to the defaults.");
                }
                B_CLOSE => close_controls(),
                B_T_ADD => add_point(128, 96, "Touch point added in the middle: drag it in the picture to the right spot, then set its key or controller button."),
                B_T_KEY | B_T_PAD | B_T_REMOVE if ti.is_none() => status("Choose a touch point in the list first (or add one)."),
                B_T_KEY => start_capture(hwnd, Capture::TouchKey, "Press the key for this touch point...  (Esc cancels)"),
                B_T_PAD => start_capture(hwnd, Capture::TouchPad, "Press a controller button for this touch point...  (Esc cancels)"),
                B_T_REMOVE => {
                    let ti = ti.unwrap_or(0);
                    let mut b = lock(&link.binds);
                    if ti < b.touch.len() {
                        b.touch.remove(ti);
                    }
                    drop(b);
                    refresh(i, ti.checked_sub(1), "Touch point removed.");
                }
                B_STYLUS => {
                    let on = send(check, BM_GETCHECK, 0, 0) != 1;
                    lock(&link.binds).stylus = on;
                    refresh(i, ti, if on { "The right stick now moves a stylus pointer." } else { "Controller stylus off." });
                }
                B_PRESETS => presets(hwnd),
                B_TEACH => {
                    let start = lock(&CTL).as_mut().and_then(|c| {
                        let rest = c.pad.raw_pad()?.read()?;
                        c.capture = None;
                        c.teach = Some(Teach { step: 0, rest, learned: Vec::new(), waiting_release: false });
                        Some(())
                    });
                    match start {
                        Some(()) => {
                            status(&teach_prompt(0));
                            // SAFETY: our window takes the keyboard, so Esc comes here.
                            unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd) };
                        }
                        None => status("Set-up is for PlayStation, Switch and other controllers. Xbox-style controllers are already known; if one is connected, it works as it is. (None of the others is connected now.)"),
                    }
                }
                B_STYLUS_TAP => start_capture(hwnd, Capture::StylusTap, "Press the controller button that taps with the stylus...  (Esc cancels)"),
                _ => {}
            }
            0
        }
        WM_NOTIFY => {
            // SAFETY: for WM_NOTIFY, `lp` points at an NMHDR from one of the lists.
            let hdr = unsafe { &*(lp as *const windows_sys::Win32::UI::Controls::NMHDR) };
            if hdr.code == LVN_ITEMCHANGED && hdr.idFrom == TLIST_ID {
                redraw_preview();
            }
            if hdr.code == NM_DBLCLK {
                let target = if hdr.idFrom == TLIST_ID { B_T_KEY } else { B_KEY };
                // SAFETY: re-dispatch as the matching "change key" button.
                unsafe { SendMessageW(hwnd, WM_COMMAND, target, 0) };
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let capture = lock(&CTL).as_ref().and_then(|c| c.capture);
            let teaching = lock(&CTL).as_ref().is_some_and(|c| c.teach.is_some());
            if wp == 0x1B && teaching {
                // Escape while teaching: skip this input.
                if let Some(t) = lock(&CTL).as_mut().and_then(|c| c.teach.as_mut()) {
                    t.learned.push(None);
                    t.step += 1;
                    t.waiting_release = false;
                }
                teach_advance();
                return 0;
            }
            if wp == 0x1B {
                // Escape: cancel a capture, or close.
                if capture.is_some() {
                    if let Some(c) = lock(&CTL).as_mut() {
                        c.capture = None;
                    }
                    status("Cancelled.");
                } else {
                    close_controls();
                }
                return 0;
            }
            if matches!(capture, Some(Capture::Key | Capture::TouchKey)) {
                let ext = if (lp >> 24) & 1 != 0 { 0xE000 } else { 0 };
                let sc = ((lp >> 16) & 0xFF) as u32 | ext;
                use winit::platform::scancode::PhysicalKeyExtScancode;
                let key = match winit::keyboard::PhysicalKey::from_scancode(sc) {
                    winit::keyboard::PhysicalKey::Code(k) => Some(k).filter(|k| crate::controls::key_name(*k).is_some()),
                    _ => None,
                };
                let got = lock(&CTL).as_ref().map(|c| (c.list, c.tlist, c.link.binds.clone()));
                let (Some(k), Some((list, tlist, binds))) = (key, got) else {
                    status("That key can't be used (it's kept for the menu or shortcuts). Try another, or Esc.");
                    return 0;
                };
                if let Some(c) = lock(&CTL).as_mut() {
                    c.capture = None;
                }
                let (i, ti) = (selected(list), selected(tlist));
                let name = crate::controls::key_label(Some(k));
                if capture == Some(Capture::Key) {
                    let i = i.unwrap_or(0);
                    lock(&binds).set_key(i, k);
                    refresh(Some(i), ti, &format!("{} is now {name}.", BUTTONS[i].1));
                } else if let Some(ti) = ti {
                    if let Some(t) = lock(&binds).touch.get_mut(ti) {
                        t.key = Some(k);
                    }
                    refresh(i, Some(ti), &format!("That touch point is now {name}."));
                }
                return 0;
            }
            // SAFETY: default handling for keys we don't use.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_TIMER => {
            // Watch the controller (assign a button while waiting for one; show whether one is
            // connected) and the touch-screen spot being picked in the game window.
            let mut assigned = None;
            let mut label = None;
            let mut taught = false;
            if let Some(c) = lock(&CTL).as_mut() {
                let now = c.pad.poll();
                // Teaching: record the first input that differs from rest, then wait for it to
                // be let go before the next step.
                let reading = c.teach.as_ref().and(c.pad.raw_pad()).and_then(|p| p.read());
                if let (Some(t), Some(r)) = (c.teach.as_mut(), reading) {
                    let change = crate::gamepads::first_change(&t.rest, &r);
                    if t.waiting_release {
                        t.waiting_release = change.is_some();
                    } else if let Some(src) = change {
                        t.learned.push(Some(src));
                        t.step += 1;
                        t.waiting_release = true;
                        taught = true;
                    }
                }
                let fresh = if c.pad_prev == u32::MAX { 0 } else { now & !c.pad_prev };
                c.pad_prev = now;
                if let Some(what @ (Capture::Pad | Capture::TouchPad | Capture::StylusTap)) = c.capture
                    && fresh != 0
                {
                    assigned = Some((what, selected(c.list), selected(c.tlist), fresh.isolate_lowest_one(), c.link.binds.clone()));
                    c.capture = None;
                }
                if c.pad_seen != Some(c.pad.connected()) {
                    c.pad_seen = Some(c.pad.connected());
                    label = Some((c.pad_label, c.pad.connected()));
                }
            }
            if taught {
                teach_advance();
            }
            if let Some((h, on)) = label {
                let what = lock(&CTL).as_ref().and_then(|c| c.pad.describe());
                set_text(h, &if on { format!("Controller: {}", what.unwrap_or_else(|| "connected".into())) } else { "Controller: none found (plug one in any time)".to_string() });
            }
            if let Some((what, i, ti, bit, binds)) = assigned {
                let name = crate::controls::pad_label(bit);
                let mut b = lock(&binds);
                let note = match what {
                    Capture::Pad => {
                        let i = i.unwrap_or(0);
                        b.pad[i] = bit;
                        format!("{} is now controller {name}.", BUTTONS[i].1)
                    }
                    Capture::TouchPad => {
                        if let Some(t) = ti.and_then(|ti| b.touch.get_mut(ti)) {
                            t.pad = bit;
                        }
                        format!("That touch point is now controller {name}.")
                    }
                    _ => {
                        b.stylus_tap = bit;
                        format!("The stylus now taps with {name}.")
                    }
                };
                drop(b);
                refresh(i, ti, &note);
            }
            0
        }
        WM_CLOSE => {
            close_controls();
            0
        }
        WM_DPICHANGED => {
            // Moved to a screen with different scaling: open again at that scale (the controls
            // are saved on close, so nothing is lost).
            close_controls();
            post(id::CONTROLS);
            0
        }
        WM_DESTROY => {
            if let Some(c) = lock(&CTL).take() {
                c.link.open.store(false, Ordering::Release);
                // SAFETY: our font, no longer used by the destroyed children.
                unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(c.font) };
            }
            0
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Open the Controls window (or bring it forward if it is open).
pub fn open_controls(owner: HWND, link: ControlsLink) {
    use windows_sys::Win32::Graphics::Gdi::{COLOR_BTNFACE, CreateFontW};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    let existing = controls_hwnd();
    if existing != 0 {
        // SAFETY: a live window of ours.
        unsafe { SetForegroundWindow(existing) };
        return;
    }
    let class = wide("NdsRecompControls");
    // SAFETY: registering our window class (a repeat registration just fails harmlessly) and
    // creating the window and its controls on this (the window) thread.
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let icc = windows_sys::Win32::UI::Controls::INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<windows_sys::Win32::UI::Controls::INITCOMMONCONTROLSEX>() as u32,
            dwICC: 1, // ICC_LISTVIEW_CLASSES
        };
        windows_sys::Win32::UI::Controls::InitCommonControlsEx(&icc);
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(ctl_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: 0,
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as isize,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let pclass = wide("NdsRecompTouchPreview");
        let pwc = WNDCLASSW { lpfnWndProc: Some(preview_proc), hbrBackground: 0, hCursor: LoadCursorW(0, IDC_HAND), lpszClassName: pclass.as_ptr(), ..wc };
        RegisterClassW(&pwc);
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(owner).max(96) as i32;
        let px = |v: i32| v * dpi / 96;
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let mut r = windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: px(834), bottom: px(704) };
        AdjustWindowRectEx(&mut r, style, 0, 0);
        let title = wide("Controls");
        let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), style, CW_USEDEFAULT, CW_USEDEFAULT, r.right - r.left, r.bottom - r.top, owner, 0, inst, std::ptr::null());
        if hwnd == 0 {
            return;
        }
        let face = wide("Segoe UI");
        let font = CreateFontW(-px(15), 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 5, 0, face.as_ptr());
        let child = |class: &str, text: &str, style: u32, x: i32, y: i32, w: i32, h: i32, cid: usize| {
            let (c, t) = (wide(class), wide(text));
            let h = CreateWindowExW(0, c.as_ptr(), t.as_ptr(), WS_CHILD | WS_VISIBLE | style, px(x), px(y), px(w), px(h), hwnd, cid as isize, inst, std::ptr::null());
            SendMessageW(h, WM_SETFONT, font as usize, 1);
            h
        };
        let columns = |list: HWND, cols: &[(&str, i32)]| {
            SendMessageW(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, 0x20 | 0x1); // full-row select, grid lines
            for (i, (name, w)) in cols.iter().enumerate() {
                let mut t = wide(name);
                let mut col: windows_sys::Win32::UI::Controls::LVCOLUMNW = std::mem::zeroed();
                col.mask = 0x2 | 0x4; // LVCF_WIDTH | LVCF_TEXT
                col.cx = px(*w);
                col.pszText = t.as_mut_ptr();
                SendMessageW(list, LVM_INSERTCOLUMNW, i, &mut col as *mut _ as isize);
            }
        };
        let list_style = WS_BORDER | WS_TABSTOP | 0x1 | 0x4 | 0x8 | 0x8000; // report, single select, keep selection, no sorting
        child("STATIC", "Buttons: choose a DS button, then change its key or controller button (double-click a row to change its key).", 0, 14, 10, 806, 40, 0);
        let list = child("SysListView32", "", list_style, 14, 54, 330, 296, LIST_ID);
        columns(list, &[("DS button", 90), ("Key", 100), ("Controller", 130)]);
        child("BUTTON", "Change &key...", WS_TABSTOP | 0x1, 360, 54, 186, 32, B_KEY);
        child("BUTTON", "Change &controller button...", WS_TABSTOP, 360, 94, 186, 32, B_PAD);
        child("BUTTON", "C&lear controller button", WS_TABSTOP, 360, 134, 186, 32, B_CLEAR);
        child("BUTTON", "&Reset all to defaults", WS_TABSTOP, 360, 174, 186, 32, B_RESET);
        let pad_label = child("STATIC", "", 0, 360, 222, 186, 74, 0);
        child("BUTTON", "Set &up this controller...", WS_TABSTOP, 360, 300, 186, 32, B_TEACH);
        child("STATIC", "Touch screen: keys or controller buttons that tap a spot. Click the picture to add a point, click a point to select it, drag to move it.", 0, 14, 352, 806, 34, 0);
        let tlist = child("SysListView32", "", list_style, 14, 388, 330, 150, TLIST_ID);
        columns(tlist, &[("Spot (x, y)", 90), ("Key", 100), ("Controller", 130)]);
        child("BUTTON", "&Add touch point", WS_TABSTOP, 360, 388, 186, 32, B_T_ADD);
        child("BUTTON", "Set k&ey...", WS_TABSTOP, 360, 426, 186, 32, B_T_KEY);
        child("BUTTON", "Set controller &button...", WS_TABSTOP, 360, 464, 186, 32, B_T_PAD);
        child("BUTTON", "Re&move touch point", WS_TABSTOP, 360, 502, 186, 32, B_T_REMOVE);
        let stylus_check = child("BUTTON", "Right stick moves a &stylus pointer", WS_TABSTOP | 0x3 /* BS_AUTOCHECKBOX */, 14, 548, 330, 24, B_STYLUS);
        let stylus_label = child("STATIC", "", 0, 34, 574, 310, 22, 0);
        child("BUTTON", "Change &tap button...", WS_TABSTOP, 360, 548, 186, 32, B_STYLUS_TAP);
        let preview = child("NdsRecompTouchPreview", "", WS_BORDER, 562, 388, 258, 194, 0);
        child("BUTTON", "&Presets...", WS_TABSTOP, 562, 596, 258, 32, B_PRESETS);
        let status = child("STATIC", "", 0, 14, 642, 670, 52, 0);
        child("BUTTON", "Close", WS_TABSTOP, 704, 652, 116, 34, B_CLOSE);
        link.open.store(true, Ordering::Release);
        *lock(&CTL) = Some(Ctl {
            hwnd,
            list,
            tlist,
            status,
            pad_label,
            stylus_check,
            stylus_label,
            preview,
            drag: None,
            capture: None,
            pad: Pad::default(),
            pad_prev: 0,
            pad_seen: None,
            teach: None,
            link: link.clone(),
            font,
        });
        refresh(Some(0), None, "Changes are saved when you close this window. The game is paused while it is open.");
        SetTimer(hwnd, 1, 30, None);
        ShowWindow(hwnd, SW_SHOW);
        windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(list);
    }
}

// ---- The Sliders window ---------------------------------------------------------------------
// Fine adjustment for the analog settings, beside the menu's presets. Sliders are off unless
// the player turns them on (here, or Advanced > Allow sliders); then each setting can be
// switched to Custom, which unlocks its slider. A setting that isn't custom stays on its
// presets. Like every setting here, these change only how the game is shown and heard.

use crate::settings::{SLIDER_BUFFER as SL_BUFFER, SLIDER_PIP_OPACITY as SL_PIP_OPACITY, SLIDER_PIP_SIZE as SL_PIP_SIZE, SLIDER_SIZES as SL_SIZES, SLIDER_VOLUME as SL_VOLUME};

/// The sliders, in window order: (label, min, max).
const SLIDERS: [(&str, i32, i32); 5] = [
    ("Volume", 0, 100),
    ("Sound buffer", *crate::settings::BUFFER_RANGE.start() as i32, *crate::settings::BUFFER_RANGE.end() as i32),
    ("Screen sizes", -50, 50),
    ("Picture-in-picture size", 15, 60),
    ("Picture-in-picture opacity", 10, 100),
];
const SL_CLOSE: usize = 40;
const SL_RESET: usize = 41;
const SL_MASTER: usize = 42;
/// Custom check boxes: this + the setting's index.
const SL_CUSTOM: usize = 30;
const TBM_GETPOS: u32 = 0x0400;

struct Sl {
    hwnd: HWND,
    master: HWND,
    checks: [HWND; 5],
    bars: [HWND; 5],
    values: [HWND; 5],
    font: isize,
}

static SL: Mutex<Option<Sl>> = Mutex::new(None);
/// The sliders' positions, for the game window to apply (see `slider_values`), and whether
/// the latest change is final (the slider was let go), so the window may resize.
static SL_POS: Mutex<([i32; 5], bool)> = Mutex::new(([0; 5], false));

/// The Sliders window, if open.
pub fn sliders_hwnd() -> HWND {
    lock(&SL).as_ref().map_or(0, |w| w.hwnd)
}

/// Slider positions for these settings.
pub fn slider_positions(s: &Settings) -> [i32; 5] {
    [s.volume as i32, s.buffer as i32, crate::settings::sizes_to_slider(s.sizes), s.pip_size as i32, s.pip_opacity as i32]
}

/// Set when the screen-size slider moved and the window has not been resized for it yet.
static SIZES_MOVED: AtomicBool = AtomicBool::new(false);

/// Put the positions of the custom settings' sliders into settings. Returns whether to resize
/// the window now: the screen sizes changed and the slider has been let go (`done`).
pub fn apply_sliders(s: &mut Settings, p: [i32; 5], done: bool) -> bool {
    let clamp = |i: usize| p[i].clamp(SLIDERS[i].1, SLIDERS[i].2);
    if s.is_custom(SL_VOLUME) && s.volume != clamp(SL_VOLUME) as u32 {
        s.volume = clamp(SL_VOLUME) as u32;
        s.mute = false;
    }
    if s.is_custom(SL_BUFFER) {
        s.buffer = clamp(SL_BUFFER) as u32;
    }
    // Keep a preset's exact weights while its slider position is unchanged.
    if s.is_custom(SL_SIZES) && crate::settings::sizes_to_slider(s.sizes) != clamp(SL_SIZES) {
        s.sizes = crate::settings::slider_to_sizes(clamp(SL_SIZES));
        SIZES_MOVED.store(true, Ordering::Release);
    }
    if s.is_custom(SL_PIP_SIZE) {
        s.pip_size = clamp(SL_PIP_SIZE) as u32;
    }
    if s.is_custom(SL_PIP_OPACITY) {
        s.pip_opacity = clamp(SL_PIP_OPACITY) as u32;
    }
    done && SIZES_MOVED.swap(false, Ordering::AcqRel)
}

/// The latest slider positions and whether the change is final.
pub fn slider_values() -> ([i32; 5], bool) {
    *lock(&SL_POS)
}

fn value_text(i: usize, v: i32) -> String {
    match i {
        SL_VOLUME => format!("{v}%"),
        SL_BUFFER => {
            let ms = f64::from(v) * crate::audio::FRAMES as f64 * 1000.0 / crate::sound::OUT_RATE as f64;
            let tag = match v as u32 {
                crate::settings::BUFFER_LOW => "  (Low delay preset)",
                crate::settings::BUFFER_NORMAL => "  (Normal preset)",
                crate::settings::BUFFER_SAFE => "  (Safe preset)",
                _ => "",
            };
            format!("about {ms:.0} ms{tag}")
        }
        SL_SIZES => match v {
            0 => "equal (original)".to_string(),
            v if v > 0 => format!("top screen {:.0}% larger", 100.0 * 100.0 / f64::from(100 - v) - 100.0),
            v => format!("touch screen {:.0}% larger", 100.0 * 100.0 / f64::from(100 + v) - 100.0),
        },
        _ => format!("{v}%"),
    }
}

fn set_check(h: HWND, on: bool) {
    send(h, BM_SETCHECK, usize::from(on), 0);
}

fn enable(h: HWND, on: bool) {
    // SAFETY: a live child window of ours.
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(h, i32::from(on)) };
}

/// Show these settings in the Sliders window, if it is open: switches, which sliders are
/// unlocked, and their positions (after a menu preset is chosen, for example).
pub fn show_sliders(s: &Settings) {
    let Some((master, checks, bars, values)) = lock(&SL).as_ref().map(|w| (w.master, w.checks, w.bars, w.values)) else { return };
    set_check(master, s.sliders);
    for (i, v) in slider_positions(s).into_iter().enumerate() {
        set_check(checks[i], s.custom[i]);
        enable(checks[i], s.sliders);
        enable(bars[i], s.is_custom(i));
        if send(bars[i], TBM_GETPOS, 0, 0) as i32 != v {
            send(bars[i], windows_sys::Win32::UI::Controls::TBM_SETPOS, 1, v as isize);
        }
        let text = value_text(i, v);
        let tag = if s.is_custom(i) || text.contains("preset") || text.contains("original") { "" } else { "  (preset)" };
        set_text(values[i], &format!("{text}{tag}"));
    }
    lock(&SL_POS).0 = slider_positions(s);
}

unsafe extern "system" fn sl_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HSCROLL => {
            let Some((bars, values)) = lock(&SL).as_ref().map(|w| (w.bars, w.values)) else { return 0 };
            let mut p = [0; 5];
            for i in 0..5 {
                p[i] = send(bars[i], TBM_GETPOS, 0, 0) as i32;
                if lp == bars[i] {
                    set_text(values[i], &value_text(i, p[i]));
                }
            }
            // TB_THUMBTRACK (5): still dragging; anything else: let go or a key/click step.
            let done = wp & 0xFFFF != 5;
            let old = lock(&SL_POS).0;
            if old != p || done {
                *lock(&SL_POS) = (p, done);
                post(id::SLIDERS_CHANGED);
            }
            0
        }
        WM_COMMAND => {
            match wp & 0xFFFF {
                SL_CLOSE => {
                    // SAFETY: destroying our own window on its thread.
                    unsafe { DestroyWindow(hwnd) };
                }
                SL_RESET => post(id::SLIDERS_RESET),
                SL_MASTER => post(id::SLIDERS_ALLOW),
                c if (SL_CUSTOM..SL_CUSTOM + 5).contains(&c) => post(id::SLIDER_CUSTOM + (c - SL_CUSTOM) as u16),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            // SAFETY: destroying our own window on its thread.
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            if let Some(w) = lock(&SL).take() {
                // SAFETY: our font, no longer used by the destroyed children.
                unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(w.font) };
            }
            0
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Open the Sliders window (or bring it forward if it is open). The game keeps running, so
/// each change is seen and heard at once.
pub fn open_sliders(owner: HWND, s: &Settings) {
    use windows_sys::Win32::Graphics::Gdi::{COLOR_BTNFACE, CreateFontW};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    if let Some(h) = lock(&SL).as_ref().map(|w| w.hwnd) {
        // SAFETY: a live window of ours.
        unsafe { SetForegroundWindow(h) };
        return;
    }
    let class = wide("NdsRecompSliders");
    // SAFETY: registering our window class (a repeat registration just fails harmlessly) and
    // creating the window and its controls on this (the window) thread.
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let icc = windows_sys::Win32::UI::Controls::INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<windows_sys::Win32::UI::Controls::INITCOMMONCONTROLSEX>() as u32,
            dwICC: 0x4, // ICC_BAR_CLASSES (trackbars)
        };
        windows_sys::Win32::UI::Controls::InitCommonControlsEx(&icc);
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(sl_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: 0,
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as isize,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(owner).max(96) as i32;
        let px = |v: i32| v * dpi / 96;
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let (row, top) = (64, 72);
        let (cw, ch) = (520, top + row * 5 + 56);
        let mut r = windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: px(cw), bottom: px(ch) };
        AdjustWindowRectEx(&mut r, style, 0, 0);
        let title = wide("Sliders");
        let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), style, CW_USEDEFAULT, CW_USEDEFAULT, r.right - r.left, r.bottom - r.top, owner, 0, inst, std::ptr::null());
        if hwnd == 0 {
            return;
        }
        let face = wide("Segoe UI");
        let font = CreateFontW(-px(15), 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 5, 0, face.as_ptr());
        let child = |class: &str, text: &str, style: u32, x: i32, y: i32, w: i32, h: i32, cid: usize| {
            let (c, t) = (wide(class), wide(text));
            let h = CreateWindowExW(0, c.as_ptr(), t.as_ptr(), WS_CHILD | WS_VISIBLE | style, px(x), px(y), px(w), px(h), hwnd, cid as isize, inst, std::ptr::null());
            SendMessageW(h, WM_SETFONT, font as usize, 1);
            h
        };
        const CHECKBOX: u32 = 0x3; // BS_AUTOCHECKBOX
        let master = child("BUTTON", "&Use sliders (off: the menus' presets only)", WS_TABSTOP | CHECKBOX, 14, 10, cw - 28, 24, SL_MASTER);
        child("STATIC", "Custom unlocks a setting's slider; unticking it goes back to the nearest preset.", 0, 14, 38, cw - 28, 24, 0);
        let pos = slider_positions(s);
        let (mut checks, mut bars, mut values) = ([0; 5], [0; 5], [0; 5]);
        for (i, (label, lo, hi)) in SLIDERS.iter().enumerate() {
            let y = top + row * i as i32;
            checks[i] = child("BUTTON", "Custom", WS_TABSTOP | CHECKBOX, 14, y, 80, 22, SL_CUSTOM + i);
            child("STATIC", label, 0, 100, y + 2, 250, 22, 0);
            values[i] = child("STATIC", "", 0x2 /* SS_RIGHT */, 300, y + 2, cw - 314, 22, 0);
            // TBS_AUTOTICKS (1); tab stop so the arrow keys step it.
            bars[i] = child("msctls_trackbar32", "", WS_TABSTOP | 0x1, 94, y + 24, cw - 102, 34, 20 + i);
            send(bars[i], windows_sys::Win32::UI::Controls::TBM_SETRANGEMIN, 0, *lo as isize);
            send(bars[i], windows_sys::Win32::UI::Controls::TBM_SETRANGEMAX, 0, *hi as isize);
            let tick = if hi - lo > 40 { 10 } else { 1 };
            send(bars[i], windows_sys::Win32::UI::Controls::TBM_SETTICFREQ, tick as usize, 0);
            send(bars[i], windows_sys::Win32::UI::Controls::TBM_SETPAGESIZE, 0, tick as isize);
            send(bars[i], windows_sys::Win32::UI::Controls::TBM_SETPOS, 1, pos[i] as isize);
        }
        let by = top + row * 5 + 12;
        child("BUTTON", "&Reset these to defaults", WS_TABSTOP, 14, by, 200, 32, SL_RESET);
        child("BUTTON", "Close", WS_TABSTOP | 0x1, cw - 130, by, 116, 32, SL_CLOSE);
        *lock(&SL_POS) = (pos, false);
        *lock(&SL) = Some(Sl { hwnd, master, checks, bars, values, font });
        show_sliders(s);
        ShowWindow(hwnd, SW_SHOW);
        windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(master);
    }
}

// ---- The About window -----------------------------------------------------------------------

static ABOUT: AtomicIsize = AtomicIsize::new(0);
const AB_TEXT: usize = 1;
const AB_COPY: usize = 2;
const AB_CLOSE: usize = 3;

unsafe extern "system" fn about_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            match wp & 0xFFFF {
                AB_COPY => {
                    // SAFETY: our own edit control: select everything and copy it.
                    unsafe {
                        let edit = GetDlgItem(hwnd, AB_TEXT as i32);
                        SendMessageW(edit, 0x00B1 /* EM_SETSEL */, 0, -1);
                        SendMessageW(edit, 0x0301 /* WM_COPY */, 0, 0);
                    }
                }
                AB_CLOSE => {
                    // SAFETY: destroying our own window on its thread.
                    unsafe { DestroyWindow(hwnd) };
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            // SAFETY: destroying our own window on its thread.
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            ABOUT.store(0, Ordering::Release);
            0
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// The About window, if open.
pub fn about_hwnd() -> HWND {
    ABOUT.load(Ordering::Acquire)
}

/// Open the About window (or bring it forward): the text is selectable, and Copy puts all of
/// it on the clipboard (for a bug report, say).
pub fn open_about(owner: HWND, text: &str) {
    use windows_sys::Win32::Graphics::Gdi::{COLOR_BTNFACE, CreateFontW};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    let open = about_hwnd();
    if open != 0 {
        // SAFETY: a live window of ours.
        unsafe { SetForegroundWindow(open) };
        return;
    }
    let class = wide("NdsRecompAbout");
    // SAFETY: registering our window class (a repeat registration just fails harmlessly) and
    // creating the window and its controls on this (the window) thread.
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(about_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: 0,
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as isize,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(owner).max(96) as i32;
        let px = |v: i32| v * dpi / 96;
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let (cw, ch) = (640, 520);
        let mut r = windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: px(cw), bottom: px(ch) };
        AdjustWindowRectEx(&mut r, style, 0, 0);
        let title = wide("About");
        let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), style, CW_USEDEFAULT, CW_USEDEFAULT, r.right - r.left, r.bottom - r.top, owner, 0, inst, std::ptr::null());
        if hwnd == 0 {
            return;
        }
        // The window's font lives as long as the program (one small object, made once).
        static FONT: AtomicIsize = AtomicIsize::new(0);
        if FONT.load(Ordering::Acquire) == 0 {
            let face = wide("Segoe UI");
            FONT.store(CreateFontW(-px(15), 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 5, 0, face.as_ptr()), Ordering::Release);
        }
        let font = FONT.load(Ordering::Acquire);
        let child = |class: &str, text: &str, style: u32, x: i32, y: i32, w: i32, h: i32, cid: usize| {
            let (c, t) = (wide(class), wide(text));
            let h = CreateWindowExW(0, c.as_ptr(), t.as_ptr(), WS_CHILD | WS_VISIBLE | style, px(x), px(y), px(w), px(h), hwnd, cid as isize, inst, std::ptr::null());
            SendMessageW(h, WM_SETFONT, font as usize, 1);
            h
        };
        // ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL, a border and a scroll bar.
        child("EDIT", text, WS_BORDER | WS_VSCROLL | WS_TABSTOP | 0x4 | 0x800 | 0x40, 14, 14, cw - 28, ch - 76, AB_TEXT);
        child("BUTTON", "&Copy all", WS_TABSTOP, 14, ch - 48, 120, 34, AB_COPY);
        let close = child("BUTTON", "Close", WS_TABSTOP | 0x1, cw - 130, ch - 48, 116, 34, AB_CLOSE);
        ABOUT.store(hwnd, Ordering::Release);
        ShowWindow(hwnd, SW_SHOW);
        windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(close);
    }
}
