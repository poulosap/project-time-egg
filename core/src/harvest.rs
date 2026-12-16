//! Code the game creates while it runs, recorded so the next build can translate it too.
//!
//! Some code doesn't exist in the ROM in the form it runs: the game copies routines into the
//! fast ITCM memory (the movie decoder's inner loops, for example). When the interpreter starts
//! a block there, this records ITCM's contents at that moment and the block's address. `gen`
//! translates each recorded snapshot like an extra overlay, and at run time its functions are
//! used only when ITCM holds exactly those bytes again.
//!
//! On disk, a folder holds `itcm_<hash>.bin` (the 32 KB snapshot) and `itcm_<hash>.entries`
//! (one hex address per line, bit 0 set for Thumb).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

pub const ITCM_BASE: u32 = 0x01FF_8000;

#[derive(Default)]
pub struct Harvest {
    /// Block starts already recorded since ITCM last changed.
    seen: HashSet<u32>,
    itcm_writes: u64,
    /// Snapshot hash -> (contents, entry points).
    pub snapshots: BTreeMap<u64, (Vec<u8>, BTreeSet<u32>)>,
}

/// A recorded snapshot, ready for analysis and code generation.
pub struct Extra {
    pub name: String,
    pub base: u32,
    pub data: Vec<u8>,
    pub entries: Vec<u32>,
}

impl Harvest {
    /// The interpreter is starting a block at `pc` (bit 0: Thumb) in ITCM.
    pub fn note(&mut self, pc: u32, itcm: &[u8], itcm_writes: u64) {
        if itcm_writes != self.itcm_writes {
            self.itcm_writes = itcm_writes;
            self.seen.clear();
        }
        if !self.seen.insert(pc) {
            return;
        }
        let hash = crate::runtime::fnv(itcm, crate::runtime::FNV_START);
        let entry = self.snapshots.entry(hash).or_insert_with(|| (itcm.to_vec(), BTreeSet::new()));
        entry.1.insert(pc);
    }

    pub fn entry_count(&self) -> usize {
        self.snapshots.values().map(|(_, e)| e.len()).sum()
    }

    /// Add what was recorded to `dir`, keeping what is already there.
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
        for (hash, (data, entries)) in &self.snapshots {
            let stem = dir.join(format!("itcm_{hash:016x}"));
            let bin = stem.with_extension("bin");
            if !bin.exists() {
                std::fs::write(&bin, data).map_err(|e| format!("can't write {}: {e}", bin.display()))?;
            }
            let list = stem.with_extension("entries");
            let mut all: BTreeSet<u32> = read_entries(&list);
            all.extend(entries);
            let text: String = all.iter().map(|e| format!("{e:08x}\n")).collect();
            std::fs::write(&list, text).map_err(|e| format!("can't write {}: {e}", list.display()))?;
        }
        Ok(())
    }
}

fn read_entries(path: &Path) -> BTreeSet<u32> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| u32::from_str_radix(l.trim(), 16).ok())
        .collect()
}

/// Everything recorded in `dir` (none if it doesn't exist).
pub fn load(dir: &Path) -> Vec<Extra> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut bins: Vec<_> = read.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "bin")).collect();
    bins.sort();
    let mut out = Vec::new();
    for bin in bins {
        let Ok(data) = std::fs::read(&bin) else { continue };
        let entries: Vec<u32> = read_entries(&bin.with_extension("entries")).into_iter().collect();
        if entries.is_empty() || data.len() != crate::bus::ITCM_SIZE {
            continue;
        }
        out.push(Extra { name: format!("rt{:03}", out.len()), base: ITCM_BASE, data, entries });
    }
    out
}
