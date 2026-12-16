//! Instruction semantics, checked on hand-assembled instructions with known results.

use nds_recomp::arm::{decode_arm, decode_thumb};
use nds_recomp::bus::Bus;
use nds_recomp::cpu::{Cpu, MODE_SYS};
use nds_recomp::runtime::Runtime;

const BASE: u32 = 0x0200_0000;

fn cpu() -> Cpu {
    let mut c = Cpu::new(Bus::new(Vec::new()), Runtime::empty());
    c.set_cpsr(0xC0 | MODE_SYS);
    c
}

/// Run one ARM instruction at BASE.
fn arm(c: &mut Cpu, w: u32) -> bool {
    c.t = false;
    c.exec(&decode_arm(w, BASE), BASE)
}

fn thumb(c: &mut Cpu, hw: u16) -> bool {
    c.t = true;
    c.exec(&decode_thumb(hw, None, BASE), BASE)
}

#[test]
fn add_and_subtract_set_carry_and_overflow_like_the_hardware() {
    let mut c = cpu();
    c.r[1] = 0x7FFF_FFFF;
    c.r[2] = 1;
    arm(&mut c, 0xE091_0002); // adds r0, r1, r2: signed overflow, no carry
    assert_eq!(c.r[0], 0x8000_0000);
    assert!(c.v && c.n && !c.c && !c.z);
    c.r[1] = 0;
    arm(&mut c, 0xE051_0002); // subs r0, r1, r2: 0 - 1 borrows, so C is clear
    assert_eq!(c.r[0], 0xFFFF_FFFF);
    assert!(!c.c && c.n && !c.v);
    c.r[1] = 5;
    c.r[2] = 5;
    arm(&mut c, 0xE151_0002); // cmp r1, r2: equal, no borrow
    assert!(c.z && c.c);
    c.c = false;
    c.r[1] = 5;
    c.r[2] = 3;
    arm(&mut c, 0xE0D1_0002); // sbcs r0, r1, r2 with C clear: 5 - 3 - 1
    assert_eq!(c.r[0], 1);
    c.c = true;
    c.r[1] = 0xFFFF_FFFF;
    c.r[2] = 0;
    arm(&mut c, 0xE0B1_0002); // adcs r0, r1, r2 with C set wraps to 0 with carry
    assert!(c.r[0] == 0 && c.z && c.c);
}

#[test]
fn shifts_by_32_and_more_follow_the_register_shift_rules() {
    let mut c = cpu();
    c.r[1] = 0x8000_0001;
    c.r[2] = 32;
    arm(&mut c, 0xE1B0_0231); // movs r0, r1, lsr r2: 0, carry = bit 31
    assert!(c.r[0] == 0 && c.c);
    arm(&mut c, 0xE1B0_0211); // movs r0, r1, lsl r2: 0, carry = bit 0
    assert!(c.r[0] == 0 && c.c);
    arm(&mut c, 0xE1B0_0251); // movs r0, r1, asr r2: all sign bits
    assert!(c.r[0] == 0xFFFF_FFFF && c.c);
    c.r[2] = 33;
    arm(&mut c, 0xE1B0_0231); // lsr by 33: 0, carry clear
    assert!(c.r[0] == 0 && !c.c);
    c.r[2] = 0;
    c.c = true;
    arm(&mut c, 0xE1B0_0271); // ror by 0 leaves the value and carry
    assert!(c.r[0] == 0x8000_0001 && c.c);
    arm(&mut c, 0xE1B0_0021); // movs r0, r1, lsr #32 (encoded as #0)
    assert!(c.r[0] == 0 && c.c);
    c.c = true;
    arm(&mut c, 0xE1B0_0061); // movs r0, r1, rrx: carry in at the top, bit 0 out
    assert!(c.r[0] == 0xC000_0000 && c.c);
}

#[test]
fn unaligned_word_loads_rotate_and_halfwords_ignore_bit_zero() {
    let mut c = cpu();
    c.bus.write32(0x0200_1000, 0x4433_2211);
    c.r[1] = 0x0200_1001;
    arm(&mut c, 0xE591_0000); // ldr r0, [r1]
    assert_eq!(c.r[0], 0x1144_3322);
    arm(&mut c, 0xE1D1_00B0); // ldrh r0, [r1]
    assert_eq!(c.r[0], 0x2211);
    arm(&mut c, 0xE1D1_00F0); // ldrsh r0, [r1]
    assert_eq!(c.r[0], 0x2211);
    c.bus.write8(0x0200_1003, 0x80);
    c.r[1] = 0x0200_1003;
    arm(&mut c, 0xE1D1_00D0); // ldrsb r0, [r1]
    assert_eq!(c.r[0], 0xFFFF_FF80);
}

