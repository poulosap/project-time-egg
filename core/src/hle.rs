//! High-level stand-ins: the ARM9 BIOS calls (`swi`) and the ARM7, which the recompiled game
//! never runs. The ARM7 side answers the ARM9's messages the way the game expects; what it
//! needs to answer is learned by running the game and watching what it waits on.

use crate::bus::Bus;
use crate::cpu::Cpu;
use std::collections::VecDeque;

#[derive(Default, Debug)]
pub struct Arm7 {
    /// What the ARM9 reads in IPCSYNC bits 0-3.
    pub sync_out: u8,
    /// What the ARM9 last wrote to IPCSYNC bits 8-11.
    pub sync_in: u8,
    pub to_arm9: VecDeque<u32>,
    /// Every message the ARM9 sent, in order (capped).
    pub log: Vec<u32>,
    pub messages: u64,
    /// Save memory (blank chip: 0xFF), and whether the game changed it.
    pub save: Vec<u8>,
    pub save_dirty: bool,
    /// Save-memory shared command block, and its contents at each request.
    pub backup_block: u32,
    pub backup_log: Vec<(u32, Vec<u32>)>,
    /// Where the stylus touches the bottom screen, in pixels.
    pub touch: Option<(u8, u8)>,
    /// Sound-driver alarms.
    pub alarms: [Alarm; 8],
    /// Sound driver's shared work area (0 until the ARM9 sends it).
    pub sound_work: u32,
    /// Sound commands seen: (id, arguments).
    pub sound_log: Vec<(u32, [u32; 4])>,
    /// Messages on channels the stand-in doesn't answer yet.
    pub unanswered: Vec<u32>,
    /// Times the ARM7 has moved on in the start-up handshake.
    pub handshakes: u32,
    sync_irq: bool,
}

/// Message channels, as seen in this game's ARM9 code.
pub const TAG_RTC: u32 = 5;
pub const TAG_TOUCH: u32 = 6;
pub const TAG_SOUND: u32 = 7;
/// Where the ARM7 leaves the latest touch-screen sample.
const TOUCH_SAMPLE: u32 = 0x027F_FFAA;

/// The touch sample as the ARM7 reports it: raw x in bits 0-11, raw y in bits 12-23, bit 24
/// set while touched. Raw values come from the firmware calibration set at boot (screen
/// (0x20, 0x20) reads (0x2DF, 0x32C), (0xE0, 0xA0) reads (0xD3B, 0xCE7)).
fn write_touch(bus: &mut Bus) {
    let v = match bus.arm7.touch {
        Some((x, y)) => {
            let raw = |p: u8, p1: i32, p2: i32, r1: i32, r2: i32| (r1 + (i32::from(p) - p1) * (r2 - r1) / (p2 - p1)).clamp(0, 0xFFF) as u32;
            raw(x, 0x20, 0xE0, 0x2DF, 0xD3B) | (raw(y, 0x20, 0xA0, 0x32C, 0xCE7) << 12) | (1 << 24)
        }
        None => 0,
    };
    bus.write16(TOUCH_SAMPLE, v as u16);
    bus.write16(TOUCH_SAMPLE + 2, (v >> 16) as u16);
}
pub const TAG_BACKUP: u32 = 11;
pub const TAG_CTRDG: u32 = 13;

/// A message from the ARM9 to the ARM7.
pub fn arm7_message(bus: &mut Bus, msg: u32) {
    bus.arm7.from_arm9(msg);
    let data = msg >> 6;
    match msg & 0x1F {
        TAG_SOUND if data != 0 => sound_commands(bus, data),
        TAG_BACKUP => {
            if data >= 0x0200_0000 {
                bus.arm7.backup_block = data;
            } else if bus.arm7.backup_block != 0 {
                backup_command(bus, data);
            }
            if bus.arm7.backup_log.len() < 40 {
                let block = bus.arm7.backup_block;
                let words: Vec<u32> = (0..12).map(|i| bus.read32(block + 4 * i)).collect();
                bus.arm7.backup_log.push((data, words));
            }
            // Requests carry bit 5; so does the answer that wakes the waiting thread.
            bus.arm7.to_arm9.push_back(TAG_BACKUP | (1 << 5));
        }
        TAG_TOUCH => {
            // Requests: bits 25/24 mark the first/last packet, bits 16-23 the command. The
            // answer has bit 24, the command in bits 8-14 and the result (0 = success) below.
            if data & (1 << 24) != 0 {
                let cmd = (data >> 16) & 0x7F;
                if cmd == 0 {
                    write_touch(bus);
                }
                bus.arm7.reply(TAG_TOUCH, (1 << 24) | (cmd << 8));
            }
        }
        TAG_RTC => {
            // Every clock command gets fresh date and time in the shared area, then success.
            write_clock(bus);
            let cmd = (data >> 8) & 0x7F;
            bus.arm7.reply(TAG_RTC, cmd << 8);
        }
        _ => {}
    }
}

