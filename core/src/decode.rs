//! ARMv5TE (ARM9) instruction classification for control-flow analysis.
//!
//! This doesn't produce full instruction semantics yet; it answers what the analysis needs:
//! how long the instruction is, whether it is valid on an ARM946E-S, where control goes next,
//! which literal-pool word it loads, and which registers it overwrites.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum Mode {
    Arm,
    Thumb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableKind {
    /// ARM `addls pc, pc, rI, lsl #2`, followed by one branch instruction per case.
    AddPc,
    /// ARM `ldrls pc, [pc, rI, lsl #2]`, followed by one address per case.
    LdrPc,
    /// Thumb `add pc, rI`, with a table of halfword offsets after it.
    ThumbAddPc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Next,
    Branch { target: u32, cond: bool },
    Call { target: u32, mode: Mode, cond: bool },
    Return { cond: bool },
    /// A jump through a register; `reg` is the register when the jump is a plain `bx rN` or
    /// `mov pc, rN`.
    IndirectJump { reg: Option<u8>, cond: bool },
    IndirectCall { reg: Option<u8>, cond: bool },
    JumpTable { kind: TableKind, index: u8, cond: bool },
    Invalid,
}

#[derive(Clone, Copy, Debug)]
pub struct Insn {
    pub len: u8,
    pub flow: Flow,
    /// `(pool address, destination register)` for a PC-relative word load.
    pub literal: Option<(u32, u8)>,
    /// `(register, immediate)` for `cmp rN, #imm`.
    pub cmp_imm: Option<(u8, u32)>,
    /// Registers this instruction may overwrite (bit n = rn).
    pub writes: u16,
    /// ARM `mov lr, pc` / `add lr, pc, #n`: the next jump through a register is a call.
    pub links: bool,
}

impl Insn {
    fn new(len: u8, flow: Flow) -> Insn {
        Insn { len, flow, literal: None, cmp_imm: None, writes: 0, links: false }
    }
}

/// Registers a call may clobber under the ARM procedure call standard.
pub const CALL_CLOBBERS: u16 = 0b0101_0000_0000_1111;

fn sext(value: u32, bits: u32) -> i32 {
    let shift = 32 - bits;
    ((value << shift) as i32) >> shift
}

fn reg(w: u32, at: u32) -> u8 {
    ((w >> at) & 0xF) as u8
}

pub fn decode_arm(w: u32, addr: u32) -> Insn {
    let cond = w >> 28;
    let pc = addr.wrapping_add(8);
    if cond == 0xF {
        if (w >> 25) & 7 == 0b101 {
            let target = pc
                .wrapping_add((sext(w & 0x00FF_FFFF, 24) << 2) as u32)
                .wrapping_add(((w >> 24) & 1) << 1);
            return Insn { writes: 1 << 14, ..Insn::new(4, Flow::Call { target, mode: Mode::Thumb, cond: false }) };
        }
        if w & 0x0D70_F000 == 0x0550_F000 {
            return Insn::new(4, Flow::Next); // PLD
        }
        return Insn::new(4, Flow::Invalid);
    }
    let conditional = cond != 0xE;
    let rd = reg(w, 12);
    let rn = reg(w, 16);
    match (w >> 25) & 7 {
        0b101 => {
            let target = pc.wrapping_add((sext(w & 0x00FF_FFFF, 24) << 2) as u32);
            if w & (1 << 24) != 0 {
                Insn { writes: CALL_CLOBBERS, ..Insn::new(4, Flow::Call { target, mode: Mode::Arm, cond: conditional }) }
            } else {
                Insn::new(4, Flow::Branch { target, cond: conditional })
            }
        }
        0b100 => {
            let load = w & (1 << 20) != 0;
            let list = (w & 0xFFFF) as u16;
            let mut i = Insn::new(4, Flow::Next);
            if load {
                i.writes = list;
                if list & 0x8000 != 0 {
                    i.flow = if rn == 13 {
                        Flow::Return { cond: conditional }
                    } else {
                        Flow::IndirectJump { reg: None, cond: conditional }
                    };
                }
            }
            i
        }
        0b010 | 0b011 => {
            let register_offset = w & (1 << 25) != 0;
            if register_offset && w & (1 << 4) != 0 {
                return Insn::new(4, Flow::Invalid); // media / undefined on ARMv5
            }
            let load = w & (1 << 20) != 0;
            let byte = w & (1 << 22) != 0;
            let pre = w & (1 << 24) != 0;
            let up = w & (1 << 23) != 0;
            let mut i = Insn::new(4, Flow::Next);
            if load {
                i.writes = 1 << rd;
                if rn == 15 && !register_offset && pre && !byte {
                    let off = w & 0xFFF;
                    let pool = if up { pc.wrapping_add(off) } else { pc.wrapping_sub(off) };
                    i.literal = Some((pool, rd));
                }
                if rd == 15 {
                    let post_pop = rn == 13 && !pre && up && !register_offset && w & 0xFFF == 4;
                    let table = rn == 15 && register_offset && pre && up && (w >> 4) & 0xFF == 0x10;
                    i.flow = if post_pop {
                        Flow::Return { cond: conditional }
                    } else if table {
                        Flow::JumpTable { kind: TableKind::LdrPc, index: reg(w, 0), cond: conditional }
                    } else {
                        Flow::IndirectJump { reg: None, cond: conditional }
                    };
                }
            }
            i
        }
        0b111 => {
            if w & (1 << 24) != 0 {
                Insn::new(4, Flow::Next) // SWI: BIOS call, returns
            } else if (w >> 8) & 0xF == 15 && w & (1 << 4) != 0 {
                let mut i = Insn::new(4, Flow::Next); // MCR / MRC p15
                if w & (1 << 20) != 0 && rd != 15 {
                    i.writes = 1 << rd;
                }
                i
            } else {
                Insn::new(4, Flow::Invalid)
            }
        }
        0b110 => Insn::new(4, Flow::Invalid), // LDC/STC: no such coprocessor on the ARM9
        _ => decode_arm_dp(w, conditional, rd, rn),
    }
}

