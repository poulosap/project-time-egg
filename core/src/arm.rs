//! Full ARMv5TE decoding into [`Ins`], the one instruction form both the interpreter and the
//! code generator use. Thumb instructions decode to the same forms as their ARM equivalents.
//!
//! The `Debug` output of every operand struct is valid Rust once the generated code imports
//! this module's types and variants, which is how the code generator writes instructions out.
//! For that, every enum variant name here is unique across the module.

/// Condition "always".
pub const AL: u8 = 14;
/// A register index that always reads 0: used for addresses the decoder already made absolute
/// (Thumb `ldr rd, [pc, #n]` and `add rd, pc, #n`, whose base is the word-aligned PC).
pub const R_ZERO: u8 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftOp {
    Lsl,
    Lsr,
    Asr,
    Ror,
}

/// The second operand of a data-processing instruction. Immediate shift amounts are stored as
/// the real amount: `Lsl` 0–31, `Lsr`/`Asr` 1–32, `Ror` 1–31 (`ror #0` is [`Operand::Rrx`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operand {
    /// `carry` is the shifter carry-out: `None` leaves C unchanged.
    Imm { value: u32, carry: Option<bool> },
    Reg { rm: u8, shift: ShiftOp, amount: u8 },
    RegShift { rm: u8, shift: ShiftOp, rs: u8 },
    Rrx { rm: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AluOp {
    And,
    Eor,
    Sub,
    Rsb,
    Add,
    Adc,
    Sbc,
    Rsc,
    Tst,
    Teq,
    Cmp,
    Cmn,
    Orr,
    Mov,
    Bic,
    Mvn,
}

impl AluOp {
    fn from_bits(b: u32) -> AluOp {
        use AluOp::*;
        [And, Eor, Sub, Rsb, Add, Adc, Sbc, Rsc, Tst, Teq, Cmp, Cmn, Orr, Mov, Bic, Mvn][(b & 0xF) as usize]
    }
    pub fn is_test(self) -> bool {
        matches!(self, AluOp::Tst | AluOp::Teq | AluOp::Cmp | AluOp::Cmn)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AluIns {
    pub op: AluOp,
    pub s: bool,
    pub rd: u8,
    pub rn: u8,
    pub op2: Operand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MulIns {
    pub acc: bool,
    pub s: bool,
    pub rd: u8,
    pub rn: u8,
    pub rs: u8,
    pub rm: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MulLongIns {
    pub signed: bool,
    pub acc: bool,
    pub s: bool,
    pub lo: u8,
    pub hi: u8,
    pub rs: u8,
    pub rm: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HalfMulOp {
    Smla,
    Smlaw,
    Smulw,
    Smlal,
    Smul,
}

/// Signed 16-bit multiplies. `rd` is bits 16–19 and `rn` bits 12–15; for `Smlal` they are the
/// high and low halves of the 64-bit accumulator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HalfMulIns {
    pub op: HalfMulOp,
    pub x: bool,
    pub y: bool,
    pub rd: u8,
    pub rn: u8,
    pub rs: u8,
    pub rm: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QOp {
    Qadd,
    Qsub,
    Qdadd,
    Qdsub,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QIns {
    pub op: QOp,
    pub rd: u8,
    pub rm: u8,
    pub rn: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClzIns {
    pub rd: u8,
    pub rm: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MrsIns {
    pub rd: u8,
    pub spsr: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MsrIns {
    pub spsr: bool,
    /// Field mask: bit 0 control, 1 extension, 2 status, 3 flags.
    pub mask: u8,
    pub src: Operand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemSize {
    Word,
    Byte,
    Half,
    SByte,
    SHalf,
    Dword,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offset {
    OffImm(u32),
    OffReg { rm: u8, shift: ShiftOp, amount: u8 },
    OffRrx { rm: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemIns {
    pub load: bool,
    pub size: MemSize,
    pub rd: u8,
    pub rn: u8,
    pub off: Offset,
    pub up: bool,
    pub pre: bool,
    pub wback: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockIns {
    pub load: bool,
    pub rn: u8,
    pub list: u16,
    pub up: bool,
    pub pre: bool,
    pub wback: bool,
    /// The `^` form: user-bank registers, or a CPSR restore when loading PC.
    pub user: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwpIns {
    pub byte: bool,
    pub rd: u8,
    pub rm: u8,
    pub rn: u8,
}

/// `b`, `bl` and `blx #imm`. `ret` is the link value (with bit 0 set when returning to Thumb).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BranchIns {
    pub target: u32,
    pub link: bool,
    pub exchange: bool,
    pub ret: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BxIns {
    pub rm: u8,
    pub link: bool,
    pub ret: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwiIns {
    pub num: u8,
}

/// `mcr` / `mrc` on the system control coprocessor (CP15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpIns {
    pub load: bool,
    pub opc1: u8,
    pub crn: u8,
    pub crm: u8,
    pub opc2: u8,
    pub rd: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Alu(AluIns),
    Mul(MulIns),
    MulLong(MulLongIns),
    HalfMul(HalfMulIns),
    Q(QIns),
    Clz(ClzIns),
    Mrs(MrsIns),
    Msr(MsrIns),
    Mem(MemIns),
    Block(BlockIns),
    Swp(SwpIns),
    Branch(BranchIns),
    Bx(BxIns),
    Swi(SwiIns),
    Cp(CpIns),
    Nop,
    Undef,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ins {
    pub cond: u8,
    pub kind: Kind,
    pub len: u8,
}

impl Ins {
    /// Does this instruction always leave the straight-line path when its condition passes?
    /// (Calls don't: they return to the next instruction.)
    pub fn ends_block(&self) -> bool {
        match self.kind {
            Kind::Branch(b) => !b.link,
            Kind::Bx(b) => !b.link,
            Kind::Alu(a) => a.rd == 15 && !a.op.is_test(),
            Kind::Mem(m) => m.load && m.rd == 15,
            Kind::Block(b) => b.load && b.list & 0x8000 != 0,
            Kind::Undef => true,
            _ => false,
        }
    }
}

fn sext(v: u32, bits: u32) -> u32 {
    (((v << (32 - bits)) as i32) >> (32 - bits)) as u32
}

fn r(w: u32, at: u32) -> u8 {
    ((w >> at) & 0xF) as u8
}

fn bit(w: u32, n: u32) -> bool {
    w & (1 << n) != 0
}

fn shift_of(b: u32) -> ShiftOp {
    [ShiftOp::Lsl, ShiftOp::Lsr, ShiftOp::Asr, ShiftOp::Ror][(b & 3) as usize]
}

/// Normalise an immediate shift field: `lsr #0` and `asr #0` mean 32, `ror #0` means RRX.
fn imm_shift(rm: u8, shift: ShiftOp, amount: u32) -> Operand {
    match (shift, amount) {
        (ShiftOp::Ror, 0) => Operand::Rrx { rm },
        (ShiftOp::Lsr | ShiftOp::Asr, 0) => Operand::Reg { rm, shift, amount: 32 },
        _ => Operand::Reg { rm, shift, amount: amount as u8 },
    }
}

fn ins(cond: u8, kind: Kind) -> Ins {
    Ins { cond, kind, len: 4 }
}

pub fn decode_arm(w: u32, at: u32) -> Ins {
    let cond = (w >> 28) as u8;
    if cond == 15 {
        if (w >> 25) & 7 == 0b101 {
            let target = at.wrapping_add(8).wrapping_add(sext(w & 0x00FF_FFFF, 24) << 2).wrapping_add(((w >> 24) & 1) << 1);
            return ins(AL, Kind::Branch(BranchIns { target, link: true, exchange: true, ret: at.wrapping_add(4) }));
        }
        if w & 0x0D70_F000 == 0x0550_F000 {
            return ins(AL, Kind::Nop); // PLD
        }
        return ins(AL, Kind::Undef);
    }
    let (rd, rn, rm) = (r(w, 12), r(w, 16), r(w, 0));
    let kind = match (w >> 25) & 7 {
        0b101 => Kind::Branch(BranchIns {
            target: at.wrapping_add(8).wrapping_add(sext(w & 0x00FF_FFFF, 24) << 2),
            link: bit(w, 24),
            exchange: false,
            ret: at.wrapping_add(4),
        }),
        0b100 => Kind::Block(BlockIns {
            load: bit(w, 20),
            rn,
            list: (w & 0xFFFF) as u16,
            up: bit(w, 23),
            pre: bit(w, 24),
            wback: bit(w, 21),
            user: bit(w, 22),
        }),
        0b010 | 0b011 => {
            let off = if bit(w, 25) {
                if bit(w, 4) {
                    return ins(cond, Kind::Undef);
                }
                match imm_shift(rm, shift_of(w >> 5), (w >> 7) & 31) {
                    Operand::Rrx { rm } => Offset::OffRrx { rm },
                    Operand::Reg { rm, shift, amount } => Offset::OffReg { rm, shift, amount },
                    _ => unreachable!(),
                }
            } else {
                Offset::OffImm(w & 0xFFF)
            };
            let pre = bit(w, 24);
            Kind::Mem(MemIns {
                load: bit(w, 20),
                size: if bit(w, 22) { MemSize::Byte } else { MemSize::Word },
                rd,
                rn,
                off,
                up: bit(w, 23),
                pre,
                wback: !pre || bit(w, 21),
            })
        }
        0b111 => {
            if bit(w, 24) {
                Kind::Swi(SwiIns { num: ((w >> 16) & 0xFF) as u8 })
            } else if (w >> 8) & 0xF == 15 && bit(w, 4) {
                Kind::Cp(CpIns {
                    load: bit(w, 20),
                    opc1: ((w >> 21) & 7) as u8,
                    crn: rn,
                    crm: rm,
                    opc2: ((w >> 5) & 7) as u8,
                    rd,
                })
            } else {
                Kind::Undef
            }
        }
        0b110 => Kind::Undef,
        _ => decode_arm_dp(w, at),
    };
    ins(cond, kind)
}

fn decode_arm_dp(w: u32, at: u32) -> Kind {
    let (rd, rn, rs, rm) = (r(w, 12), r(w, 16), r(w, 8), r(w, 0));
    if w & 0x0FFF_FFF0 == 0x012F_FF10 {
        return Kind::Bx(BxIns { rm, link: false, ret: at.wrapping_add(4) });
    }
    if w & 0x0FFF_FFF0 == 0x012F_FF30 {
        return Kind::Bx(BxIns { rm, link: true, ret: at.wrapping_add(4) });
    }
    let imm = bit(w, 25);
    if !imm && bit(w, 4) && bit(w, 7) {
        let sh = (w >> 5) & 3;
        if sh == 0 {
            if (w >> 23) & 0x1F == 0b00010 && (w >> 20) & 3 == 0 {
                return Kind::Swp(SwpIns { byte: bit(w, 22), rd, rm, rn });
            }
            if (w >> 22) & 0x3F == 0 {
                return Kind::Mul(MulIns { acc: bit(w, 21), s: bit(w, 20), rd: rn, rn: rd, rs, rm });
            }
            if (w >> 23) & 0x1F == 0b00001 {
                return Kind::MulLong(MulLongIns {
                    signed: bit(w, 22),
                    acc: bit(w, 21),
                    s: bit(w, 20),
                    lo: rd,
                    hi: rn,
                    rs,
                    rm,
                });
            }
            return Kind::Undef;
        }
        let load = bit(w, 20);
        let (is_load, size) = match (load, sh) {
            (true, 1) => (true, MemSize::Half),
            (true, 2) => (true, MemSize::SByte),
            (true, _) => (true, MemSize::SHalf),
            (false, 1) => (false, MemSize::Half),
            (false, 2) => (true, MemSize::Dword),
            (false, _) => (false, MemSize::Dword),
        };
        let off = if bit(w, 22) {
            Offset::OffImm(((w >> 4) & 0xF0) | (w & 0xF))
        } else {
            Offset::OffReg { rm, shift: ShiftOp::Lsl, amount: 0 }
        };
        let pre = bit(w, 24);
        return Kind::Mem(MemIns { load: is_load, size, rd, rn, off, up: bit(w, 23), pre, wback: !pre || bit(w, 21) });
    }
    let opcode = (w >> 21) & 0xF;
    let s = bit(w, 20);
    if (8..=11).contains(&opcode) && !s {
        if w & 0x0FBF_0FFF == 0x010F_0000 {
            return Kind::Mrs(MrsIns { rd, spsr: bit(w, 22) });
        }
        if w & 0x0FB0_FFF0 == 0x0120_F000 {
            let src = Operand::Reg { rm, shift: ShiftOp::Lsl, amount: 0 };
            return Kind::Msr(MsrIns { spsr: bit(w, 22), mask: ((w >> 16) & 0xF) as u8, src });
        }
        if w & 0x0FB0_F000 == 0x0320_F000 {
            let value = (w & 0xFF).rotate_right(((w >> 8) & 0xF) * 2);
            let src = Operand::Imm { value, carry: None };
            return Kind::Msr(MsrIns { spsr: bit(w, 22), mask: ((w >> 16) & 0xF) as u8, src });
        }
        if w & 0x0FFF_0FF0 == 0x016F_0F10 {
            return Kind::Clz(ClzIns { rd, rm });
        }
        if w & 0x0F90_0FF0 == 0x0100_0050 {
            let op = [QOp::Qadd, QOp::Qsub, QOp::Qdadd, QOp::Qdsub][((w >> 21) & 3) as usize];
            return Kind::Q(QIns { op, rd, rm, rn });
        }
        if w & 0x0F90_0090 == 0x0100_0080 {
            let (x, y) = (bit(w, 5), bit(w, 6));
            let op = match (w >> 21) & 3 {
                0 => HalfMulOp::Smla,
                1 if x => HalfMulOp::Smulw,
                1 => HalfMulOp::Smlaw,
                2 => HalfMulOp::Smlal,
                _ => HalfMulOp::Smul,
            };
            // Smlaw/Smulw use only the y half selector; bit 5 picks the operation.
            let x = if matches!(op, HalfMulOp::Smlaw | HalfMulOp::Smulw) { false } else { x };
            return Kind::HalfMul(HalfMulIns { op, x, y, rd: rn, rn: rd, rs, rm });
        }
        return Kind::Undef;
    }
    let op2 = if imm {
        let rot = (w >> 8) & 0xF;
        let value = (w & 0xFF).rotate_right(rot * 2);
        Operand::Imm { value, carry: if rot == 0 { None } else { Some(value >> 31 == 1) } }
    } else if bit(w, 4) {
        Operand::RegShift { rm, shift: shift_of(w >> 5), rs }
    } else {
        imm_shift(rm, shift_of(w >> 5), (w >> 7) & 31)
    };
    Kind::Alu(AluIns { op: AluOp::from_bits(opcode), s, rd, rn, op2 })
}

fn t(kind: Kind) -> Ins {
    Ins { cond: AL, kind, len: 2 }
}

fn reg_op(rm: u8) -> Operand {
    Operand::Reg { rm, shift: ShiftOp::Lsl, amount: 0 }
}

fn imm_op(value: u32) -> Operand {
    Operand::Imm { value, carry: None }
}

fn alu(op: AluOp, s: bool, rd: u8, rn: u8, op2: Operand) -> Kind {
    Kind::Alu(AluIns { op, s, rd, rn, op2 })
}

fn mem(load: bool, size: MemSize, rd: u8, rn: u8, off: Offset) -> Kind {
    Kind::Mem(MemIns { load, size, rd, rn, off, up: true, pre: true, wback: false })
}

/// Decode the Thumb instruction at `at`; `next` is the following halfword (for `bl`/`blx`).
pub fn decode_thumb(hw: u16, next: Option<u16>, at: u32) -> Ins {
    use AluOp::*;
    let h = u32::from(hw);
    let lo = (h & 7) as u8;
    let mid = ((h >> 3) & 7) as u8;
    let hi = ((h >> 8) & 7) as u8;
    let pc_aligned = at.wrapping_add(4) & !3;
    let ret = at.wrapping_add(2) | 1;
    match h >> 11 {
        0..=2 => t(alu(Mov, true, lo, 0, imm_shift(mid, shift_of(h >> 11), (h >> 6) & 31))),
        3 => {
            let op = if bit(h, 9) { Sub } else { Add };
            let field = ((h >> 6) & 7) as u8;
            let op2 = if bit(h, 10) { imm_op(u32::from(field)) } else { reg_op(field) };
            t(alu(op, true, lo, mid, op2))
        }
        4 => t(alu(Mov, true, hi, 0, imm_op(h & 0xFF))),
        5 => t(alu(Cmp, true, 0, hi, imm_op(h & 0xFF))),
        6 => t(alu(Add, true, hi, hi, imm_op(h & 0xFF))),
        7 => t(alu(Sub, true, hi, hi, imm_op(h & 0xFF))),
        8 if !bit(h, 10) => {
            let (rd, rs) = (lo, mid);
            let sh = |s| Operand::RegShift { rm: rd, shift: s, rs };
            t(match (h >> 6) & 0xF {
                0 => alu(And, true, rd, rd, reg_op(rs)),
                1 => alu(Eor, true, rd, rd, reg_op(rs)),
                2 => alu(Mov, true, rd, 0, sh(ShiftOp::Lsl)),
                3 => alu(Mov, true, rd, 0, sh(ShiftOp::Lsr)),
                4 => alu(Mov, true, rd, 0, sh(ShiftOp::Asr)),
                5 => alu(Adc, true, rd, rd, reg_op(rs)),
                6 => alu(Sbc, true, rd, rd, reg_op(rs)),
                7 => alu(Mov, true, rd, 0, sh(ShiftOp::Ror)),
                8 => alu(Tst, true, 0, rd, reg_op(rs)),
                9 => alu(Rsb, true, rd, rs, imm_op(0)),
                10 => alu(Cmp, true, 0, rd, reg_op(rs)),
                11 => alu(Cmn, true, 0, rd, reg_op(rs)),
                12 => alu(Orr, true, rd, rd, reg_op(rs)),
                13 => Kind::Mul(MulIns { acc: false, s: true, rd, rn: 0, rs: rd, rm: rs }),
                14 => alu(Bic, true, rd, rd, reg_op(rs)),
                _ => alu(Mvn, true, rd, 0, reg_op(rs)),
            })
        }
        8 => {
            let rm = ((h >> 3) & 0xF) as u8;
            let rd = lo | (((h >> 4) & 8) as u8);
            t(match (h >> 8) & 3 {
                0 => alu(Add, false, rd, rd, reg_op(rm)),
                1 => alu(Cmp, true, 0, rd, reg_op(rm)),
                2 => alu(Mov, false, rd, 0, reg_op(rm)),
                _ => Kind::Bx(BxIns { rm, link: bit(h, 7), ret }),
            })
        }
        9 => t(mem(true, MemSize::Word, hi, R_ZERO, Offset::OffImm(pc_aligned.wrapping_add((h & 0xFF) * 4)))),
        10 | 11 => {
            let (load, size) = match (h >> 9) & 7 {
                0 => (false, MemSize::Word),
                1 => (false, MemSize::Half),
                2 => (false, MemSize::Byte),
                3 => (true, MemSize::SByte),
                4 => (true, MemSize::Word),
                5 => (true, MemSize::Half),
                6 => (true, MemSize::Byte),
                _ => (true, MemSize::SHalf),
            };
            let off = Offset::OffReg { rm: ((h >> 6) & 7) as u8, shift: ShiftOp::Lsl, amount: 0 };
            t(mem(load, size, lo, mid, off))
        }
        12..=15 => {
            let byte = bit(h, 12);
            let imm = (h >> 6) & 31;
            let (size, off) = if byte { (MemSize::Byte, imm) } else { (MemSize::Word, imm * 4) };
            t(mem(bit(h, 11), size, lo, mid, Offset::OffImm(off)))
        }
        16 | 17 => t(mem(bit(h, 11), MemSize::Half, lo, mid, Offset::OffImm(((h >> 6) & 31) * 2))),
        18 | 19 => t(mem(bit(h, 11), MemSize::Word, hi, 13, Offset::OffImm((h & 0xFF) * 4))),
        20 => t(alu(Mov, false, hi, 0, imm_op(pc_aligned.wrapping_add((h & 0xFF) * 4)))),
        21 => t(alu(Add, false, hi, 13, imm_op((h & 0xFF) * 4))),
        22 | 23 => {
            if h & 0xFF00 == 0xB000 {
                let op = if bit(h, 7) { Sub } else { Add };
                t(alu(op, false, 13, 13, imm_op((h & 0x7F) * 4)))
            } else if h & 0xF600 == 0xB400 {
                let load = bit(h, 11);
                let extra = if bit(h, 8) { if load { 0x8000 } else { 0x4000 } } else { 0 };
                t(Kind::Block(BlockIns {
                    load,
                    rn: 13,
                    list: (h & 0xFF) as u16 | extra,
                    up: load,
                    pre: !load,
                    wback: true,
                    user: false,
                }))
            } else {
                t(Kind::Undef)
            }
        }
        24 | 25 => t(Kind::Block(BlockIns {
            load: bit(h, 11),
            rn: hi,
            list: (h & 0xFF) as u16,
            up: true,
            pre: false,
            wback: true,
            user: false,
        })),
        26 | 27 => match (h >> 8) & 0xF {
            15 => t(Kind::Swi(SwiIns { num: (h & 0xFF) as u8 })),
            14 => t(Kind::Undef),
            c => Ins {
                cond: c as u8,
                kind: Kind::Branch(BranchIns {
                    target: at.wrapping_add(4).wrapping_add(sext(h & 0xFF, 8) << 1),
                    link: false,
                    exchange: false,
                    ret,
                }),
                len: 2,
            },
        },
        28 => t(Kind::Branch(BranchIns {
            target: at.wrapping_add(4).wrapping_add(sext(h & 0x7FF, 11) << 1),
            link: false,
            exchange: false,
            ret,
        })),
        30 => {
            let Some(n) = next.map(u32::from) else { return t(Kind::Undef) };
            let target = at.wrapping_add(4).wrapping_add(sext(h & 0x7FF, 11) << 12).wrapping_add((n & 0x7FF) << 1);
            let ret = at.wrapping_add(4) | 1;
            let kind = match n >> 11 {
                31 => Kind::Branch(BranchIns { target, link: true, exchange: false, ret }),
                29 if n & 1 == 0 => Kind::Branch(BranchIns { target: target & !3, link: true, exchange: true, ret }),
                _ => Kind::Undef,
            };
            Ins { cond: AL, kind, len: 4 }
        }
        _ => t(Kind::Undef),
    }
}
