//! The ARM946E-S core: registers, modes, and the meaning of every instruction form in
//! [`crate::arm`]. Each `ex_*` method is used both by the interpreter and by recompiled code,
//! so both behave identically. Each returns `true` when it moved the program counter.
//!
//! Calls are nested: `bl` runs the callee through [`Cpu::call`] until it returns, which lets
//! recompiled functions call each other natively while any code without a valid translation
//! is interpreted in the same loop.

use crate::arm::*;
use crate::bus::Bus;
use crate::runtime::Runtime;

pub const MODE_USR: u32 = 0x10;
pub const MODE_FIQ: u32 = 0x11;
pub const MODE_IRQ: u32 = 0x12;
pub const MODE_SVC: u32 = 0x13;
pub const MODE_SYS: u32 = 0x1F;

/// Return address given to the BIOS-level interrupt handler; reaching it ends the handler.
pub const IRQ_RETURN: u32 = 0xFFFF_0F00;
/// Return address for the outermost call; never reached.
pub const TOP_RETURN: u32 = 0xFFFF_0E00;

fn bank(mode: u32) -> usize {
    match mode {
        MODE_FIQ => 1,
        MODE_IRQ => 2,
        MODE_SVC => 3,
        0x17 => 4,
        0x1B => 5,
        _ => 0,
    }
}

#[derive(Default, Debug, Clone)]
pub struct Stats {
    pub native_entries: u64,
    pub interp_insns: u64,
    pub irqs: u64,
    /// Interrupt returns that resumed somewhere else (thread switches).
    pub switches: u64,
    pub swis: std::collections::BTreeMap<u8, u64>,
    pub max_depth: u32,
    /// Real time spent running the ARM7 (its code, its hardware and the sound mixer).
    pub arm7_nanos: u64,
    pub arm7_syncs: u64,
}

/// Entries in the interpreter's decode cache (a power of two).
const DECODE_CACHE: usize = 8192;

#[derive(Clone, Copy)]
struct Decoded {
    /// Address | Thumb bit; `u32::MAX` (odd, never a real key for ARM) = empty.
    key: u32,
    raw: u32,
    thumb_next: bool,
    ins: Ins,
}

impl Decoded {
    const EMPTY: Decoded = Decoded { key: u32::MAX, raw: 0, thumb_next: false, ins: Ins { cond: 0, kind: crate::arm::Kind::Undef, len: 0 } };
}

pub struct Cpu {
    /// r0–r15, plus r16 which always reads 0 (see [`R_ZERO`]).
    pub r: [u32; 17],
    pub pc: u32,
    pub t: bool,
    pub n: bool,
    pub z: bool,
    pub c: bool,
    pub v: bool,
    pub q: bool,
    pub irq_off: bool,
    pub fiq_off: bool,
    pub mode: u32,
    banked: [[u32; 2]; 6],
    spsrs: [u32; 6],
    fiq_r8: [u32; 5],
    usr_r8: [u32; 5],
    pub cp15_control: u32,
    pub cp15_dtcm: u32,
    pub cp15_itcm: u32,
    pub bus: Bus,
    pub rt: Runtime,
    pub stopping: bool,
    /// Set when execution moved somewhere no enclosing call expects (a thread switch): every
    /// nested call returns, and the outermost loop carries on from the new PC.
    pub unwind: bool,
    /// The time limit was reached: execution is paused (unwound) and resumes from `pc`.
    pub paused: bool,
    pub stop_reason: String,
    /// Stop at the first event check at or after this tick.
    pub limit: u64,
    pub depth: u32,
    pub stats: Stats,
    pub trace_interp: Option<std::collections::HashMap<u32, u64>>,
    /// This is the ARM7 (ARMv4T, 33 MHz): two ticks per instruction, its own BIOS.
    pub is_arm7: bool,
    /// Decoded instructions for the interpreter, by address. Each entry keeps the raw bits it
    /// was decoded from and is used only when memory still holds exactly those bits, so code
    /// that changes is always decoded afresh.
    decoded: Vec<Decoded>,
    pub tick: u64,
    /// The ARM7, when its real code runs alongside this ARM9 (see `runtime::run_until`).
    pub arm7: Option<Box<Cpu>>,
    /// When the ARM7 next needs to catch up with this ARM9.
    pub next_sync: u64,
    /// Recording code the game creates at run time (see `harvest`).
    pub harvest: Option<Box<crate::harvest::Harvest>>,
    /// ARM7 only: block starts the interpreter ran, recorded while the build captures the
    /// ARM7's code (see `arm7code`).
    pub seen7: Option<Box<std::collections::BTreeSet<u32>>>,
    /// Where code last started, for diagnostic reports (see `diag`); `None`: not recorded.
    pub history: Option<Box<crate::history::History>>,
    /// Until this tick, an event check has nothing to do unless `bus.poke` is set.
    pub quiet_until: u64,
    /// The last pause happened while halted, waiting for an interrupt.
    pub asleep: bool,
}

