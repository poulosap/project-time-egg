//! Plain-text summaries of a ROM and its analysis.

use crate::analyse::Analysis;
use crate::rom::Rom;
use std::fmt::Write;

pub fn info(rom: &Rom) -> String {
    let mut s = String::new();
    let b9 = &rom.arm9;
    let _ = writeln!(s, "Title        {} ({}, maker {})", rom.title, rom.game_code, rom.maker_code);
    let _ = writeln!(s, "Header CRC   {}", if rom.header_crc_ok { "ok" } else { "MISMATCH" });
    let _ = writeln!(
        s,
        "ARM9         RAM {:#010x}, entry {:#010x}, {} bytes in ROM, {} bytes {}",
        b9.ram_addr,
        b9.entry,
        b9.rom_size,
        b9.image.len(),
        if b9.compressed { "after decompression" } else { "(not compressed)" }
    );
    if let Some(p) = &b9.params {
        let _ = writeln!(s, "  SDK        version {:#010x}, static code ends {:#010x}", p.sdk_version, b9.static_end());
    }
    for a in &b9.autoloads {
        let _ = writeln!(s, "  autoload   {:#010x}  {} bytes (+{} bss)", a.dest, a.size, a.bss_size);
    }
    let b7 = &rom.arm7;
    let _ = writeln!(s, "ARM7         RAM {:#010x}, entry {:#010x}, {} bytes", b7.ram_addr, b7.entry, b7.rom_size);
    let compressed = rom.arm9_overlays.iter().filter(|o| o.compressed).count();
    let total: usize = rom.arm9_overlays.iter().map(|o| o.image.len()).sum();
    let _ = writeln!(
        s,
        "Overlays     {} for ARM9 ({} compressed, {} bytes of code and data), {} for ARM7",
        rom.arm9_overlays.len(),
        compressed,
        total,
        rom.arm7_overlays.len()
    );
    let mut bases: Vec<u32> = rom.arm9_overlays.iter().map(|o| o.ram_addr).collect();
    bases.sort_unstable();
    bases.dedup();
    for base in bases {
        let ids: Vec<String> = rom.arm9_overlays.iter().filter(|o| o.ram_addr == base).map(|o| o.id.to_string()).collect();
        let _ = writeln!(s, "  at {:#010x}  overlays {}", base, ids.join(", "));
    }
    let _ = writeln!(s, "Files        {}", rom.file_count);
    s
}

pub fn analysis(a: &Analysis) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "Discovery, stage by stage (each adds to the last):");
    let _ = writeln!(s, "  {:<10} {:>9} {:>8} {:>8}", "stage", "functions", "code", "known");
    for st in &a.stages {
        let _ = writeln!(
            s,
            "  {:<10} {:>9} {:>7.1}% {:>7.1}%",
            st.stage,
            st.functions,
            st.coverage.code_pct(),
            st.coverage.known_pct()
        );
    }
    let _ = writeln!(s, "  (code = bytes decoded as instructions; known = code plus literal pools and jump tables)");
    let _ = writeln!(s);
    let _ = writeln!(s, "Segments:");
    let _ = writeln!(s, "  {:<8} {:>10} {:>9} {:>9} {:>8} {:>8}", "segment", "base", "bytes", "functions", "code", "known");
    for seg in &a.segments {
        let _ = writeln!(
            s,
            "  {:<8} {:#010x} {:>9} {:>9} {:>7.1}% {:>7.1}%",
            seg.name,
            seg.base,
            seg.size,
            seg.functions,
            seg.coverage.code_pct(),
            seg.coverage.known_pct()
        );
    }
    let c = &a.counts;
    let arm = a.functions.iter().filter(|f| f.mode == crate::decode::Mode::Arm).count();
    let veneers = a.functions.iter().filter(|f| f.veneer).count();
    let _ = writeln!(s);
    let _ = writeln!(s, "Functions          {} ({} ARM, {} Thumb, {} call-through-register veneers)", a.functions.len(), arm, a.functions.len() - arm, veneers);
    let _ = writeln!(s, "Direct calls       {}", c.direct_calls);
    let _ = writeln!(s, "Into overlay space {} (target depends on the loaded overlay: resolved at run time)", c.overlay_space_calls);
    let _ = writeln!(s, "Outside all code   {} calls to {} addresses", c.external_calls, a.external_targets.len());
    let _ = writeln!(s, "Jump tables        {} resolved, {} cases", c.jump_tables_resolved, c.jump_table_cases);
    let _ = writeln!(s, "Register jumps     {} resolved from literal loads", c.register_jumps_resolved);
    let mut kinds: std::collections::BTreeMap<&str, usize> = Default::default();
    for u in &a.unresolved {
        *kinds.entry(u.kind).or_default() += 1;
    }
    let list: Vec<String> = kinds.iter().map(|(k, n)| format!("{n} {k}")).collect();
    let _ = writeln!(s, "Unresolved         {} ({})", a.unresolved.len(), if list.is_empty() { "none".into() } else { list.join(", ") });
    let _ = writeln!(s, "Guesses rejected   {}", c.guesses_rejected);
    let _ = writeln!(s, "Overlap conflicts  {}", c.conflicts);
    let _ = writeln!(
        s,
        "Suspect functions  {} (call memory with no code at start-up: likely code that is decrypted at run time, left to the interpreter)",
        c.suspect_functions
    );
    let _ = writeln!(
        s,
        "\nUnresolved jumps are where the recompiled program will hand over to the interpreter at run time."
    );
    s
}
