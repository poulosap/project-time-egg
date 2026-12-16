//! Function discovery and code coverage for the ARM9 side of a DS ROM.
//!
//! The ARM9's address space is a set of segments: the static binary, its autoload sections
//! (ITCM and DTCM copies) and every overlay. Overlays share addresses with each other, so code
//! in an overlay sees the static segments plus itself, never another overlay.
//!
//! Discovery runs in stages, each one only adding to the last, so the report can say how much
//! each kind of evidence found:
//! 1. `seeds`: the entry point and each overlay's static initialisers, then every direct call
//!    and branch reachable from them (and the jump tables they use).
//! 2. `pointers`: literal-pool words the found code loads that point at code.
//! 3. `data`: aligned words anywhere outside found code that point at plausible function starts.
//! 4. `prologues`: function prologues (register saves) in the gaps that remain.
//!
//! Stages 2–4 are guesses, so a function they suggest is kept only if it decodes cleanly and
//! doesn't overlap code or data already found.

use crate::decode::{self, Flow, Insn, Mode, TableKind};
use crate::rom::{Rom, le16, le32};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SegKind {
    Static,
    Autoload,
    Overlay(u32),
}

#[derive(Debug, Clone)]
pub struct Segment {
    pub name: String,
    pub base: u32,
    pub data: Vec<u8>,
    pub kind: SegKind,
}

impl Segment {
    pub fn contains(&self, addr: u32) -> bool {
        addr >= self.base && ((addr - self.base) as usize) < self.data.len()
    }
    pub fn end(&self) -> u32 {
        self.base.wrapping_add(self.data.len() as u32)
    }
    fn word(&self, addr: u32) -> Option<u32> {
        le32(&self.data, addr.checked_sub(self.base)? as usize)
    }
    fn half(&self, addr: u32) -> Option<u16> {
        le16(&self.data, addr.checked_sub(self.base)? as usize)
    }
    fn is_static(&self) -> bool {
        !matches!(self.kind, SegKind::Overlay(_))
    }
}