impl Cpu {
    pub fn new(bus: Bus, rt: Runtime) -> Cpu {
        Cpu {
            r: [0; 17],
            pc: 0,
            t: false,
            n: false,
            z: false,
            c: false,
            v: false,
            q: false,
            irq_off: true,
            fiq_off: true,
            mode: MODE_SYS,
            banked: [[0; 2]; 6],
            spsrs: [0; 6],
            fiq_r8: [0; 5],
            usr_r8: [0; 5],
            cp15_control: 0x0000_2078,
            cp15_dtcm: 0,
            cp15_itcm: 0,
            bus,
            rt,
            stopping: false,
            unwind: false,
            paused: false,
            stop_reason: String::new(),
            limit: u64::MAX,
            depth: 0,
            stats: Stats::default(),
            trace_interp: None,
            is_arm7: false,
            decoded: vec![Decoded::EMPTY; DECODE_CACHE],
            tick: 1,
            arm7: None,
            next_sync: 0,
            harvest: None,
            seen7: None,
            history: None,
            quiet_until: 0,
            asleep: false,
        }
    }

    pub fn stop(&mut self, why: String) {
        if !self.stopping {
            self.stopping = true;
            self.stop_reason = why;
        }
    }

    // ---- status registers and modes -----------------------------------------------------------

    /// The banked registers and saved status registers, for diagnostic reports.
    pub fn banked_text(&self) -> String {
        let names = ["fiq", "svc", "abt", "irq", "und", "sys/usr"];
        let mut s = String::new();
        for (i, name) in names.iter().enumerate() {
            s.push_str(&format!("  {name:<7} r13={:08x} r14={:08x} spsr={:08x}\n", self.banked[i][0], self.banked[i][1], self.spsrs[i]));
        }
        s.push_str(&format!("  fiq r8-r12 {:08x?}, usr r8-r12 {:08x?}\n", self.fiq_r8, self.usr_r8));
        s
    }

    pub fn cpsr(&self) -> u32 {
        (u32::from(self.n) << 31)
            | (u32::from(self.z) << 30)
            | (u32::from(self.c) << 29)
            | (u32::from(self.v) << 28)
            | (u32::from(self.q) << 27)
            | (u32::from(self.irq_off) << 7)
            | (u32::from(self.fiq_off) << 6)
            | (u32::from(self.t) << 5)
            | self.mode
    }

    pub fn set_mode(&mut self, new: u32) {
        let new = new & 0x1F;
        let (old_b, new_b) = (bank(self.mode), bank(new));
        if old_b != new_b {
            self.banked[old_b] = [self.r[13], self.r[14]];
            if self.mode == MODE_FIQ {
                self.fiq_r8.copy_from_slice(&self.r[8..13]);
                self.r[8..13].copy_from_slice(&self.usr_r8);
            }
            if new == MODE_FIQ {
                self.usr_r8.copy_from_slice(&self.r[8..13]);
                self.r[8..13].copy_from_slice(&self.fiq_r8);
            }
            [self.r[13], self.r[14]] = self.banked[new_b];
        }
        self.mode = new;
    }

    pub fn set_cpsr(&mut self, v: u32) {
        self.bus.poke = true; // the interrupt-disable bit may change
        self.n = v & (1 << 31) != 0;
        self.z = v & (1 << 30) != 0;
        self.c = v & (1 << 29) != 0;
        self.v = v & (1 << 28) != 0;
        self.q = v & (1 << 27) != 0;
        self.irq_off = v & (1 << 7) != 0;
        self.fiq_off = v & (1 << 6) != 0;
        self.t = v & (1 << 5) != 0;
        self.set_mode(v & 0x1F);
    }

    pub fn spsr(&self) -> u32 {
        match bank(self.mode) {
            0 => self.cpsr(),
            b => self.spsrs[b],
        }
    }

    pub fn set_spsr(&mut self, v: u32) {
        let b = bank(self.mode);
        if b != 0 {
            self.spsrs[b] = v;
        }
    }

    /// Exception return: CPSR from SPSR.
    fn restore_cpsr(&mut self) {
        if bank(self.mode) != 0 {
            let s = self.spsr();
            self.set_cpsr(s);
        }
    }

    fn user_reg(&self, r: usize) -> u32 {
        if (13..15).contains(&r) && bank(self.mode) != 0 {
            self.banked[0][r - 13]
        } else if (8..13).contains(&r) && self.mode == MODE_FIQ {
            self.usr_r8[r - 8]
        } else {
            self.r[r]
        }
    }

    fn set_user_reg(&mut self, r: usize, v: u32) {
        if (13..15).contains(&r) && bank(self.mode) != 0 {
            self.banked[0][r - 13] = v;
        } else if (8..13).contains(&r) && self.mode == MODE_FIQ {
            self.usr_r8[r - 8] = v;
        } else {
            self.r[r] = v;
        }
    }