#[test]
fn block_transfers_store_ascending_and_write_back() {
    let mut c = cpu();
    c.r[13] = 0x0200_2000;
    c.r[4] = 4;
    c.r[5] = 5;
    c.r[14] = 0xAAAA;
    arm(&mut c, 0xE92D_4030); // stmdb sp!, {r4, r5, lr}
    assert_eq!(c.r[13], 0x0200_2000 - 12);
    assert_eq!(c.bus.read32(0x0200_2000 - 12), 4);
    assert_eq!(c.bus.read32(0x0200_2000 - 4), 0xAAAA);
    c.r[4] = 0;
    c.r[5] = 0;
    c.bus.write32(0x0200_2000 - 4, 0x0200_0101); // return address with the Thumb bit
    let jumped = arm(&mut c, 0xE8BD_8030); // ldmia sp!, {r4, r5, pc}
    assert!(jumped && c.t, "loading PC with bit 0 set switches to Thumb on the ARM9");
    assert_eq!((c.r[4], c.r[5], c.pc), (4, 5, 0x0200_0100));
    assert_eq!(c.r[13], 0x0200_2000);
}

#[test]
fn multiplies_cover_long_and_signed_halfword_forms() {
    let mut c = cpu();
    c.r[1] = 0xFFFF_FFFF;
    c.r[2] = 2;
    arm(&mut c, 0xE0C3_0291); // smull r0, r3, r1, r2: -1 * 2
    assert_eq!((c.r[0], c.r[3]), (0xFFFF_FFFE, 0xFFFF_FFFF));
    arm(&mut c, 0xE083_0291); // umull r0, r3, r1, r2
    assert_eq!((c.r[0], c.r[3]), (0xFFFF_FFFE, 1));
    c.r[1] = 0x7FFF_0000;
    c.r[2] = 0x0000_7FFF;
    c.r[3] = 0x7FFF_FFFF;
    c.q = false;
    arm(&mut c, 0xE100_32A1); // smlatb r0, r1, r2, r3: overflows, sets Q
    assert!(c.q);
    c.r[1] = 0x7FFF_FFFF;
    c.r[2] = 1;
    arm(&mut c, 0xE102_0051); // qadd r0, r1, r2: saturates
    assert_eq!(c.r[0], 0x7FFF_FFFF);
    c.r[1] = 0x0000_1000;
    arm(&mut c, 0xE16F_0F11); // clz r0, r1
    assert_eq!(c.r[0], 19);
}

#[test]
fn thumb_forms_set_flags_and_branch_with_the_right_pc() {
    let mut c = cpu();
    c.r[1] = 0;
    thumb(&mut c, 0x4248); // negs r0, r1 (rsb r0, r1, #0)
    assert!(c.r[0] == 0 && c.z && c.c);
    c.r[0] = 1;
    thumb(&mut c, 0x0080); // lsls r0, r0, #2
    assert_eq!(c.r[0], 4);
    thumb(&mut c, 0x2805); // cmp r0, #5
    assert!(c.n && !c.c);
    let jumped = thumb(&mut c, 0xDBFE); // blt to itself (pc + 4 - 4)
    assert!(jumped && c.pc == BASE);
    c.r[3] = 0x0200_0201;
    let jumped = thumb(&mut c, 0x4718); // bx r3 stays in Thumb
    assert!(jumped && c.t && c.pc == 0x0200_0200);
    c.r[3] = 0x0200_0300;
    thumb(&mut c, 0x4718); // bx r3 to ARM
    assert!(!c.t && c.pc == 0x0200_0300);
}

#[test]
fn a_conditional_instruction_that_fails_changes_nothing() {
    let mut c = cpu();
    c.z = false;
    c.r[0] = 7;
    let jumped = arm(&mut c, 0x03A0_0000); // moveq r0, #0
    assert!(!jumped && c.r[0] == 7);
}