fn decode_arm_dp(w: u32, conditional: bool, rd: u8, rn: u8) -> Insn {
    let rm = reg(w, 0);
    if w & 0x0FFF_FFF0 == 0x012F_FF10 {
        let flow = if rm == 14 {
            Flow::Return { cond: conditional }
        } else {
            Flow::IndirectJump { reg: Some(rm), cond: conditional }
        };
        return Insn::new(4, flow);
    }
    if w & 0x0FFF_FFF0 == 0x012F_FF30 {
        return Insn { writes: CALL_CLOBBERS, ..Insn::new(4, Flow::IndirectCall { reg: Some(rm), cond: conditional }) };
    }
    let immediate = w & (1 << 25) != 0;
    if !immediate && w & (1 << 4) != 0 && w & (1 << 7) != 0 {
        // Multiplies, swaps and halfword / signed / doubleword transfers.
        let mut i = Insn::new(4, Flow::Next);
        if (w >> 5) & 3 == 0 {
            i.writes = 1 << rn;
            if w & (1 << 23) != 0 {
                i.writes |= 1 << rd; // long multiply, or SWP's destination
            }
            if (w >> 23) & 0x1F == 0b00010 {
                i.writes = 1 << rd; // SWP / SWPB
            }
        } else if w & (1 << 20) != 0 {
            i.writes = 1 << rd;
            if rd == 15 {
                i.flow = Flow::IndirectJump { reg: None, cond: conditional };
            }
        } else if (w >> 5) & 3 == 0b10 {
            i.writes = 0b11 << rd; // LDRD
        }
        return i;
    }
    let opcode = (w >> 21) & 0xF;
    let sets_flags = w & (1 << 20) != 0;
    if (8..=11).contains(&opcode) && !sets_flags {
        // MRS, MSR, CLZ, saturating arithmetic, BKPT, signed 16-bit multiplies.
        let mut i = Insn::new(4, Flow::Next);
        if w & 0x0FBF_0FFF == 0x010F_0000 || w & 0x0FFF_0FF0 == 0x016F_0F10 {
            i.writes = 1 << rd; // MRS, CLZ
        } else if w & 0x0F90_00F0 == 0x0100_0050 {
            i.writes = 1 << rd; // QADD family
        } else if w & 0x0F90_0090 == 0x0100_0080 {
            i.writes = if (w >> 21) & 3 == 2 { (1 << rd) | (1 << rn) } else { 1 << rn };
        }
        return i;
    }
    let mut i = Insn::new(4, Flow::Next);
    if (8..=11).contains(&opcode) {
        if opcode == 10 && immediate {
            let rot = ((w >> 8) & 0xF) * 2;
            i.cmp_imm = Some((rn, (w & 0xFF).rotate_right(rot)));
        }
        return i;
    }
    i.writes = 1 << rd;
    if rd == 15 {
        let plain_reg = !immediate && (w >> 4) & 0xFF == 0;
        i.flow = if opcode == 0xD && plain_reg && rm == 14 {
            Flow::Return { cond: conditional }
        } else if opcode == 0x4 && rn == 15 && !immediate && (w >> 4) & 0xFF == 0x10 {
            Flow::JumpTable { kind: TableKind::AddPc, index: rm, cond: conditional }
        } else if opcode == 0xD && plain_reg {
            Flow::IndirectJump { reg: Some(rm), cond: conditional }
        } else {
            Flow::IndirectJump { reg: None, cond: conditional }
        };
    } else if rd == 14 && rn == 15 && immediate && opcode == 0x4 {
        i.links = true; // add lr, pc, #n
    } else if rd == 14 && opcode == 0xD && !immediate && rm == 15 && (w >> 4) & 0xFF == 0 {
        i.links = true; // mov lr, pc
    }
    i
}

