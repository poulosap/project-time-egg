//! The ARM7 side of the DS when its real code runs: its memory map, the I/O only it has, and
//! the hardware it drives: SPI devices (power management, the firmware chip, the touch-screen
//! controller), the clock chip and the cartridge's save chip.
//!
//! Written from the publicly documented hardware behaviour. The firmware chip's contents are
//! generated here (user settings and calibration only); no console firmware is used.

use crate::bus::{Bus, MAIN_SIZE, PAGE_SHIFT};

pub const WRAM7_SIZE: usize = 64 * 1024;
const FIRMWARE_SIZE: usize = 256 * 1024;
/// SPI and RTC interrupt bits in the ARM7's IF.
const IRQ_SPI: u32 = 1 << 23;

pub struct Hw7 {
    pub wram: Vec<u8>,
    spi_cnt: u16,
    spi_data: u8,
    spi_selected: Option<u8>,
    firmware: Firmware,
    touch: Touch,
    power: Power,
    rtc: Rtc,
    aux_cnt: u16,
    aux_data: u8,
    eeprom: Eeprom,
    pub sound: crate::sound::Spu,
}

impl Default for Hw7 {
    fn default() -> Self {
        Hw7 {
            wram: vec![0; WRAM7_SIZE],
            spi_cnt: 0,
            spi_data: 0,
            spi_selected: None,
            firmware: Firmware::new(),
            touch: Touch::default(),
            power: Power::default(),
            rtc: Rtc::default(),
            aux_cnt: 0,
            aux_data: 0,
            eeprom: Eeprom::default(),
            sound: crate::sound::Spu::default(),
        }
    }
}

// ---- memory ---------------------------------------------------------------------------------

/// The ARM7's shared-WRAM window and its own WRAM: (which buffer, offset). `None` = the
/// shared WRAM, `Some(())` = the ARM7's own.
pub(crate) fn wram_at(bus: &Bus, a: u32) -> (bool, usize) {
    if a < 0x0380_0000 {
        // WRAMCNT (the ARM9's register) decides how much of the shared 32 KB the ARM7 sees;
        // where it has none, its own WRAM shows through.
        match bus.other_io()[0x247] & 3 {
            1 => (false, (a & 0x3FFF) as usize),
            2 => (false, 0x4000 + (a & 0x3FFF) as usize),
            3 => (false, (a & 0x7FFF) as usize),
            _ => (true, a as usize & (WRAM7_SIZE - 1)),
        }
    } else {
        (true, a as usize & (WRAM7_SIZE - 1))
    }
}

pub fn read(bus: &mut Bus, a: u32, size: u32) -> u32 {
    let a = a & !(size - 1);
    // Aligned, and every buffer is a whole number of words, so the value never wraps: one
    // range check and a direct read (this sits under every ARM7 instruction fetch).
    let get = |buf: &[u8], o: usize| {
        let o = if o < buf.len() { o } else { o % buf.len() };
        match size {
            4 => u32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]),
            2 => u32::from(u16::from_le_bytes([buf[o], buf[o + 1]])),
            _ => u32::from(buf[o]),
        }
    };
    match a >> 24 {
        0x02 => get(&bus.main, a as usize & (MAIN_SIZE - 1)),
        0x03 => {
            let (own, o) = wram_at(bus, a);
            if own { get(&bus.hw7.wram, o) } else { get(&bus.wram, o) }
        }
        0x04 => {
            let w = bus.io_read32(a & !3);
            let v = w >> ((a & 3) * 8);
            if size == 4 { v } else { v & ((1 << (size * 8)) - 1) }
        }
        0x06 => (0..size).fold(0, |v, i| v | (u32::from(bus.gpu.read7(a + i)) << (8 * i))),
        0x08..=0x0A => u32::MAX >> (32 - size * 8),
        _ => 0, // the ARM7 BIOS isn't present: calls into it are handled in `hle`
    }
}