/// One save-memory command. The shared block holds `[0]` result, `[3]` source, `[4]`
/// destination and `[5]` length; addresses in save memory are offsets into the chip.
fn backup_command(bus: &mut Bus, cmd: u32) {
    let block = bus.arm7.backup_block;
    let (src, dst, len) = (bus.read32(block + 12), bus.read32(block + 16), bus.read32(block + 20));
    let size = bus.read32(block + 24).clamp(512, 1 << 24) as usize;
    if bus.arm7.save.len() != size {
        bus.arm7.save.resize(size, 0xFF);
    }
    let mut result = 0;
    match cmd {
        BACKUP_READ => {
            for i in 0..len {
                let b = bus.arm7.save.get((src + i) as usize).copied().unwrap_or(0xFF);
                bus.write8(dst + i, b);
            }
        }
        BACKUP_WRITE => {
            for i in 0..len {
                let b = bus.read8(src + i);
                if let Some(slot) = bus.arm7.save.get_mut((dst + i) as usize) {
                    *slot = b;
                }
            }
            bus.arm7.save_dirty = true;
        }
        BACKUP_VERIFY => {
            for i in 0..len {
                if bus.arm7.save.get((dst + i) as usize).copied() != Some(bus.read8(src + i)) {
                    result = 1;
                    break;
                }
            }
        }
        _ => {}
    }
    bus.now += u64::from(len) * 8;
    bus.write32(block, result);
}

const BACKUP_READ: u32 = 6;
const BACKUP_VERIFY: u32 = 7;
const BACKUP_WRITE: u32 = 8;

fn bcd(v: u64) -> u8 {
    (((v / 10) % 10) << 4 | (v % 10)) as u8
}

/// The clock runs on emulated time from a fixed start (Thursday 1 January 2026, 12:00:00),
/// so every run of the game sees the same times.
fn write_clock(bus: &mut Bus) {
    let secs = 12 * 3600 + bus.now / (crate::bus::TICKS_PER_FRAME * 60);
    let days = secs / 86_400;
    let (h, m, sec) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    // Day of month within January is enough for the time any run lasts.
    let day = 1 + days % 31;
    let weekday = (4 + days) % 7;
    let date = [bcd(26), bcd(1), bcd(day), weekday as u8];
    let time = [bcd(h) | if h >= 12 { 0x40 } else { 0 }, bcd(m), bcd(sec), 0];
    for (i, b) in date.iter().chain(time.iter()).enumerate() {
        bus.write8(0x027F_FDE8 + i as u32, *b);
    }
}

/// Walk a sound command list: `{ next, id, arg[4] }` records linked through `next`.
fn sound_commands(bus: &mut Bus, mut cmd: u32) {
    let mut n = 0;
    while cmd != 0 && n < 1024 {
        let next = bus.read32(cmd);
        let id = bus.read32(cmd + 4);
        let args = [bus.read32(cmd + 8), bus.read32(cmd + 12), bus.read32(cmd + 16), bus.read32(cmd + 20)];
        // Keep the most recent commands.
        if bus.arm7.sound_log.len() >= 64 {
            bus.arm7.sound_log.remove(0);
        }
        bus.arm7.sound_log.push((id, args));
        match id {
            SND_SHARED_WORK => bus.arm7.sound_work = args[0],
            SND_SETUP_ALARM => {
                if let Some(a) = bus.arm7.alarms.get_mut(args[0] as usize) {
                    *a = Alarm { delay: u64::from(args[1]), period: u64::from(args[2]), id: args[3] & 0xFF, next: None };
                }
            }
            SND_START_TIMER | SND_STOP_TIMER => {
                let now = bus.now;
                for (n, a) in bus.arm7.alarms.iter_mut().enumerate() {
                    if args[2] & (1 << n) != 0 {
                        a.next = (id == SND_START_TIMER).then(|| now + a.delay.max(1) * OS_TICK);
                    }
                }
            }
            _ => {}
        }
        cmd = next;
        n += 1;
    }
    // Tell the ARM9 this list is done: the shared work area's first word counts finished lists.
    let work = bus.arm7.sound_work;
    if work != 0 {
        let done = bus.read32(work).wrapping_add(1);
        bus.write32(work, done);
    }
}