    // ---- helpers ------------------------------------------------------------------------------

    #[inline(always)]
    pub fn cond(&self, cond: u8) -> bool {
        match cond {
            0 => self.z,
            1 => !self.z,
            2 => self.c,
            3 => !self.c,
            4 => self.n,
            5 => !self.n,
            6 => self.v,
            7 => !self.v,
            8 => self.c && !self.z,
            9 => !self.c || self.z,
            10 => self.n == self.v,
            11 => self.n != self.v,
            12 => !self.z && self.n == self.v,
            13 => self.z || self.n != self.v,
            _ => true,
        }
    }

    /// Value of register `r` for the instruction at `at` (r15 reads as the instruction's
    /// address plus 8 in ARM state and plus 4 in Thumb state).
    #[inline(always)]
    pub fn reg(&self, r: u8, at: u32) -> u32 {
        if r == 15 { at.wrapping_add(if self.t { 4 } else { 8 }) } else { self.r[r as usize] }
    }

    /// Jump: set PC for the current state.
    #[inline(always)]
    fn jump(&mut self, target: u32) -> bool {
        self.pc = if self.t { target & !1 } else { target & !3 };
        true
    }

    /// Jump that may change state (BX semantics: bit 0 selects Thumb).
    #[inline(always)]
    fn jump_exchange(&mut self, target: u32) -> bool {
        self.t = target & 1 != 0;
        self.jump(target)
    }

    #[inline(always)]
    fn shift_imm(&self, v: u32, shift: ShiftOp, n: u8) -> (u32, bool) {
        let n = u32::from(n);
        match shift {
            ShiftOp::Lsl if n == 0 => (v, self.c),
            ShiftOp::Lsl => (v << n, (v >> (32 - n)) & 1 != 0),
            ShiftOp::Lsr if n >= 32 => (0, v >> 31 != 0),
            ShiftOp::Lsr => (v >> n, (v >> (n - 1)) & 1 != 0),
            ShiftOp::Asr if n >= 32 => (((v as i32) >> 31) as u32, v >> 31 != 0),
            ShiftOp::Asr => (((v as i32) >> n) as u32, (v >> (n - 1)) & 1 != 0),
            ShiftOp::Ror if n == 0 => (v, self.c),
            ShiftOp::Ror => (v.rotate_right(n), (v >> (n - 1)) & 1 != 0),
        }
    }

    fn shift_reg(&self, v: u32, shift: ShiftOp, amount: u32) -> (u32, bool) {
        if amount == 0 {
            return (v, self.c);
        }
        match shift {
            ShiftOp::Lsl if amount < 32 => (v << amount, (v >> (32 - amount)) & 1 != 0),
            ShiftOp::Lsl if amount == 32 => (0, v & 1 != 0),
            ShiftOp::Lsl => (0, false),
            ShiftOp::Lsr if amount < 32 => (v >> amount, (v >> (amount - 1)) & 1 != 0),
            ShiftOp::Lsr if amount == 32 => (0, v >> 31 != 0),
            ShiftOp::Lsr => (0, false),
            ShiftOp::Asr if amount < 32 => (((v as i32) >> amount) as u32, (v >> (amount - 1)) & 1 != 0),
            ShiftOp::Asr => (((v as i32) >> 31) as u32, v >> 31 != 0),
            ShiftOp::Ror => {
                let a = amount & 31;
                if a == 0 { (v, v >> 31 != 0) } else { (v.rotate_right(a), (v >> (a - 1)) & 1 != 0) }
            }
        }
    }

    #[inline(always)]
    fn operand(&self, op: &Operand, at: u32) -> (u32, bool) {
        match *op {
            Operand::Imm { value, carry } => (value, carry.unwrap_or(self.c)),
            Operand::Reg { rm, shift, amount } => self.shift_imm(self.reg(rm, at), shift, amount),
            Operand::RegShift { rm, shift, rs } => {
                let v = if rm == 15 { self.reg(15, at).wrapping_add(4) } else { self.r[rm as usize] };
                self.shift_reg(v, shift, self.r[rs as usize] & 0xFF)
            }
            Operand::Rrx { rm } => {
                let v = self.reg(rm, at);
                ((u32::from(self.c) << 31) | (v >> 1), v & 1 != 0)
            }
        }
    }

    /// `a + b + carry` with the ARM carry and overflow flags (subtraction is `a + !b + 1`).
    #[inline(always)]
    pub fn add_flags(a: u32, b: u32, carry: bool) -> (u32, bool, bool) {
        let r = u64::from(a) + u64::from(b) + u64::from(carry);
        let res = r as u32;
        (res, r >> 32 != 0, ((a ^ res) & (b ^ res)) >> 31 != 0)
    }

    // ---- instruction forms ------------------------------------------------------------------