pub fn write(bus: &mut Bus, a: u32, v: u32, size: u32) {
    let a = a & !(size - 1);
    match a >> 24 {
        0x02 => {
            let o = a as usize & (MAIN_SIZE - 1);
            for i in 0..size as usize {
                bus.main[o + i] = (v >> (8 * i)) as u8;
            }
            bus.main_gen[o >> PAGE_SHIFT] += 1;
        }
        0x03 => {
            let (own, o) = wram_at(bus, a);
            let buf = if own { &mut bus.hw7.wram } else { &mut bus.wram };
            let len = buf.len();
            for i in 0..size as usize {
                buf[(o + i) % len] = (v >> (8 * i)) as u8;
            }
            // Count the write, for the recompiled ARM7 code's checks (see `runtime::lookup`).
            let gens = if own { &mut bus.wram7_gen } else { &mut bus.wram_gen };
            gens[(o % len) >> PAGE_SHIFT] += 1;
        }
        0x04 => bus.io_write(a, v, size),
        0x06 => {
            for i in 0..size {
                bus.gpu.write7(a + i, (v >> (8 * i)) as u8);
            }
        }
        _ => {}
    }
}

// ---- I/O --------------------------------------------------------------------------------------

/// ARM7-only registers; `None` lets the shared handling take the read.
pub fn io_read(bus: &mut Bus, a: u32) -> Option<u32> {
    Some(match a {
        0x0400_0134 => {
            // RCNT, then EXTKEYIN: X, Y, debug, pen (0 = touching), hinge (0 = open).
            let pen_up = u32::from(bus.arm7.touch.is_none());
            let ext = (u32::from(bus.keys >> 10) & 3) | (1 << 3) | (1 << 2) | (1 << 4) | (1 << 5) | (pen_up << 6);
            0x8000 | (ext << 16)
        }
        0x0400_0138 => u32::from(bus.hw7.rtc.read()),
        0x0400_01C0 => u32::from(bus.hw7.spi_cnt & !0x80) | (u32::from(bus.hw7.spi_data) << 16),
        0x0400_01A0 => u32::from(bus.hw7.aux_cnt & !0x80) | (u32::from(bus.hw7.aux_data) << 16),
        0x0400_0204 => u32::from(u16::from_le_bytes([bus.other_io()[0x204], bus.other_io()[0x205]])),
        0x0400_0240 => {
            // VRAMSTAT: banks C and D given to the ARM7; WRAMSTAT: the shared WRAM split.
            let io9 = bus.other_io();
            let c = u32::from(io9[0x242] & 0x87 == 0x82);
            let d = u32::from(io9[0x243] & 0x87 == 0x82);
            c | (d << 1) | (u32::from(io9[0x247] & 3) << 8)
        }
        0x0400_0400..=0x0400_051C => {
            sound_catch_up(bus);
            bus.hw7.sound.read_reg(&bus.io, a)
        }
        0x0480_0000..=0x048F_FFFF => 0, // wireless hardware: not emulated, reads as idle
        _ => return None,
    })
}

/// ARM7-only registers; `false` lets the shared handling take the write.
pub fn io_write(bus: &mut Bus, a: u32, v: u32, size: u32) -> bool {
    let word = a & !3;
    // Byte lanes of this write: (address, byte).
    let bytes: Vec<(u32, u8)> = (0..size).map(|i| (a + i, (v >> (8 * i)) as u8)).collect();
    match word {
        0x0400_0134 => {}
        0x0400_0138 => {
            if let Some(&(_, b)) = bytes.iter().find(|(x, _)| *x == 0x0400_0138) {
                let now = bus.now;
                bus.hw7.rtc.write(b, now);
            }
        }
        0x0400_01C0 => {
            for (x, b) in bytes {
                match x {
                    0x0400_01C0 => bus.hw7.spi_cnt = (bus.hw7.spi_cnt & 0xFF00) | u16::from(b),
                    0x0400_01C1 => bus.hw7.spi_cnt = (bus.hw7.spi_cnt & 0x00FF) | (u16::from(b) << 8),
                    0x0400_01C2 => spi_transfer(bus, b),
                    _ => {}
                }
            }
        }
        0x0400_01A0 => {
            for (x, b) in bytes {
                match x {
                    0x0400_01A0 => bus.hw7.aux_cnt = (bus.hw7.aux_cnt & 0xFF00) | u16::from(b),
                    0x0400_01A1 => bus.hw7.aux_cnt = (bus.hw7.aux_cnt & 0x00FF) | (u16::from(b) << 8),
                    0x0400_01A2 => aux_transfer(bus, b),
                    _ => {}
                }
            }
        }
        0x0400_0300 => {
            for (x, b) in bytes {
                match x {
                    0x0400_0300 => bus.io[0x300] = b & 1,
                    // HALTCNT: 0x80 halts until an interrupt, 0xC0 sleeps (treated as a halt).
                    0x0400_0301 if b & 0x80 != 0 => bus.halt_request = true,
                    _ => {}
                }
            }
        }
        0x0400_0240..=0x0400_0248 => {} // read-only on the ARM7
        0x0400_0400..=0x0400_051C => {
            sound_catch_up(bus);
            for (x, b) in &bytes {
                bus.io[(*x & 0x1FFF) as usize] = *b;
            }
            let (io, main) = (&bus.io, &bus.main);
            bus.hw7.sound.written(io, main, a, size);
        }
        0x0480_0000..=0x048F_FFFF => {}
        _ => return false,
    }
    true
}