/// Sound commands the stand-in acts on.
const SND_SHARED_WORK: u32 = 0x1D;
const SND_SETUP_ALARM: u32 = 0x12;
const SND_START_TIMER: u32 = 0x0C;
const SND_STOP_TIMER: u32 = 0x0D;
/// One SDK tick (33.514 MHz / 64) in bus ticks.
const OS_TICK: u64 = 64;

/// A sound-driver alarm: after `delay` SDK ticks, then every `period` (0: once), the ARM7
/// tells the ARM9 `alarm | id << 8` on the sound channel.
#[derive(Default, Debug, Clone, Copy)]
pub struct Alarm {
    pub delay: u64,
    pub period: u64,
    pub id: u32,
    pub next: Option<u64>,
}

/// Bring the ARM7's timed work up to `bus.now`: due sound alarms send their message.
pub fn arm7_advance(bus: &mut Bus) {
    let now = bus.now;
    for n in 0..bus.arm7.alarms.len() {
        let a = bus.arm7.alarms[n];
        let Some(mut due) = a.next else { continue };
        while due <= now {
            bus.arm7.reply(TAG_SOUND, n as u32 | (a.id << 8));
            if a.period == 0 {
                bus.arm7.alarms[n].next = None;
                break;
            }
            due += a.period * OS_TICK;
            bus.arm7.alarms[n].next = Some(due);
        }
    }
}

/// When the ARM7 next has something to say on its own.
pub fn arm7_next_event(bus: &Bus) -> Option<u64> {
    bus.arm7.alarms.iter().filter_map(|a| a.next).min()
}

/// Shared word where the ARM7 marks the message channels (tags) it has handlers for.
pub const ARM7_READY_TAGS: u32 = 0x027F_FF8C;

impl Arm7 {
    pub fn from_arm9(&mut self, msg: u32) {
        self.messages += 1;
        if self.log.len() < 4096 {
            self.log.push(msg);
        }
        let tag = msg & 0x1F;
        let data = msg >> 6;
        match tag {
            TAG_SOUND | TAG_RTC | TAG_BACKUP | TAG_TOUCH => {} // handled with memory access in `arm7_message`
            // GBA-slot cartridge: the ARM9 has already copied the slot's header into the shared
            // buffer; the ARM7 acknowledges each command (with no GBA cartridge inserted there is
            // nothing more to report).
            TAG_CTRDG => self.reply(tag, data & 0x3F),
            _ => self.unanswered.push(msg),
        }
    }

    pub fn reply(&mut self, tag: u32, data: u32) {
        self.to_arm9.push_back(tag | (data << 6));
    }

    pub fn sync_irq_from_arm9(&mut self, _value: u8) {}

    /// The ARM9 wrote IPCSYNC. During start-up the two CPUs count through a handshake: the
    /// ARM9 echoes the ARM7's value and waits for the ARM7 to move on to a new one.
    pub fn sync_written(&mut self) {
        if self.sync_in == self.sync_out {
            self.sync_out = (self.sync_out + 1) & 0xF;
            self.handshakes += 1;
        }
    }

    pub fn take_sync_irq(&mut self) -> bool {
        std::mem::take(&mut self.sync_irq)
    }
}

/// Wait until an enabled interrupt is requested, then take it if the CPU accepts interrupts.
/// `at` is the waiting instruction: if the time limit comes first, execution pauses there so
/// the wait carries on when it resumes.
pub fn halt(cpu: &mut Cpu, at: u32) {
    loop {
        // The ARM9 keeps the ARM7 in step while it waits (the ARM7 may be what wakes it).
        if cpu.arm7.is_some() && (cpu.bus.now >= cpu.next_sync || cpu.bus.wake_other) {
            cpu.sync_arm7();
            if cpu.stopping {
                return;
            }
        }
        cpu.bus.advance();
        if cpu.bus.irq_lines() != 0 {
            break;
        }
        if cpu.bus.io32(0x0400_0210) == 0 {
            cpu.stop(format!("halted with no interrupts enabled (at {:#010x})", cpu.pc));
            return;
        }
        let mut next = cpu.bus.next_event();
        if cpu.arm7.is_some() {
            next = next.min(cpu.next_sync);
        }
        cpu.bus.now = next.max(cpu.bus.now + 1);
        if cpu.bus.now >= cpu.limit {
            cpu.pc = at;
            cpu.asleep = true;
            cpu.pause();
            return;
        }
    }
    cpu.events();
}