/// Decode the Thumb instruction at `addr`. `next` is the following halfword, needed for the
/// two-halfword `bl` / `blx` pair.
pub fn decode_thumb(hw: u16, next: Option<u16>, addr: u32) -> Insn {
    let h = u32::from(hw);
    let pc = addr.wrapping_add(4);
    let lo3 = (h & 7) as u8;
    let hi3 = ((h >> 8) & 7) as u8;
    let mut i = Insn::new(2, Flow::Next);
    match h >> 11 {
        0b00000..=0b00011 => i.writes = 1 << lo3,
        0b00100 | 0b00110 | 0b00111 => i.writes = 1 << hi3,
        0b00101 => i.cmp_imm = Some((hi3, h & 0xFF)),
        0b01000 => {
            if h & (1 << 10) == 0 {
                let op = (h >> 6) & 0xF;
                if !matches!(op, 8 | 10 | 11) {
                    i.writes = 1 << lo3;
                }
            } else {
                let op = (h >> 8) & 3;
                let rm = ((h >> 3) & 0xF) as u8;
                let rd = (lo3 as u32 | ((h >> 4) & 8)) as u8;
                match op {
                    3 if h & 0x80 != 0 => {
                        i.flow = Flow::IndirectCall { reg: Some(rm), cond: false };
                        i.writes = CALL_CLOBBERS;
                    }
                    3 => {
                        i.flow = if rm == 14 {
                            Flow::Return { cond: false }
                        } else {
                            Flow::IndirectJump { reg: Some(rm), cond: false }
                        };
                    }
                    1 => {}
                    _ => {
                        i.writes = 1 << rd;
                        if rd == 15 {
                            i.flow = if op == 2 && rm == 14 {
                                Flow::Return { cond: false }
                            } else if op == 0 {
                                Flow::JumpTable { kind: TableKind::ThumbAddPc, index: rm, cond: false }
                            } else {
                                Flow::IndirectJump { reg: Some(rm), cond: false }
                            };
                        }
                    }
                }
            }
        }
        0b01001 => {
            i.writes = 1 << hi3;
            i.literal = Some(((pc & !3).wrapping_add((h & 0xFF) * 4), hi3));
        }
        0b01010 | 0b01011 => {
            if (h >> 9) & 7 >= 3 {
                i.writes = 1 << lo3;
            }
        }
        0b01100..=0b10001 => {
            if h & (1 << 11) != 0 {
                i.writes = 1 << lo3;
            }
        }
        0b10010 | 0b10011 => {
            if h & (1 << 11) != 0 {
                i.writes = 1 << hi3;
            }
        }
        0b10100 | 0b10101 => i.writes = 1 << hi3,
        0b10110 | 0b10111 => {
            let top = h & 0xFF00;
            if top == 0xB000 || top == 0xBE00 || h & 0xFE00 == 0xB400 {
                // add sp, push, bkpt
            } else if h & 0xFE00 == 0xBC00 {
                i.writes = (h & 0xFF) as u16;
                if h & 0x100 != 0 {
                    i.flow = Flow::Return { cond: false };
                }
            } else {
                i.flow = Flow::Invalid;
            }
        }
        0b11000 | 0b11001 => {
            if h & (1 << 11) != 0 {
                i.writes = (h & 0xFF) as u16;
            }
        }
        0b11010 | 0b11011 => match (h >> 8) & 0xF {
            0xF => {} // SWI
            0xE => i.flow = Flow::Invalid,
            _ => {
                let target = pc.wrapping_add((sext(h & 0xFF, 8) << 1) as u32);
                i.flow = Flow::Branch { target, cond: true };
            }
        },
        0b11100 => {
            let target = pc.wrapping_add((sext(h & 0x7FF, 11) << 1) as u32);
            i.flow = Flow::Branch { target, cond: false };
        }
        0b11110 => {
            let Some(n) = next.map(u32::from) else {
                i.flow = Flow::Invalid;
                return i;
            };
            let offset = ((sext(h & 0x7FF, 11) << 12) as u32).wrapping_add((n & 0x7FF) << 1);
            let target = pc.wrapping_add(offset);
            i.len = 4;
            i.writes = CALL_CLOBBERS;
            i.flow = match n >> 11 {
                0b11111 => Flow::Call { target, mode: Mode::Thumb, cond: false },
                0b11101 if n & 1 == 0 => Flow::Call { target: target & !3, mode: Mode::Arm, cond: false },
                _ => Flow::Invalid,
            };
        }
        _ => i.flow = Flow::Invalid, // a lone bl/blx suffix
    }
    i
}

/// Does the code at this address look like the start of a function (it saves registers)?
pub fn looks_like_entry(word: u32, mode: Mode) -> bool {
    match mode {
        Mode::Arm => word & 0xFFFF_0000 == 0xE92D_0000 || word & 0xFFFF_F000 == 0xE24D_D000,
        Mode::Thumb => {
            let hw = word & 0xFFFF;
            hw & 0xFE00 == 0xB400 || hw & 0xFF80 == 0xB080
        }
    }
}