    #[inline]
    pub fn ex_alu(&mut self, a: &AluIns, at: u32) -> bool {
        let (op2, shifter_c) = self.operand(&a.op2, at);
        let rn = if a.rn == 15 && matches!(a.op2, Operand::RegShift { .. }) {
            self.reg(15, at).wrapping_add(4)
        } else {
            self.reg(a.rn, at)
        };
        use AluOp::*;
        let (res, arith) = match a.op {
            And | Tst => (rn & op2, None),
            Eor | Teq => (rn ^ op2, None),
            Orr => (rn | op2, None),
            Bic => (rn & !op2, None),
            Mov => (op2, None),
            Mvn => (!op2, None),
            Sub | Cmp => {
                let (r, c, v) = Self::add_flags(rn, !op2, true);
                (r, Some((c, v)))
            }
            Rsb => {
                let (r, c, v) = Self::add_flags(op2, !rn, true);
                (r, Some((c, v)))
            }
            Add | Cmn => {
                let (r, c, v) = Self::add_flags(rn, op2, false);
                (r, Some((c, v)))
            }
            Adc => {
                let (r, c, v) = Self::add_flags(rn, op2, self.c);
                (r, Some((c, v)))
            }
            Sbc => {
                let (r, c, v) = Self::add_flags(rn, !op2, self.c);
                (r, Some((c, v)))
            }
            Rsc => {
                let (r, c, v) = Self::add_flags(op2, !rn, self.c);
                (r, Some((c, v)))
            }
        };
        if a.s {
            if a.rd == 15 && !a.op.is_test() {
                // An exception return outside the interrupt path: a thread context load.
                self.restore_cpsr();
                self.unwind = true;
            } else {
                self.n = res >> 31 != 0;
                self.z = res == 0;
                match arith {
                    Some((c, v)) => {
                        self.c = c;
                        self.v = v;
                    }
                    None => self.c = shifter_c,
                }
            }
        }
        if a.op.is_test() {
            return false;
        }
        if a.rd == 15 {
            return self.jump(res);
        }
        self.r[a.rd as usize] = res;
        false
    }

    #[inline]
    pub fn ex_mul(&mut self, m: &MulIns, _at: u32) -> bool {
        let mut res = self.r[m.rm as usize].wrapping_mul(self.r[m.rs as usize]);
        if m.acc {
            res = res.wrapping_add(self.r[m.rn as usize]);
        }
        if m.s {
            self.n = res >> 31 != 0;
            self.z = res == 0;
        }
        self.r[m.rd as usize] = res;
        false
    }

    pub fn ex_mul_long(&mut self, m: &MulLongIns, _at: u32) -> bool {
        let (a, b) = (self.r[m.rm as usize], self.r[m.rs as usize]);
        let mut res = if m.signed {
            (i64::from(a as i32) * i64::from(b as i32)) as u64
        } else {
            u64::from(a) * u64::from(b)
        };
        if m.acc {
            res = res.wrapping_add(u64::from(self.r[m.lo as usize]) | (u64::from(self.r[m.hi as usize]) << 32));
        }
        if m.s {
            self.n = res >> 63 != 0;
            self.z = res == 0;
        }
        self.r[m.lo as usize] = res as u32;
        self.r[m.hi as usize] = (res >> 32) as u32;
        false
    }

    pub fn ex_half_mul(&mut self, m: &HalfMulIns, _at: u32) -> bool {
        let half = |v: u32, top: bool| i32::from(if top { (v >> 16) as i16 } else { v as i16 });
        let (rm, rs) = (self.r[m.rm as usize], self.r[m.rs as usize]);
        match m.op {
            HalfMulOp::Smla | HalfMulOp::Smul => {
                let p = half(rm, m.x) * half(rs, m.y);
                let res = if m.op == HalfMulOp::Smla {
                    let (r, o) = p.overflowing_add(self.r[m.rn as usize] as i32);
                    self.q |= o;
                    r
                } else {
                    p
                };
                self.r[m.rd as usize] = res as u32;
            }
            HalfMulOp::Smlaw | HalfMulOp::Smulw => {
                let p = ((i64::from(rm as i32) * i64::from(half(rs, m.y))) >> 16) as i32;
                let res = if m.op == HalfMulOp::Smlaw {
                    let (r, o) = p.overflowing_add(self.r[m.rn as usize] as i32);
                    self.q |= o;
                    r
                } else {
                    p
                };
                self.r[m.rd as usize] = res as u32;
            }
            HalfMulOp::Smlal => {
                let p = i64::from(half(rm, m.x) * half(rs, m.y));
                let acc = (u64::from(self.r[m.rn as usize]) | (u64::from(self.r[m.rd as usize]) << 32)) as i64;
                let res = acc.wrapping_add(p) as u64;
                self.r[m.rn as usize] = res as u32;
                self.r[m.rd as usize] = (res >> 32) as u32;
            }
        }
        false
    }