fn intr_wait(cpu: &mut Cpu, discard: bool, mask: u32, at: u32) {
    let flags_at = if cpu.is_arm7 { 0x0380_FFF8 } else { (cpu.cp15_dtcm & 0xFFFF_F000).wrapping_add(0x3FF8) };
    if discard {
        let f = cpu.bus.read32(flags_at) & !mask;
        cpu.bus.write32(flags_at, f);
    }
    // The BIOS turns interrupts on for the wait.
    let ime = cpu.bus.io32(0x0400_0208);
    cpu.bus.set_io32(0x0400_0208, 1);
    let was_off = cpu.irq_off;
    cpu.irq_off = false;
    loop {
        let f = cpu.bus.read32(flags_at);
        if f & mask != 0 {
            cpu.bus.write32(flags_at, f & !mask);
            break;
        }
        halt(cpu, at);
        if cpu.stopping || cpu.unwind {
            // Another thread runs now. Imprecise: when this one resumes it won't still be
            // waiting, as it would be inside the real BIOS (this game doesn't use IntrWait).
            break;
        }
    }
    cpu.irq_off = was_off;
    cpu.bus.set_io32(0x0400_0208, ime);
}

fn lz77(cpu: &mut Cpu, mut src: u32, dst: u32, halfwords: bool) {
    let header = cpu.bus.read32(src);
    src += 4;
    let size = (header >> 8) as usize;
    let mut out: Vec<u8> = Vec::with_capacity(size);
    while out.len() < size {
        let flags = cpu.bus.read8(src);
        src += 1;
        for bit in (0..8).rev() {
            if out.len() >= size {
                break;
            }
            if flags & (1 << bit) == 0 {
                out.push(cpu.bus.read8(src));
                src += 1;
            } else {
                let b0 = usize::from(cpu.bus.read8(src));
                let b1 = usize::from(cpu.bus.read8(src + 1));
                src += 2;
                let len = (b0 >> 4) + 3;
                let disp = (((b0 & 0xF) << 8) | b1) + 1;
                for _ in 0..len {
                    if out.len() >= size {
                        break;
                    }
                    let b = if disp <= out.len() { out[out.len() - disp] } else { 0 };
                    out.push(b);
                }
            }
        }
    }
    write_out(cpu, dst, &out, halfwords);
}

fn write_out(cpu: &mut Cpu, dst: u32, out: &[u8], halfwords: bool) {
    if halfwords {
        for (i, pair) in out.chunks(2).enumerate() {
            let v = u16::from(pair[0]) | (u16::from(*pair.get(1).unwrap_or(&0)) << 8);
            cpu.bus.write16(dst + 2 * i as u32, v);
        }
    } else {
        for (i, &b) in out.iter().enumerate() {
            cpu.bus.write8(dst + i as u32, b);
        }
    }
    cpu.bus.now += out.len() as u64 / 2;
}

fn rle(cpu: &mut Cpu, mut src: u32, dst: u32, halfwords: bool) {
    let header = cpu.bus.read32(src);
    src += 4;
    let size = (header >> 8) as usize;
    let mut out = Vec::with_capacity(size);
    while out.len() < size {
        let flag = cpu.bus.read8(src);
        src += 1;
        if flag & 0x80 != 0 {
            let b = cpu.bus.read8(src);
            src += 1;
            for _ in 0..usize::from(flag & 0x7F) + 3 {
                out.push(b);
            }
        } else {
            for _ in 0..usize::from(flag) + 1 {
                out.push(cpu.bus.read8(src));
                src += 1;
            }
        }
    }
    out.truncate(size);
    write_out(cpu, dst, &out, halfwords);
}