/// The ARM9 address space of a ROM: static binary, autoloads, then overlays.
pub fn arm9_segments(rom: &Rom) -> Vec<Segment> {
    let b = &rom.arm9;
    let static_len = (b.static_end().wrapping_sub(b.ram_addr) as usize).min(b.image.len());
    let mut segs = vec![Segment {
        name: "arm9".into(),
        base: b.ram_addr,
        data: b.image[..static_len].to_vec(),
        kind: SegKind::Static,
    }];
    for (n, a) in b.autoloads.iter().enumerate() {
        let start = a.image_offset.min(b.image.len());
        let end = start.saturating_add(a.size as usize).min(b.image.len());
        let name = match a.dest >> 24 {
            0x01 => "itcm".to_string(),
            0x02 if a.dest >= 0x027C_0000 => "dtcm".to_string(),
            _ => format!("autoload{n}"),
        };
        segs.push(Segment { name, base: a.dest, data: b.image[start..end].to_vec(), kind: SegKind::Autoload });
    }
    for o in &rom.arm9_overlays {
        let len = (o.ram_size as usize).min(o.image.len());
        segs.push(Segment {
            name: format!("ov{:03}", o.id),
            base: o.ram_addr,
            data: o.image[..len].to_vec(),
            kind: SegKind::Overlay(o.id),
        });
    }
    segs
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Origin {
    Entry,
    StaticInit,
    Call,
    TailCall,
    OverlayCall,
    Pointer,
    DataPointer,
    Prologue,
    /// The first instruction of a gap that reads like ARM code: leaf functions with no
    /// register save, reached only through tables we haven't decoded.
    Gap,
}

impl Origin {
    /// Origins that are guesses: their functions must decode cleanly without overlapping.
    fn is_guess(self) -> bool {
        matches!(self, Origin::OverlayCall | Origin::Pointer | Origin::DataPointer | Origin::Prologue | Origin::Gap)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Function {
    pub segment: String,
    pub addr: u32,
    pub mode: Mode,
    pub origin: Origin,
    pub insns: u32,
    pub code_bytes: u32,
    pub calls: Vec<u32>,
    /// The function is only a `bx rN`: a call veneer used to call through a register.
    pub veneer: bool,
    /// Instructions as (address, length), in address order.
    #[serde(skip)]
    pub body: Vec<(u32, u8)>,
    /// Block starts the function can be entered at (entry first).
    #[serde(skip)]
    pub labels: Vec<u32>,
    /// The function calls memory that holds no code when the game starts. Seen around
    /// encrypted blocks that copy protection decrypts in place, so statically they decode as
    /// junk; these must run under the interpreter.
    pub suspect: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Unresolved {
    pub segment: String,
    pub addr: u32,
    pub mode: Mode,
    pub kind: &'static str,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Coverage {
    pub total_bytes: u64,
    pub code_bytes: u64,
    pub data_bytes: u64,
}

impl Coverage {
    pub fn code_pct(&self) -> f64 {
        pct(self.code_bytes, self.total_bytes)
    }
    pub fn known_pct(&self) -> f64 {
        pct(self.code_bytes + self.data_bytes, self.total_bytes)
    }
}

fn pct(n: u64, d: u64) -> f64 {
    if d == 0 { 0.0 } else { n as f64 * 100.0 / d as f64 }
}

#[derive(Debug, Clone, Serialize)]
pub struct StageResult {
    pub stage: &'static str,
    pub functions: usize,
    pub coverage: Coverage,
}

#[derive(Debug, Clone, Serialize)]
pub struct SegmentReport {
    pub name: String,
    pub base: u32,
    pub size: u32,
    pub functions: usize,
    pub coverage: Coverage,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Counts {
    pub direct_calls: u64,
    /// Calls from static code to an address that only overlays cover: which one runs depends on
    /// what is loaded, so the runtime decides.
    pub overlay_space_calls: u64,
    /// Calls outside every segment (BIOS, or code the game builds at run time).
    pub external_calls: u64,
    pub jump_tables_resolved: u64,
    pub jump_table_cases: u64,
    pub register_jumps_resolved: u64,
    pub guesses_rejected: u64,
    /// Functions that call memory holding no code at start-up: likely decrypted at run time.
    pub suspect_functions: u64,
    /// Trusted code that overlaps other code or data at a different alignment.
    pub conflicts: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Analysis {
    pub stages: Vec<StageResult>,
    /// The largest stretches nothing claimed, largest first.
    pub gaps: Vec<Gap>,
    pub segments: Vec<SegmentReport>,
    pub counts: Counts,
    pub functions: Vec<Function>,
    pub unresolved: Vec<Unresolved>,
    pub external_targets: BTreeMap<u32, u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Gap {
    #[serde(skip)]
    seg: usize,
    pub segment: String,
    pub addr: u32,
    pub len: u32,
    /// Share of the gap's aligned words that read as unconditional ARM instructions (top nibble
    /// 0xE). Data rarely scores high; missed ARM code usually scores above 60%.
    pub arm_like_pct: f64,
    /// Share of halfwords that are Thumb `push`, `pop` or `bx lr`: a sign of missed Thumb code.
    pub thumb_marks: u32,
}

const UNKNOWN: u8 = 0;
const CODE: u8 = 1;
const DATA: u8 = 2;

#[derive(Default)]
struct Walk {
    /// Where straight-line runs start: the entry, branch targets, table cases, call returns.
    labels: Vec<u32>,
    insns: BTreeMap<u32, u8>,
    data: BTreeMap<u32, u8>,
    calls: Vec<(u32, Mode, Origin)>,
    literals: Vec<u32>,
    unresolved: Vec<(u32, &'static str)>,
    jump_tables: u64,
    jump_table_cases: u64,
    register_jumps: u64,
    veneer: bool,
    return_points: Vec<u32>,
}

struct Analyzer<'a> {
    segs: &'a [Segment],
    claims: Vec<Vec<u8>>,
    starts: Vec<BTreeMap<u32, u8>>,
    funcs: BTreeMap<(usize, u32), Function>,
    queue: VecDeque<(usize, u32, Mode, Origin)>,
    seen: HashSet<(usize, u32)>,
    unresolved: Vec<Unresolved>,
    literals: Vec<(usize, u32)>,
    external: BTreeMap<u32, u64>,
    counts: Counts,
}

impl<'a> Analyzer<'a> {
    fn new(segs: &'a [Segment]) -> Self {
        Analyzer {
            segs,
            claims: segs.iter().map(|s| vec![UNKNOWN; s.data.len()]).collect(),
            starts: segs.iter().map(|_| BTreeMap::new()).collect(),
            funcs: BTreeMap::new(),
            queue: VecDeque::new(),
            seen: HashSet::new(),
            unresolved: Vec::new(),
            literals: Vec::new(),
            external: BTreeMap::new(),
            counts: Counts::default(),
        }
    }

    fn statics(&self) -> impl Iterator<Item = usize> + '_ {
        self.segs.iter().enumerate().filter(|(_, s)| s.is_static()).map(|(i, _)| i)
    }

    /// Segments that hold `addr` as seen from code in segment `from`.
    fn resolve(&self, from: usize, addr: u32) -> Target {
        if self.segs[from].contains(addr) {
            return Target::Seg(from);
        }
        if let Some(i) = self.statics().find(|&i| self.segs[i].contains(addr)) {
            return Target::Seg(i);
        }
        let overlays: Vec<usize> = (0..self.segs.len())
            .filter(|&i| !self.segs[i].is_static() && self.segs[i].contains(addr))
            .collect();
        if overlays.is_empty() { Target::External } else { Target::Overlays(overlays) }
    }

    fn enqueue(&mut self, seg: usize, addr: u32, mode: Mode, origin: Origin) {
        let addr = if mode == Mode::Thumb { addr & !1 } else { addr & !3 };
        if self.seen.insert((seg, addr)) {
            self.queue.push_back((seg, addr, mode, origin));
        }
    }

    fn call(&mut self, from: usize, target: u32, mode: Mode, origin: Origin) {
        match self.resolve(from, target) {
            Target::Seg(s) => {
                self.counts.direct_calls += 1;
                self.enqueue(s, target, mode, origin);
            }
            Target::Overlays(list) => {
                self.counts.overlay_space_calls += 1;
                for s in list {
                    self.enqueue(s, target, mode, Origin::OverlayCall);
                }
            }
            Target::External => {
                self.counts.external_calls += 1;
                *self.external.entry(target).or_default() += 1;
            }
        }
    }

    fn decode_at(&self, seg: usize, pc: u32, mode: Mode) -> Option<Insn> {
        let s = &self.segs[seg];
        match mode {
            Mode::Arm => s.word(pc).map(|w| decode::decode_arm(w, pc)),
            Mode::Thumb => s.half(pc).map(|h| decode::decode_thumb(h, s.half(pc + 2), pc)),
        }
    }

    /// Read a word that code in `seg` can see.
    fn read_word(&self, seg: usize, addr: u32) -> Option<u32> {
        match self.resolve(seg, addr) {
            Target::Seg(s) => self.segs[s].word(addr),
            _ => None,
        }
    }

    fn walk(&self, seg: usize, entry: u32, mode: Mode) -> Result<Walk, u32> {
        let s = &self.segs[seg];
        let mut w = Walk::default();
        let mut blocks = vec![entry];
        let mut block_starts = HashSet::new();
        let step: u32 = if mode == Mode::Arm { 4 } else { 2 };
        while let Some(start) = blocks.pop() {
            if !block_starts.insert(start) {
                continue;
            }
            let mut pc = start;
            let mut regs: [Option<u32>; 16] = [None; 16];
            let mut recent: Vec<Insn> = Vec::new();
            loop {
                if w.insns.contains_key(&pc) {
                    break;
                }
                if !s.contains(pc) || w.data.range(pc.saturating_sub(3)..=pc).any(|(&a, &l)| a + u32::from(l) > pc) {
                    return Err(pc);
                }
                let insn = self.decode_at(seg, pc, mode).ok_or(pc)?;
                if matches!(insn.flow, Flow::Invalid) {
                    return Err(pc);
                }
                w.insns.insert(pc, insn.len);
                for (r, value) in regs.iter_mut().enumerate() {
                    if insn.writes & (1 << r) != 0 {
                        *value = None;
                    }
                }
                if let Some((pool, rd)) = insn.literal {
                    w.data.insert(pool, 4);
                    let value = self.read_word(seg, pool);
                    if let Some(v) = value {
                        w.literals.push(v);
                    }
                    regs[rd as usize] = value;
                }
                let linked = recent.last().is_some_and(|p| p.links);
                let next = pc.wrapping_add(u32::from(insn.len));
                let mut fall = true;
                match insn.flow {
                    Flow::Next | Flow::Invalid => {}
                    Flow::Branch { target, cond } => {
                        let outside = !s.contains(target) || (mode == Mode::Arm && target < entry && !cond);
                        if outside {
                            w.calls.push((target, mode, Origin::TailCall));
                        } else {
                            blocks.push(target);
                        }
                        fall = cond;
                    }
                    Flow::Call { target, mode: m, cond: _ } => {
                        w.calls.push((target, m, Origin::Call));
                        w.return_points.push(next);
                    }
                    Flow::Return { cond } => fall = cond,
                    Flow::IndirectJump { reg, cond } | Flow::IndirectCall { reg, cond } => {
                        let is_call = matches!(insn.flow, Flow::IndirectCall { .. }) || linked;
                        if reg == Some(15) && mode == Mode::Thumb {
                            w.calls.push(((pc + 4) & !3, Mode::Arm, Origin::TailCall));
                        } else if let Some(v) = reg.and_then(|r| regs[r as usize]) {
                            w.register_jumps += 1;
                            let m = if v & 1 != 0 { Mode::Thumb } else { Mode::Arm };
                            w.calls.push((v, m, if is_call { Origin::Call } else { Origin::TailCall }));
                        } else if pc == entry && reg.is_some() && !is_call {
                            w.veneer = true;
                        } else {
                            w.unresolved.push((pc, if is_call { "indirect call" } else { "indirect jump" }));
                        }
                        fall = is_call || cond;
                    }
                    Flow::JumpTable { kind, index, cond } => {
                        match self.jump_table(seg, pc, kind, index, &recent) {
                            Some((cases, data)) => {
                                w.jump_tables += 1;
                                w.jump_table_cases += cases.len() as u64;
                                for (a, l) in data {
                                    w.data.insert(a, l);
                                }
                                blocks.extend(cases);
                            }
                            None => w.unresolved.push((pc, "jump table")),
                        }
                        fall = cond;
                    }
                }
                recent.push(insn);
                if !fall {
                    break;
                }
                pc = next;
                debug_assert_eq!(pc % step, 0);
            }
        }
        let mut labels: Vec<u32> = block_starts.into_iter().chain(w.return_points.iter().copied()).filter(|a| w.insns.contains_key(a)).collect();
        labels.sort_unstable();
        labels.dedup();
        w.labels = labels;
        // A literal pool that sits inside the code just walked means the walk went wrong.
        for (&a, &l) in &w.data {
            if (a..a + u32::from(l)).any(|b| w.insns.range(b.saturating_sub(3)..=b).any(|(&i, &il)| i + u32::from(il) > b)) {
                return Err(a);
            }
        }
        Ok(w)
    }

    /// Case targets and table data for a jump table at `pc`, bounded by the nearest earlier
    /// `cmp` against an immediate.
    fn jump_table(&self, seg: usize, pc: u32, kind: TableKind, index: u8, recent: &[Insn]) -> Option<JumpTable> {
        let s = &self.segs[seg];
        let bound = recent.iter().rev().take(8).find_map(|i| match (kind, i.cmp_imm) {
            (TableKind::ThumbAddPc, Some((_, imm))) => Some(imm),
            (_, Some((r, imm))) if r == index => Some(imm),
            _ => None,
        })?;
        let n = bound.checked_add(1).filter(|&n| n <= 512)?;
        let mut cases = Vec::new();
        let mut data = Vec::new();
        match kind {
            TableKind::AddPc => {
                for i in 0..n {
                    let a = pc + 8 + i * 4;
                    if !s.contains(a) {
                        return None;
                    }
                    cases.push(a);
                }
            }
            TableKind::LdrPc => {
                for i in 0..n {
                    let a = pc + 8 + i * 4;
                    let t = s.word(a)?;
                    if !s.contains(t) || t & 1 != 0 {
                        return None;
                    }
                    data.push((a, 4));
                    cases.push(t);
                }
            }
            TableKind::ThumbAddPc => {
                let base = pc + 4;
                for i in 0..n {
                    let a = base + i * 2;
                    let off = s.half(a)?;
                    let t = base.wrapping_add(i32::from(off as i16) as u32);
                    if !s.contains(t) || t & 1 != 0 || t < base + n * 2 {
                        return None;
                    }
                    data.push((a, 2));
                    cases.push(t);
                }
            }
        }
        Some((cases, data))
    }

    fn conflicts(&self, seg: usize, w: &Walk) -> u64 {
        let claims = &self.claims[seg];
        let starts = &self.starts[seg];
        let base = self.segs[seg].base;
        let mut n = 0;
        for (&a, &l) in &w.insns {
            let o = (a - base) as usize;
            let clash = (o..o + l as usize).any(|b| claims.get(b).is_some_and(|&c| c == DATA))
                || (claims.get(o..o + l as usize).is_some_and(|c| c.contains(&CODE)) && starts.get(&a) != Some(&l));
            n += u64::from(clash);
        }
        for (&a, &l) in &w.data {
            if let Some(o) = a.checked_sub(base).map(|o| o as usize) {
                n += u64::from((o..o + l as usize).any(|b| claims.get(b).is_some_and(|&c| c == CODE)));
            }
        }
        n
    }

    fn commit(&mut self, seg: usize, addr: u32, mode: Mode, origin: Origin, w: Walk) {
        let base = self.segs[seg].base;
        let mut code_bytes = 0;
        for (&a, &l) in &w.insns {
            self.starts[seg].insert(a, l);
            let o = (a - base) as usize;
            for c in self.claims[seg].iter_mut().skip(o).take(l as usize) {
                if *c != DATA {
                    *c = CODE;
                }
            }
            code_bytes += u32::from(l);
        }
        for (&a, &l) in &w.data {
            if let Some(d) = self.segs.get(seg).filter(|s| s.contains(a)) {
                let o = (a - d.base) as usize;
                for c in self.claims[seg].iter_mut().skip(o).take(l as usize) {
                    if *c == UNKNOWN {
                        *c = DATA;
                    }
                }
            }
        }
        let mut calls = Vec::new();
        for &(t, m, o) in &w.calls {
            calls.push(t);
            self.call(seg, t, m, o);
        }
        for &(a, kind) in &w.unresolved {
            self.unresolved.push(Unresolved { segment: self.segs[seg].name.clone(), addr: a, mode, kind });
        }
        self.literals.extend(w.literals.iter().map(|&v| (seg, v)));
        self.counts.jump_tables_resolved += w.jump_tables;
        self.counts.jump_table_cases += w.jump_table_cases;
        self.counts.register_jumps_resolved += w.register_jumps;
        self.funcs.insert(
            (seg, addr),
            Function {
                segment: self.segs[seg].name.clone(),
                addr,
                mode,
                origin,
                insns: w.insns.len() as u32,
                code_bytes,
                calls,
                veneer: w.veneer,
                suspect: false,
                body: w.insns.iter().map(|(&a, &l)| (a, l)).collect(),
                labels: std::iter::once(addr).chain(w.labels.iter().copied().filter(|&l| l != addr)).collect(),
            },
        );
    }

    fn drain(&mut self) {
        while let Some((seg, addr, mode, origin)) = self.queue.pop_front() {
            if self.funcs.contains_key(&(seg, addr)) {
                continue;
            }
            if origin == Origin::OverlayCall || origin == Origin::Pointer && mode == Mode::Arm {
                let word = self.segs[seg].word(addr).unwrap_or(0);
                if !decode::looks_like_entry(word, mode) {
                    self.counts.guesses_rejected += 1;
                    continue;
                }
            }
            match self.walk(seg, addr, mode) {
                Ok(w) => {
                    let clashes = self.conflicts(seg, &w);
                    if clashes > 0 && origin.is_guess() {
                        self.counts.guesses_rejected += 1;
                        // Let a later, better-evidenced visit try again.
                        self.seen.remove(&(seg, addr));
                        continue;
                    }
                    self.counts.conflicts += clashes;
                    self.commit(seg, addr, mode, origin, w);
                }
                Err(_) => {
                    if origin.is_guess() {
                        self.counts.guesses_rejected += 1;
                        self.seen.remove(&(seg, addr));
                    } else {
                        self.unresolved.push(Unresolved {
                            segment: self.segs[seg].name.clone(),
                            addr,
                            mode,
                            kind: "does not decode",
                        });
                    }
                }
            }
        }
    }

    fn is_unknown(&self, seg: usize, addr: u32, len: u32) -> bool {
        let o = (addr - self.segs[seg].base) as usize;
        self.claims[seg].get(o..o + len as usize).is_some_and(|c| c.iter().all(|&x| x == UNKNOWN))
    }

    /// Seed a code pointer found in a literal pool or in data.
    fn pointer(&mut self, from: usize, value: u32, origin: Origin) {
        let mode = if value & 1 != 0 { Mode::Thumb } else { Mode::Arm };
        let addr = value & !1;
        if mode == Mode::Arm && addr & 3 != 0 {
            return;
        }
        let Target::Seg(seg) = self.resolve(from, addr) else { return };
        if self.funcs.contains_key(&(seg, addr)) || !self.is_unknown(seg, addr, 2) {
            return;
        }
        if origin == Origin::DataPointer {
            let word = self.segs[seg].word(addr).unwrap_or(0);
            if !decode::looks_like_entry(word, mode) {
                return;
            }
        }
        self.enqueue(seg, addr, mode, origin);
    }

    fn stage_pointers(&mut self) {
        loop {
            let lits = std::mem::take(&mut self.literals);
            if lits.is_empty() {
                break;
            }
            for (seg, v) in lits {
                self.pointer(seg, v, Origin::Pointer);
            }
            self.drain();
        }
    }

    fn stage_data(&mut self) {
        for seg in 0..self.segs.len() {
            let s = &self.segs[seg];
            let words: Vec<u32> = (0..s.data.len() / 4)
                .map(|i| s.base + i as u32 * 4)
                .filter(|&a| self.claims[seg][(a - s.base) as usize] == UNKNOWN)
                .filter_map(|a| s.word(a))
                .collect();
            for v in words {
                self.pointer(seg, v, Origin::DataPointer);
            }
        }
        self.drain();
        self.stage_pointers();
    }

    fn stage_prologues(&mut self) {
        for seg in 0..self.segs.len() {
            let s = &self.segs[seg];
            let mut cands = Vec::new();
            for o in (0..s.data.len().saturating_sub(3)).step_by(2) {
                let a = s.base + o as u32;
                if self.claims[seg][o] != UNKNOWN || (o > 0 && self.claims[seg][o - 1] == UNKNOWN && o % 4 != 0) {
                    continue;
                }
                let word = s.word(a).unwrap_or(0);
                if o % 4 == 0 && word & 0xFFFF_4000 == 0xE92D_4000 {
                    cands.push((a, Mode::Arm));
                } else if word & 0xFF00 == 0xB500 {
                    cands.push((a, Mode::Thumb));
                }
            }
            for (a, m) in cands {
                if self.is_unknown(seg, a, 2) {
                    self.enqueue(seg, a, m, Origin::Prologue);
                    self.drain();
                }
            }
        }
        self.stage_pointers();
    }

    fn stage_gaps(&mut self) {
        for _round in 0..32 {
            let before = self.funcs.len();
            for g in self.gaps(usize::MAX) {
                if g.arm_like_pct < 60.0 || g.len < 8 {
                    continue;
                }
                let s = &self.segs[g.seg];
                let first = (g.addr + 3) & !3;
                let start = (first..(first + 16).min(g.addr + g.len))
                    .step_by(4)
                    .find(|&a| s.word(a).is_some_and(|w| w >> 28 == 0xE));
                if let Some(a) = start {
                    self.enqueue(g.seg, a, Mode::Arm, Origin::Gap);
                }
            }
            self.drain();
            self.stage_pointers();
            if self.funcs.len() == before {
                break;
            }
        }
    }

    fn coverage(&self, only: Option<usize>) -> Coverage {
        let mut c = Coverage::default();
        for (i, claims) in self.claims.iter().enumerate() {
            if only.is_some_and(|o| o != i) {
                continue;
            }
            c.total_bytes += claims.len() as u64;
            c.code_bytes += claims.iter().filter(|&&x| x == CODE).count() as u64;
            c.data_bytes += claims.iter().filter(|&&x| x == DATA).count() as u64;
        }
        c
    }

    fn gaps(&self, keep: usize) -> Vec<Gap> {
        let mut out = Vec::new();
        for (i, claims) in self.claims.iter().enumerate() {
            let s = &self.segs[i];
            let mut o = 0;
            while o < claims.len() {
                if claims[o] != UNKNOWN {
                    o += 1;
                    continue;
                }
                let start = o;
                while o < claims.len() && claims[o] == UNKNOWN {
                    o += 1;
                }
                if o - start < 16 {
                    continue;
                }
                let first = (start + 3) & !3;
                let words: Vec<u32> = (first..o.saturating_sub(3)).step_by(4).filter_map(|x| le32(&s.data, x)).collect();
                let arm = words.iter().filter(|&&w| w >> 28 == 0xE).count();
                let thumb_marks = ((start + 1) & !1..o.saturating_sub(1))
                    .step_by(2)
                    .filter_map(|x| le16(&s.data, x))
                    .filter(|&h| h & 0xFE00 == 0xB400 || h & 0xFE00 == 0xBC00 || h == 0x4770)
                    .count() as u32;
                out.push(Gap {
                    seg: i,
                    segment: s.name.clone(),
                    addr: s.base + start as u32,
                    len: (o - start) as u32,
                    arm_like_pct: pct(arm as u64, words.len() as u64),
                    thumb_marks,
                });
            }
        }
        out.sort_by_key(|g| std::cmp::Reverse(g.len));
        out.truncate(keep);
        out
    }

    fn snapshot(&self, stage: &'static str) -> StageResult {
        StageResult { stage, functions: self.funcs.len(), coverage: self.coverage(None) }
    }
}

/// A resolved jump table: case addresses, and the table's own bytes as `(address, length)`.
type JumpTable = (Vec<u32>, Vec<(u32, u8)>);

enum Target {
    Seg(usize),
    Overlays(Vec<usize>),
    External,
}

/// Map the ARM9 code of `rom`.
pub fn analyse(rom: &Rom) -> Analysis {
    analyse_with(rom, &[])
}

/// The ROM's code plus code recorded while the game ran (see `harvest`): each recording is an
/// extra overlay-like segment, explored from the block starts that were seen.
pub fn analyse_with(rom: &Rom, extras: &[crate::harvest::Extra]) -> Analysis {
    let segs = segments_with(rom, extras);
    let seeds: Vec<(String, u32)> = extras.iter().flat_map(|x| x.entries.iter().map(|&e| (x.name.clone(), e))).collect();
    analyse_segments(&segs, rom.arm9.entry, &rom.arm9_overlays_inits(), &seeds)
}

/// The ARM9 segments plus recorded ones.
pub fn segments_with(rom: &Rom, extras: &[crate::harvest::Extra]) -> Vec<Segment> {
    let mut segs = arm9_segments(rom);
    for (i, x) in extras.iter().enumerate() {
        segs.push(Segment { name: x.name.clone(), base: x.base, data: x.data.clone(), kind: SegKind::Overlay(1_000_000 + i as u32) });
    }
    segs
}

impl Rom {
    /// Each overlay's static initialiser functions, as `(overlay id, address)`.
    pub fn arm9_overlays_inits(&self) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        for o in &self.arm9_overlays {
            let mut a = o.static_init_start;
            while a.wrapping_add(4) <= o.static_init_end && a >= o.ram_addr {
                if let Some(p) = le32(&o.image, (a - o.ram_addr) as usize).filter(|&p| p != 0) {
                    out.push((o.id, p));
                }
                a = a.wrapping_add(4);
            }
        }
        out
    }
}

/// Map code in a prepared address space, starting from `entry` (ARM) and the given overlay
/// initialisers.
pub fn analyse_segments(segs: &[Segment], entry: u32, inits: &[(u32, u32)], seeds: &[(String, u32)]) -> Analysis {
    let mut a = Analyzer::new(segs);
    if let Some(s) = segs.iter().position(|s| s.contains(entry)) {
        a.enqueue(s, entry, Mode::Arm, Origin::Entry);
    }
    for &(id, p) in inits {
        if let Some(s) = segs.iter().position(|s| s.kind == SegKind::Overlay(id) && s.contains(p & !1)) {
            a.enqueue(s, p, if p & 1 != 0 { Mode::Thumb } else { Mode::Arm }, Origin::StaticInit);
        }
    }
    for (name, p) in seeds {
        if let Some(s) = segs.iter().position(|s| &s.name == name && s.contains(p & !1)) {
            a.enqueue(s, *p, if p & 1 != 0 { Mode::Thumb } else { Mode::Arm }, Origin::Entry);
        }
    }
    a.drain();
    let mut stages = vec![a.snapshot("seeds")];
    a.stage_pointers();
    stages.push(a.snapshot("pointers"));
    a.stage_data();
    stages.push(a.snapshot("data"));
    a.stage_prologues();
    stages.push(a.snapshot("prologues"));
    a.stage_gaps();
    stages.push(a.snapshot("gaps"));

    // Flag functions that call into memory with no code at start-up (see `Function::suspect`).
    let external = a.external.clone();
    let mut suspect = 0;
    for f in a.funcs.values_mut() {
        if f.calls.iter().any(|c| external.contains_key(c)) {
            f.suspect = true;
            suspect += 1;
        }
    }
    a.counts.suspect_functions = suspect;

    let segments = segs
        .iter()
        .enumerate()
        .map(|(i, s)| SegmentReport {
            name: s.name.clone(),
            base: s.base,
            size: s.data.len() as u32,
            functions: a.funcs.keys().filter(|k| k.0 == i).count(),
            coverage: a.coverage(Some(i)),
        })
        .collect();
    Analysis {
        gaps: a.gaps(200),
        stages,
        segments,
        counts: a.counts.clone(),
        functions: a.funcs.into_values().collect(),
        unresolved: a.unresolved,
        external_targets: a.external,
    }
}