    pub fn ex_q(&mut self, m: &QIns, _at: u32) -> bool {
        let sat = |v: i64, q: &mut bool| -> i32 {
            if v > i64::from(i32::MAX) {
                *q = true;
                i32::MAX
            } else if v < i64::from(i32::MIN) {
                *q = true;
                i32::MIN
            } else {
                v as i32
            }
        };
        let rm = i64::from(self.r[m.rm as usize] as i32);
        let mut rn = i64::from(self.r[m.rn as usize] as i32);
        let mut q = self.q;
        if matches!(m.op, QOp::Qdadd | QOp::Qdsub) {
            rn = i64::from(sat(rn * 2, &mut q));
        }
        let res = match m.op {
            QOp::Qadd | QOp::Qdadd => sat(rm + rn, &mut q),
            QOp::Qsub | QOp::Qdsub => sat(rm - rn, &mut q),
        };
        self.q = q;
        self.r[m.rd as usize] = res as u32;
        false
    }

    pub fn ex_clz(&mut self, m: &ClzIns, _at: u32) -> bool {
        self.r[m.rd as usize] = self.r[m.rm as usize].leading_zeros();
        false
    }

    pub fn ex_mrs(&mut self, m: &MrsIns, _at: u32) -> bool {
        self.r[m.rd as usize] = if m.spsr { self.spsr() } else { self.cpsr() };
        false
    }

    pub fn ex_msr(&mut self, m: &MsrIns, at: u32) -> bool {
        let (v, _) = self.operand(&m.src, at);
        let mut mask = 0u32;
        for (bit, bytes) in [(0, 0x0000_00FF), (1, 0x0000_FF00), (2, 0x00FF_0000), (3, 0xFF00_0000)] {
            if m.mask & (1 << bit) != 0 {
                mask |= bytes;
            }
        }
        if m.spsr {
            let s = self.spsr();
            self.set_spsr((s & !mask) | (v & mask));
        } else {
            if self.mode == MODE_USR {
                mask &= 0xFF00_0000;
            }
            mask &= !(1 << 5); // the T bit isn't changed by MSR
            let c = self.cpsr();
            self.set_cpsr((c & !mask) | (v & mask));
        }
        false
    }

    #[inline(always)]
    fn load_word(&mut self, a: u32) -> u32 {
        self.bus.read32(a).rotate_right((a & 3) * 8)
    }

    #[inline]
    pub fn ex_mem(&mut self, m: &MemIns, at: u32) -> bool {
        let base = self.reg(m.rn, at);
        let off = match m.off {
            Offset::OffImm(v) => v,
            Offset::OffReg { rm, shift, amount } => self.shift_imm(self.reg(rm, at), shift, amount).0,
            Offset::OffRrx { rm } => (u32::from(self.c) << 31) | (self.reg(rm, at) >> 1),
        };
        let moved = if m.up { base.wrapping_add(off) } else { base.wrapping_sub(off) };
        let addr = if m.pre { moved } else { base };
        if m.wback && m.rn != 15 {
            self.r[m.rn as usize] = moved;
        }
        if m.load {
            let v = match m.size {
                MemSize::Word => self.load_word(addr),
                MemSize::Byte => u32::from(self.bus.read8(addr)),
                MemSize::Half => u32::from(self.bus.read16(addr)),
                MemSize::SByte => self.bus.read8(addr) as i8 as i32 as u32,
                MemSize::SHalf => self.bus.read16(addr) as i16 as i32 as u32,
                MemSize::Dword => {
                    let lo = self.bus.read32(addr);
                    let hi = self.bus.read32(addr.wrapping_add(4));
                    self.r[(m.rd | 1) as usize] = hi;
                    lo
                }
            };
            if m.rd == 15 {
                return self.jump_exchange(v);
            }
            self.r[m.rd as usize] = v;
        } else {
            let v = if m.rd == 15 { at.wrapping_add(12) } else { self.r[m.rd as usize] };
            match m.size {
                MemSize::Word => self.bus.write32(addr, v),
                MemSize::Byte => self.bus.write8(addr, v as u8),
                MemSize::Half | MemSize::SHalf | MemSize::SByte => self.bus.write16(addr, v as u16),
                MemSize::Dword => {
                    self.bus.write32(addr, v);
                    let hi = self.r[(m.rd | 1) as usize];
                    self.bus.write32(addr.wrapping_add(4), hi);
                }
            }
            if self.bus.halt_request {
                // The ARM7 wrote HALTCNT: wait for an interrupt, then carry on after this store.
                self.bus.halt_request = false;
                self.pc = at.wrapping_add(if self.t { 2 } else { 4 });
                crate::hle::halt(self, at);
                return self.stopping || self.unwind;
            }
        }
        false
    }