/// Bring the ARM7's own hardware up to its clock.
pub fn advance(bus: &mut Bus) {
    sound_catch_up(bus);
}

fn sound_catch_up(bus: &mut Bus) {
    let now = bus.now;
    let (sound, main) = (&mut bus.hw7.sound, &bus.main);
    sound.catch_up_with(now, main);
}

// ---- SPI: power management, firmware, touch screen --------------------------------------------

fn spi_transfer(bus: &mut Bus, byte: u8) {
    let hw = &mut bus.hw7;
    if hw.spi_cnt & 0x8000 == 0 {
        return;
    }
    let device = ((hw.spi_cnt >> 8) & 3) as u8;
    if hw.spi_selected != Some(device) {
        // A new transfer: the device starts from its first byte.
        hw.spi_selected = Some(device);
        match device {
            0 => hw.power.begin(),
            1 => hw.firmware.begin(),
            _ => hw.touch.begin(),
        }
    }
    let touch = bus.arm7.touch;
    let hw = &mut bus.hw7;
    hw.spi_data = match device {
        0 => hw.power.transfer(byte),
        1 => hw.firmware.transfer(byte),
        2 => hw.touch.transfer(byte, touch),
        _ => 0,
    };
    // Without "hold", chip select drops after this byte.
    if hw.spi_cnt & (1 << 11) == 0 {
        hw.spi_selected = None;
    }
    if hw.spi_cnt & (1 << 14) != 0 {
        bus.raise(IRQ_SPI);
    }
}

#[derive(Default)]
struct Power {
    index: Option<u8>,
    regs: [u8; 8],
}

impl Power {
    fn begin(&mut self) {
        self.index = None;
    }
    fn transfer(&mut self, b: u8) -> u8 {
        match self.index {
            None => {
                self.index = Some(b);
                0
            }
            Some(i) if i & 0x80 != 0 => self.regs[usize::from(i & 7)],
            Some(i) => {
                self.regs[usize::from(i & 7)] = b;
                0
            }
        }
    }
}

struct Firmware {
    data: Vec<u8>,
    cmd: Option<u8>,
    addr: u32,
    addr_left: u8,
    dummy: bool,
    id_index: usize,
}

fn crc16(init: u16, data: &[u8]) -> u16 {
    let mut crc = init;
    for &b in data {
        crc ^= u16::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
        }
    }
    crc
}

