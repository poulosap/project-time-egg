//! The ARM7's (sound processor's) code, captured for recompiling it.
//!
//! The ARM7's code isn't laid out in the ROM the way it runs: its start-up code copies most of
//! it into the shared and ARM7 WRAM (0x037F8000-0x0380FFFF), and there is no table saying
//! where. So the build runs the game for a while on the interpreter alone (no input, no
//! window), then takes the memory the ARM7 ran code from, as the ARM7 sees it, together with
//! every block start it ran. The analysis explores those snapshots from the block starts
//! (and finds more through calls and pointers), and code generation translates them with the
//! ARM7's timing.
//!
//! At run time a translated ARM7 function is used only while memory holds exactly the bytes
//! it was translated from (the same check as for the ARM9, `runtime::lookup`), so a snapshot
//! that captured data, or code that later changes, can never run wrongly: the interpreter
//! takes over there. The capture is deterministic: the same ROM gives the same snapshots.

use crate::analyse::{Analysis, SegKind, Segment, analyse_segments};
use crate::bus::TICKS_PER_FRAME;
use crate::cpu::Cpu;
use crate::harvest::Extra;
use crate::rom::Rom;
use std::collections::BTreeSet;

/// Segment names of ARM7 code start with this (the runtime keeps them apart from the ARM9's).
pub const PREFIX: &str = nds_core::runtime::ARM7_PREFIX;
/// The WRAM the ARM7 sees: shared WRAM window, then its own 64 KB.
const WRAM: (u32, u32) = (0x037F_8000, 0x0381_0000);
/// Main RAM is captured in windows of this size around the code that ran there.
const WINDOW: u32 = 0x1_0000;

/// Start recording the ARM7's block starts (the interpreter must be running it).
pub fn begin(cpu: &mut Cpu) {
    if let Some(a7) = cpu.arm7.as_mut() {
        a7.seen7 = Some(Box::default());
    }
}

/// Stop recording and take the memory the ARM7 ran code from, as the ARM7 sees it.
pub fn take(cpu: &mut Cpu) -> Vec<Extra> {
    let seen: BTreeSet<u32> = cpu.arm7.as_mut().and_then(|a| a.seen7.take()).map(|b| *b).unwrap_or_default();
    let mut regions: BTreeSet<(u32, u32)> = BTreeSet::new();
    for &pc in &seen {
        let a = pc & !1;
        if (WRAM.0..WRAM.1).contains(&a) {
            regions.insert(WRAM);
        } else if a >> 24 == 0x02 {
            let base = a & !(WINDOW - 1);
            regions.insert((base, base + WINDOW));
        }
    }
    // Its view of the shared WRAM depends on WRAMCNT: read through its side of the bus.
    cpu.bus.switch_side();
    let mut out = Vec::new();
    for (base, end) in regions {
        let data: Vec<u8> = (base..end).map(|a| cpu.bus.read8(a)).collect();
        let entries: Vec<u32> = seen.iter().copied().filter(|&e| (base..end).contains(&(e & !1))).collect();
        let name = if base == WRAM.0 { format!("{PREFIX}wram") } else { format!("{PREFIX}m{base:08x}") };
        out.push(Extra { name, base, data, entries });
    }
    cpu.bus.switch_side();
    out
}

/// Run the game on the interpreter for `frames` and capture the ARM7's code.
pub fn capture(rom_bytes: &[u8], frames: u64) -> Result<Vec<Extra>, String> {
    let mut cpu = crate::runtime::boot_with(rom_bytes.to_vec(), &[], &[], true)?;
    cpu.rt.enabled = false;
    begin(&mut cpu);
    for f in 1..=frames {
        crate::runtime::run_until(&mut cpu, f * TICKS_PER_FRAME);
        if cpu.stopping {
            return Err(format!("the game stopped while capturing the ARM7 code: {}", cpu.stop_reason));
        }
    }
    Ok(take(&mut cpu))
}

/// The captured snapshots as segments of the ARM7's address space.
pub fn segments(code: &[Extra]) -> Vec<Segment> {
    code.iter().map(|x| Segment { name: x.name.clone(), base: x.base, data: x.data.clone(), kind: SegKind::Static }).collect()
}

/// Map the ARM7's functions in the captured snapshots.
pub fn analyse(rom: &Rom, code: &[Extra]) -> Analysis {
    let segs = segments(code);
    let seeds: Vec<(String, u32)> = code.iter().flat_map(|x| x.entries.iter().map(|&e| (x.name.clone(), e))).collect();
    analyse_segments(&segs, rom.arm7.entry, &[], &seeds)
}