    pub fn ex_block(&mut self, b: &BlockIns, at: u32) -> bool {
        let count = b.list.count_ones();
        let base = self.reg(b.rn, at);
        let bytes = count * 4;
        let mut addr = match (b.up, b.pre) {
            (true, false) => base,
            (true, true) => base.wrapping_add(4),
            (false, false) => base.wrapping_sub(bytes).wrapping_add(4),
            (false, true) => base.wrapping_sub(bytes),
        };
        let new_base = if b.up { base.wrapping_add(bytes) } else { base.wrapping_sub(bytes) };
        let user = b.user && !(b.load && b.list & 0x8000 != 0);
        if b.load {
            if b.wback {
                self.r[b.rn as usize] = new_base;
            }
            let mut jumped = false;
            for i in 0..16usize {
                if b.list & (1 << i) == 0 {
                    continue;
                }
                let v = self.bus.read32(addr);
                addr = addr.wrapping_add(4);
                if i == 15 {
                    if b.user {
                        self.restore_cpsr();
                        self.unwind = true;
                        jumped = self.jump(v);
                    } else {
                        jumped = self.jump_exchange(v);
                    }
                } else if user {
                    self.set_user_reg(i, v);
                } else {
                    self.r[i] = v;
                }
            }
            jumped
        } else {
            for i in 0..16usize {
                if b.list & (1 << i) == 0 {
                    continue;
                }
                let v = if i == 15 {
                    at.wrapping_add(12)
                } else if user {
                    self.user_reg(i)
                } else {
                    self.r[i]
                };
                self.bus.write32(addr, v);
                addr = addr.wrapping_add(4);
            }
            if b.wback {
                self.r[b.rn as usize] = new_base;
            }
            false
        }
    }

    pub fn ex_swp(&mut self, s: &SwpIns, _at: u32) -> bool {
        let addr = self.r[s.rn as usize];
        let new = self.r[s.rm as usize];
        let old = if s.byte {
            let o = u32::from(self.bus.read8(addr));
            self.bus.write8(addr, new as u8);
            o
        } else {
            let o = self.load_word(addr);
            self.bus.write32(addr, new);
            o
        };
        self.r[s.rd as usize] = old;
        false
    }

    /// `b`, `bl`, `blx #imm`. A taken backward branch is an event check point; a call runs
    /// the callee to completion and then continues (so it returns `false`).
    #[inline]
    pub fn ex_branch(&mut self, b: &BranchIns, at: u32) -> bool {
        if b.link {
            self.r[14] = b.ret;
            if b.exchange {
                self.t = !self.t;
            }
            self.jump(b.target);
            self.call(b.ret);
            return self.stopping || self.unwind;
        }
        self.jump(b.target);
        if b.target <= at {
            self.events();
        }
        true
    }

    pub fn ex_bx(&mut self, b: &BxIns, at: u32) -> bool {
        let target = self.reg(b.rm, at);
        if b.link {
            self.r[14] = if self.t { b.ret } else { b.ret & !1 };
            self.jump_exchange(target);
            let ret = self.r[14];
            self.call(ret);
            return self.stopping || self.unwind;
        }
        self.jump_exchange(target)
    }

    pub fn ex_swi(&mut self, s: &SwiIns, at: u32) -> bool {
        *self.stats.swis.entry(s.num).or_default() += 1;
        // Recompiled code doesn't keep `pc` current inside a block, and an interrupt taken
        // while the BIOS waits must return after this instruction.
        self.pc = at.wrapping_add(if self.t { 2 } else { 4 });
        crate::hle::swi(self, s.num, at);
        self.stopping || self.unwind
    }

    pub fn ex_cp(&mut self, c: &CpIns, at: u32) -> bool {
        let reg = (c.crn, c.crm, c.opc2);
        if c.load {
            let v = match reg {
                (0, 0, 0) => 0x4105_9461,
                (0, 0, 1) => 0x0F0D_2112,
                (1, 0, 0) => self.cp15_control,
                (9, 1, 0) => self.cp15_dtcm,
                (9, 1, 1) => self.cp15_itcm,
                _ => 0,
            };
            if c.rd != 15 {
                self.r[c.rd as usize] = v;
            }
        } else {
            let v = self.r[c.rd as usize];
            match reg {
                (1, 0, 0) => {
                    self.cp15_control = v;
                    self.update_tcm();
                }
                (9, 1, 0) => {
                    self.cp15_dtcm = v;
                    self.update_tcm();
                }
                (9, 1, 1) => self.cp15_itcm = v,
                (7, 0, 4) | (7, 8, 2) => {
                    // Wait for an interrupt; it returns to the next instruction, and may switch
                    // threads, in which case the caller must stop running this one.
                    self.pc = at.wrapping_add(4);
                    crate::hle::halt(self, at);
                    return self.stopping || self.unwind;
                }
                _ => {}
            }
        }
        false
    }

    fn update_tcm(&mut self) {
        self.bus.dtcm_base = self.cp15_dtcm & 0xFFFF_F000;
        self.bus.dtcm_enabled = self.cp15_control & (1 << 16) != 0;
    }