impl Firmware {
    /// A 256 KB chip: header, and two copies of the user settings with valid checksums.
    fn new() -> Firmware {
        let mut data = vec![0xFF; FIRMWARE_SIZE];
        data[..0x200].fill(0);
        // Where the user settings live (in 8-byte units), and the console type (DS).
        data[0x20..0x22].copy_from_slice(&((0x3FE00u32 / 8) as u16).to_le_bytes());
        data[0x1D] = 0xFF;
        let settings = crate::runtime::user_settings();
        for (copy, base) in [0x3FE00usize, 0x3FF00].into_iter().enumerate() {
            data[base..base + 0x100].fill(0);
            data[base..base + settings.len()].copy_from_slice(&settings);
            data[base + 0x70..base + 0x72].copy_from_slice(&(copy as u16).to_le_bytes());
            let crc = crc16(0xFFFF, &data[base..base + 0x70]);
            data[base + 0x72..base + 0x74].copy_from_slice(&crc.to_le_bytes());
        }
        Firmware { data, cmd: None, addr: 0, addr_left: 0, dummy: false, id_index: 0 }
    }
    fn begin(&mut self) {
        self.cmd = None;
    }
    fn transfer(&mut self, b: u8) -> u8 {
        let Some(cmd) = self.cmd else {
            self.cmd = Some(b);
            self.addr = 0;
            self.addr_left = 3;
            self.dummy = b == 0x0B;
            self.id_index = 0;
            return 0;
        };
        match cmd {
            0x03 | 0x0B => {
                if self.addr_left > 0 {
                    self.addr = (self.addr << 8) | u32::from(b);
                    self.addr_left -= 1;
                    return 0;
                }
                if std::mem::take(&mut self.dummy) {
                    return 0;
                }
                let v = self.data[self.addr as usize % FIRMWARE_SIZE];
                self.addr = self.addr.wrapping_add(1);
                v
            }
            0x05 => 0x00, // status: ready, not write-enabled
            0x9F => {
                let id = [0x20, 0x40, 0x12];
                let v = id[self.id_index.min(2)];
                self.id_index += 1;
                v
            }
            _ => 0, // writes to the firmware chip are ignored
        }
    }
}

#[derive(Default)]
struct Touch {
    out: u16,
}

impl Touch {
    fn begin(&mut self) {}
    /// A control byte (bit 7) starts a conversion; the 12-bit result comes back over the next
    /// two bytes, high bits first, after one leading zero bit.
    fn transfer(&mut self, b: u8, touch: Option<(u8, u8)>) -> u8 {
        let reply = (self.out >> 8) as u8;
        self.out <<= 8;
        if b & 0x80 != 0 {
            let raw = |p: u8, p1: i32, p2: i32, r1: i32, r2: i32| (r1 + (i32::from(p) - p1) * (r2 - r1) / (p2 - p1)).clamp(0, 0xFFF) as u16;
            let value = match ((b >> 4) & 7, touch) {
                (5, Some((x, _))) => raw(x, 0x20, 0xE0, 0x2DF, 0xD3B),
                (1, Some((_, y))) => raw(y, 0x20, 0xA0, 0x32C, 0xCE7),
                (3, Some(_)) => 0x200,
                (4, Some(_)) => 0x900,
                (5, None) | (3, None) => 0,
                (1, None) | (4, None) => 0xFFF,
                (0 | 7, _) => 0x320, // temperature
                (2, _) => 0xC00,     // battery
                _ => 0x800,          // microphone: silence
            };
            self.out = value << 3;
        }
        reply
    }
}

// ---- the clock chip (serial, on 0x04000138) -------------------------------------------------

#[derive(Default)]
struct Rtc {
    reg: u8,
    cmd: u8,
    cmd_bits: u8,
    /// Bytes being read out, and position (bit) in them.
    out: Vec<u8>,
    out_bit: usize,
    /// Bytes being written in.
    inp: Vec<u8>,
    in_bit: usize,
    data_out: u8,
    status1: u8,
    status2: u8,
}

impl Rtc {
    fn read(&self) -> u8 {
        // When the CPU reads the data line, it sees what the chip drives.
        if self.reg & 0x10 == 0 { (self.reg & !1) | self.data_out } else { self.reg }
    }

    fn write(&mut self, v: u8, now: u64) {
        let old = self.reg;
        self.reg = v;
        let (cs, sck, data) = (v & 4 != 0, v & 2 != 0, v & 1);
        if cs && old & 4 == 0 {
            self.cmd_bits = 0;
            self.cmd = 0;
            self.out.clear();
            self.inp.clear();
            self.out_bit = 0;
            self.in_bit = 0;
        }
        if !cs {
            return;
        }
        // Bits move on the rising edge of the clock.
        if !(sck && old & 2 == 0) {
            return;
        }
        if self.cmd_bits < 8 {
            self.cmd = (self.cmd << 1) | data;
            self.cmd_bits += 1;
            if self.cmd_bits == 8 {
                // The command's fixed code 0110 may arrive in either bit order.
                if self.cmd >> 4 != 6 {
                    self.cmd = self.cmd.reverse_bits();
                }
                if self.cmd & 1 != 0 {
                    self.out = self.register_bytes(now);
                }
            }
            return;
        }
        if self.cmd & 1 != 0 {
            let byte = self.out.get(self.out_bit / 8).copied().unwrap_or(0);
            self.data_out = (byte >> (self.out_bit % 8)) & 1;
            self.out_bit += 1;
        } else {
            if self.in_bit.is_multiple_of(8) {
                self.inp.push(0);
            }
            if let Some(last) = self.inp.last_mut() {
                *last |= data << (self.in_bit % 8);
            }
            self.in_bit += 1;
            if self.in_bit.is_multiple_of(8) {
                self.store();
            }
        }
    }