/// ARM7 BIOS tables, computed: sine (64 entries, a quarter wave of `sin * 0x8000`), pitch
/// (768 entries, `(2^(i/768) - 1) * 0x10000`) and volume (724 entries, 0.1 dB steps from
/// -72.3 dB, scaled within the four divider ranges the sound driver pairs them with).
fn bios7_table(num: u8, i: u32) -> u32 {
    match num {
        0x1A => ((f64::from(i & 63) * std::f64::consts::PI * 2.0 / 256.0).sin() * 32768.0).round().min(32767.0) as u32,
        0x1B => ((2f64.powf(f64::from(i.min(767)) / 768.0) - 1.0) * 65536.0).round() as u32 & 0xFFFF,
        _ => {
            let db = i32::try_from(i.min(723)).unwrap_or(723) - 723;
            let factor = if db < -240 {
                16.0
            } else if db < -120 {
                4.0
            } else if db < -60 {
                2.0
            } else {
                1.0
            };
            (127.0 * 10f64.powf(f64::from(db) / 200.0) * factor).round().min(127.0) as u32
        }
    }
}

/// ARM9 or ARM7 BIOS call `num`.
pub fn swi(cpu: &mut Cpu, num: u8, at: u32) {
    let r = cpu.r;
    if cpu.is_arm7 {
        match num {
            0x07 | 0x1F => return halt(cpu, at), // Sleep, CustomHalt
            0x08 => return,                     // SoundBias: ramps the output bias; inaudible here
            0x1A..=0x1C => {
                cpu.r[0] = bios7_table(num, r[0]);
                return;
            }
            _ => {}
        }
    }
    match num {
        0x03 => {
            // WaitByLoop. A long wait can run past this CPU's slice: pause here so the other
            // CPU catches up before the code after the wait looks at what it did.
            cpu.bus.now += u64::from(r[0]) * 4;
            if cpu.arm7.is_some() {
                cpu.sync_arm7(); // the ARM9 lets the ARM7 catch up before it looks
            } else if cpu.bus.now >= cpu.limit {
                cpu.pause();
            }
        }
        0x04 => intr_wait(cpu, r[0] != 0, r[1], at),
        0x05 => intr_wait(cpu, true, 1, at),
        0x06 => halt(cpu, at),
        0x09 => {
            let (num, den) = (r[0] as i32, r[1] as i32);
            if den == 0 {
                cpu.stop(format!("BIOS divide by zero at {at:#010x}"));
                return;
            }
            let q = num.wrapping_div(den);
            cpu.r[0] = q as u32;
            cpu.r[1] = num.wrapping_rem(den) as u32;
            cpu.r[3] = q.unsigned_abs();
        }
        0x0B | 0x0C => {
            // CpuSet / CpuFastSet: copy or fill.
            let (mut src, mut dst, cnt) = (r[0], r[1], r[2]);
            let fill = cnt & (1 << 24) != 0;
            let words = num == 0x0C || cnt & (1 << 26) != 0;
            let mut count = cnt & 0x1F_FFFF;
            if num == 0x0C {
                count = (count + 7) & !7;
            }
            for _ in 0..count {
                if words {
                    let v = cpu.bus.read32(src);
                    cpu.bus.write32(dst, v);
                    dst += 4;
                    if !fill {
                        src += 4;
                    }
                } else {
                    let v = cpu.bus.read16(src);
                    cpu.bus.write16(dst, v);
                    dst += 2;
                    if !fill {
                        src += 2;
                    }
                }
            }
            cpu.bus.now += u64::from(count);
        }
        0x0D => {
            let v = u64::from(r[0]);
            let mut x = (v as f64).sqrt() as u64;
            while x * x > v {
                x -= 1;
            }
            while (x + 1) * (x + 1) <= v {
                x += 1;
            }
            cpu.r[0] = x as u32;
        }
        0x0E => {
            let mut crc = r[0] as u16;
            for i in 0..r[2] {
                crc ^= u16::from(cpu.bus.read8(r[1] + i));
                for _ in 0..8 {
                    crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
                }
            }
            cpu.r[0] = u32::from(crc);
        }
        0x0F => cpu.r[0] = 0, // IsDebugger
        0x11 => lz77(cpu, r[0], r[1], false),
        0x12 => lz77(cpu, r[0], r[1], true),
        0x14 => rle(cpu, r[0], r[1], false),
        0x15 => rle(cpu, r[0], r[1], true),
        _ => {
            cpu.bus.note(format!("BIOS call {num:#04x}"));
        }
    }
}