    pub fn ex_undef(&mut self, at: u32) -> bool {
        let state = if self.t { "Thumb" } else { "ARM" };
        self.stop(format!("undefined {state} instruction at {at:#010x}"));
        true
    }

    /// Execute any instruction (the interpreter's path; recompiled code calls the `ex_*`
    /// method for the instruction's form directly).
    pub fn exec(&mut self, ins: &Ins, at: u32) -> bool {
        self.bus.now += self.tick;
        if ins.cond != AL && !self.cond(ins.cond) {
            return false;
        }
        match &ins.kind {
            Kind::Alu(a) => self.ex_alu(a, at),
            Kind::Mul(m) => self.ex_mul(m, at),
            Kind::MulLong(m) => self.ex_mul_long(m, at),
            Kind::HalfMul(m) => self.ex_half_mul(m, at),
            Kind::Q(m) => self.ex_q(m, at),
            Kind::Clz(m) => self.ex_clz(m, at),
            Kind::Mrs(m) => self.ex_mrs(m, at),
            Kind::Msr(m) => self.ex_msr(m, at),
            Kind::Mem(m) => self.ex_mem(m, at),
            Kind::Block(b) => self.ex_block(b, at),
            Kind::Swp(s) => self.ex_swp(s, at),
            Kind::Branch(b) => self.ex_branch(b, at),
            Kind::Bx(b) => self.ex_bx(b, at),
            Kind::Swi(s) => self.ex_swi(s, at),
            Kind::Cp(c) => self.ex_cp(c, at),
            Kind::Nop => false,
            Kind::Undef => self.ex_undef(at),
        }
    }

    pub fn fetch(&mut self, at: u32) -> Ins {
        let (raw, next) = if self.t {
            let h = self.bus.read16(at);
            let next = if h >> 11 == 30 { Some(self.bus.read16(at.wrapping_add(2))) } else { None };
            (u32::from(h) | next.map_or(0, |n| u32::from(n) << 16), next)
        } else {
            (self.bus.read32(at), None)
        };
        let key = at | u32::from(self.t);
        let slot = &mut self.decoded[(at as usize >> 1) & (DECODE_CACHE - 1)];
        if slot.key == key && slot.raw == raw && slot.thumb_next == next.is_some() {
            return slot.ins;
        }
        let ins = if self.t { decode_thumb(raw as u16, next, at) } else { decode_arm(raw, at) };
        *slot = Decoded { key, raw, thumb_next: next.is_some(), ins };
        ins
    }

    /// Interpret from `self.pc` until control leaves the straight line.
    pub fn interp_block(&mut self) {
        if let Some(seen) = self.seen7.as_mut() {
            seen.insert(self.pc | u32::from(self.t));
        }
        if let Some(h) = self.history.as_mut() {
            h.push(self.pc, self.t, false);
        }
        if !self.is_arm7
            && self.pc >> 24 <= 1
            && let Some(h) = self.harvest.as_mut()
        {
            let writes = self.bus.itcm_gen.iter().map(|&g| u64::from(g)).sum();
            h.note(self.pc | u32::from(self.t), &self.bus.itcm, writes);
        }
        loop {
            let at = self.pc;
            if let Some(h) = self.trace_interp.as_mut() {
                *h.entry(at).or_default() += 1;
            }
            let ins = self.fetch(at);
            self.stats.interp_insns += 1;
            if self.exec(&ins, at) || self.stopping || self.unwind {
                return;
            }
            self.pc = at.wrapping_add(u32::from(ins.len));
        }
    }

    /// Run until control comes back to `ret` (bit 0 = Thumb): one call from the caller's view.
    pub fn call(&mut self, ret: u32) {
        let (ret_pc, ret_t) = (ret & !1, ret & 1 != 0);
        self.depth += 1;
        self.stats.max_depth = self.stats.max_depth.max(self.depth);
        if self.depth > 4000 {
            self.stop(format!("calls nested more than 4000 deep (at {:#010x})", self.pc));
        }
        self.events();
        while !self.stopping && !self.unwind && !(self.pc == ret_pc && self.t == ret_t) {
            if self.pc == IRQ_RETURN {
                // A handler that was unwound (by a pause or thread switch) has finished:
                // do the BIOS's half of the return here.
                self.irq_epilogue();
                continue;
            }
            if self.pc == TOP_RETURN {
                self.stop(format!("returned to {:#010x} out of order", self.pc));
                break;
            }
            match crate::runtime::lookup(self) {
                Some(f) => {
                    self.stats.native_entries += 1;
                    if let Some(h) = self.history.as_mut() {
                        h.push(self.pc, self.t, true);
                    }
                    f(self);
                }
                None => self.interp_block(),
            }
        }
        self.depth -= 1;
    }

    /// Event check point: catch up on hardware time and take a pending interrupt.
    /// Called at every call and taken backward branch, so it must be cheap: until the next
    /// hardware event is due, and unless something may have made an interrupt pending, there
    /// is nothing to do.
    #[inline]
    pub fn events(&mut self) {
        if self.bus.now < self.quiet_until && !self.bus.poke {
            return;
        }
        self.events_slow();
    }