    fn register_bytes(&self, now: u64) -> Vec<u8> {
        let secs = 12 * 3600 + now / (crate::bus::TICKS_PER_FRAME * 60);
        let days = secs / 86_400;
        let bcd = |v: u64| (((v / 10) % 10) << 4 | (v % 10)) as u8;
        let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
        let hour = bcd(h) | if h >= 12 { 0x40 } else { 0 };
        match (self.cmd >> 1) & 7 {
            0 => vec![self.status1 | 0x02], // 24-hour mode
            4 => vec![self.status2],
            2 => vec![bcd(26), bcd(1), bcd(1 + days % 31), ((4 + days) % 7) as u8, hour, bcd(m), bcd(s)],
            6 => vec![hour, bcd(m), bcd(s)],
            _ => vec![0; 3],
        }
    }

    fn store(&mut self) {
        let b = self.inp.last().copied().unwrap_or(0);
        match (self.cmd >> 1) & 7 {
            0 => self.status1 = b & 0x0E,
            4 => self.status2 = b,
            _ => {} // setting the clock or alarms isn't kept
        }
    }
}

// ---- the cartridge's save chip (SPI on 0x040001A0) ------------------------------------------

#[derive(Default)]
struct Eeprom {
    cmd: Option<u8>,
    addr: u32,
    addr_left: u8,
    write_enabled: bool,
}

fn aux_transfer(bus: &mut Bus, b: u8) {
    if bus.hw7.aux_cnt & (1 << 13) == 0 {
        return; // ROM mode, not the save chip
    }
    let save = &mut bus.arm7.save;
    if save.is_empty() {
        save.resize(64 * 1024, 0xFF);
    }
    let addr_bytes: u8 = if save.len() > 64 * 1024 { 3 } else { 2 };
    let e = &mut bus.hw7.eeprom;
    let reply = match e.cmd {
        None => {
            e.cmd = Some(b);
            e.addr = 0;
            e.addr_left = addr_bytes;
            match b {
                0x06 => e.write_enabled = true,
                0x04 => e.write_enabled = false,
                _ => {}
            }
            0xFF
        }
        Some(0x05) => u8::from(e.write_enabled) << 1, // status: write-enable latch
        Some(0x03) if e.addr_left > 0 => {
            e.addr = (e.addr << 8) | u32::from(b);
            e.addr_left -= 1;
            0xFF
        }
        Some(0x03) if save.is_empty() => 0xFF,
        Some(0x03) => {
            let v = save[e.addr as usize % save.len()];
            e.addr = e.addr.wrapping_add(1);
            v
        }
        Some(0x02 | 0x0A) if e.addr_left > 0 => {
            e.addr = (e.addr << 8) | u32::from(b);
            e.addr_left -= 1;
            0xFF
        }
        Some(0x02 | 0x0A) => {
            if e.write_enabled && !save.is_empty() {
                let len = save.len();
                save[e.addr as usize % len] = b;
                bus.arm7.save_dirty = true;
            }
            // Writes wrap within a 128-byte page.
            e.addr = (e.addr & !0x7F) | ((e.addr + 1) & 0x7F);
            0xFF
        }
        _ => 0xFF,
    };
    let e = &mut bus.hw7.eeprom;
    if bus.hw7.aux_cnt & (1 << 6) == 0 {
        // Chip select drops: a finished write clears the write-enable latch.
        if matches!(e.cmd, Some(0x02 | 0x0A)) && e.addr_left == 0 {
            e.write_enabled = false;
        }
        e.cmd = None;
    }
    bus.hw7.aux_data = reply;
    bus.now += 8;
}