    #[inline(never)]
    fn events_slow(&mut self) {
        // Cleared first, so anything that pokes during the work below is seen next time.
        self.bus.poke = false;
        if self.arm7.is_some() && (self.bus.now >= self.next_sync || self.bus.wake_other) {
            self.sync_arm7();
        }
        if self.bus.now >= self.limit {
            self.quiet_until = 0;
            self.pause();
            return;
        }
        self.bus.advance();
        if self.irq_ready() {
            self.take_irq();
        }
        let mut until = self.limit.min(self.bus.next_event());
        if self.arm7.is_some() {
            until = until.min(self.next_sync);
        }
        self.quiet_until = until;
    }

    /// Run the ARM7 up to this ARM9's time, on the same bus, without leaving the ARM9's code:
    /// its native call stack stays as it is. Then decide when it next needs to catch up: after
    /// a slice, or if it is asleep, when its next timer is due (or sooner, if this CPU wakes it).
    pub fn sync_arm7(&mut self) {
        let Some(mut a7) = self.arm7.take() else { return };
        let started = std::time::Instant::now();
        let target = self.bus.now;
        std::mem::swap(&mut self.bus, &mut a7.bus);
        a7.bus.switch_side();
        a7.asleep = false;
        crate::runtime::run_one(&mut a7, target);
        let sleeps_until = (a7.asleep && a7.bus.irq_lines() == 0).then(|| a7.bus.next_timer_event());
        a7.bus.switch_side();
        std::mem::swap(&mut self.bus, &mut a7.bus);
        if a7.stopping {
            self.stop(format!("ARM7: {}", a7.stop_reason));
        }
        self.arm7 = Some(a7);
        self.stats.arm7_nanos += started.elapsed().as_nanos() as u64;
        self.stats.arm7_syncs += 1;
        let slice = target + crate::runtime::SLICE;
        self.next_sync = sleeps_until.map_or(slice, |t| t.max(slice));
        self.bus.wake_other = false;
    }

    /// Stop at the time limit in a way that can resume exactly where it left off.
    pub fn pause(&mut self) {
        self.paused = true;
        self.unwind = true;
    }

    pub fn irq_ready(&self) -> bool {
        !self.irq_off && self.bus.io32(0x0400_0208) & 1 != 0 && self.bus.irq_lines() != 0
    }

    /// Enter the interrupt handler the way the ARM9 BIOS does, run it, and return.
    pub fn take_irq(&mut self) {
        self.stats.irqs += 1;
        let saved_pc = self.pc;
        let cpsr = self.cpsr();
        let saved_sp = self.r[13];
        self.set_mode(MODE_IRQ);
        self.set_spsr(cpsr);
        self.irq_off = true;
        self.t = false;
        self.r[14] = saved_pc.wrapping_add(4);
        // The BIOS saves r0-r3, r12 and lr on the IRQ stack before calling the handler.
        let sp = self.r[13].wrapping_sub(24);
        for (i, v) in [self.r[0], self.r[1], self.r[2], self.r[3], self.r[12], self.r[14]].into_iter().enumerate() {
            self.bus.write32(sp + 4 * i as u32, v);
        }
        self.r[13] = sp;
        // The BIOS finds the game's handler just below the end of DTCM (ARM9) or of the
        // ARM7's WRAM, and passes that area's end in r0.
        let area_end = if self.is_arm7 { 0x0400_0000 } else { (self.cp15_dtcm & 0xFFFF_F000).wrapping_add(0x4000) };
        self.r[0] = area_end;
        let handler = self.bus.read32(if self.is_arm7 { 0x0380_FFFC } else { area_end.wrapping_sub(4) });
        self.r[14] = IRQ_RETURN;
        self.jump_exchange(handler);
        self.call(IRQ_RETURN);
        if self.stopping || self.unwind {
            return; // the handler loaded another context itself
        }
        self.irq_epilogue();
        if self.pc != saved_pc || self.cpsr() != cpsr || self.r[13] != saved_sp {
            self.stats.switches += 1;
            self.unwind = true;
        }
    }

    /// The BIOS's return from an interrupt: `ldmfd sp!, {r0-r3, r12, lr}; subs pc, lr, #4`.
    /// The handler may have rewritten that frame and SPSR to switch threads, so they are read
    /// back as stored.
    pub fn irq_epilogue(&mut self) {
        let sp = self.r[13];
        for (i, reg) in [0usize, 1, 2, 3, 12, 14].into_iter().enumerate() {
            self.r[reg] = self.bus.read32(sp + 4 * i as u32);
        }
        self.r[13] = sp.wrapping_add(24);
        let ret = self.r[14].wrapping_sub(4);
        self.restore_cpsr();
        self.pc = if self.t { ret & !1 } else { ret & !3 };
    }
}
