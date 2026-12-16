//! The DS sound hardware the ARM7 drives: 16 channels (8- and 16-bit PCM, IMA-ADPCM, square
//! waves on channels 8-13, noise on 14-15), each with its own rate, volume and pan, mixed to
//! stereo at 32768 Hz.
//!
//! It follows the ARM7's clock: before the ARM7 touches a sound register the channels catch up
//! to that moment, so the "still playing" bits the game's sound driver polls are exact.

/// Bus ticks per second (the same clock as the rest of the emulation).
const CLOCK: u64 = 33_513_982;
pub const OUT_RATE: u64 = 32_768;
/// Most audio kept when nothing is taking it (headless runs without `--wav`).
const KEEP: usize = OUT_RATE as usize * 2;

const ADPCM_STEP: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118,
    130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060,
    1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484,
    7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const ADPCM_INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

#[derive(Default, Clone, Copy)]
struct Chan {
    active: bool,
    cnt: u32,
    sad: u32,
    /// Ticks per sample.
    period: u64,
    /// The channel was at sample `base_index` at tick `base_tick`.
    base_tick: u64,
    base_index: u64,
    loop_start: u64,
    total: u64,
    /// ADPCM decoder: the sample index it has decoded up to, and its state there.
    adpcm_at: u64,
    adpcm: (i32, i32),
    adpcm_loop: Option<(i32, i32)>,
    /// Noise generator state and the step it has reached.
    lfsr: u16,
    noise_at: u64,
    current: i16,
    /// ADPCM: the decoded value one sample before `adpcm_at` (for smoothing).
    adpcm_before: i32,
}

#[derive(Default)]
pub struct Spu {
    ch: [Chan; 16],
    /// Output samples (stereo, interleaved) not yet taken.
    pub out: std::collections::VecDeque<i16>,
    /// Keep everything (a WAV is being written) instead of only the last two seconds.
    pub capture: bool,
    /// Output samples generated so far.
    made: u64,
    master: u32,
}

fn cnt_of(io: &[u8], n: usize) -> u32 {
    let o = 0x400 + n * 16;
    u32::from_le_bytes([io[o], io[o + 1], io[o + 2], io[o + 3]])
}

fn word(io: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([io[o], io[o + 1], io[o + 2], io[o + 3]])
}

impl Spu {
    /// A register write (after it is stored in `io`): start, stop or retune channels.
    pub fn written(&mut self, io: &[u8], main: &[u8], a: u32, size: u32) {
        let reg = (a & 0x1FFF) as usize;
        if reg >= 0x500 {
            self.master = word(io, 0x500);
            return;
        }
        let n = (reg - 0x400) / 16;
        let field = (reg - 0x400) % 16;
        let cnt = cnt_of(io, n);
        let c = &mut self.ch[n];
        let now_tick = c.base_tick.max(self.made * CLOCK / OUT_RATE);
        let timer = u32::from(u16::from_le_bytes([io[0x400 + n * 16 + 8], io[0x400 + n * 16 + 9]]));
        let period = 2 * u64::from(0x1_0000 - timer.max(1));
        if field < 4 {
            let starting = cnt & (1 << 31) != 0 && !c.active;
            let stopping = cnt & (1 << 31) == 0 && c.active;
            c.cnt = cnt;
            if starting {
                *c = Chan { active: true, cnt, sad: word(io, 0x400 + n * 16 + 4) & 0x07FF_FFFC, period, base_tick: now_tick, lfsr: 0x7FFF, ..Chan::default() };
                let pnt = u64::from(u16::from_le_bytes([io[0x400 + n * 16 + 10], io[0x400 + n * 16 + 11]]));
                let len = u64::from(word(io, 0x400 + n * 16 + 12) & 0x3F_FFFF);
                let (loop_start, total) = match (cnt >> 29) & 3 {
                    0 => (pnt * 4, (pnt + len) * 4),
                    1 => (pnt * 2, (pnt + len) * 2),
                    2 => ((pnt * 4).saturating_sub(4) * 2, ((pnt + len) * 4).saturating_sub(4) * 2),
                    _ => (0, u64::MAX),
                };
                c.loop_start = loop_start;
                c.total = total.max(1);
                if (cnt >> 29) & 3 == 2 {
                    let o = c.sad as usize & (crate::bus::MAIN_SIZE - 1);
                    let h = main.get(o..o + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                    c.adpcm = (i32::from(h as i16), ((h >> 16) & 0x7F).min(88) as i32);
                }
            } else if stopping {
                c.active = false;
            }
        } else if (8..10).contains(&field) && c.active && period != c.period {
            // A new rate keeps the position reached so far.
            let index = c.base_index + now_tick.saturating_sub(c.base_tick) / c.period.max(1);
            c.base_index = index;
            c.base_tick = now_tick;
            c.period = period;
        }
        let _ = size;
    }

    /// SOUNDxCNT reads show whether the channel is still playing.
    pub fn read_reg(&self, io: &[u8], a: u32) -> u32 {
        let reg = (a & 0x1FFF) as usize;
        let v = word(io, reg);
        if reg < 0x500 && (reg - 0x400).is_multiple_of(16) {
            let n = (reg - 0x400) / 16;
            return (v & 0x7FFF_FFFF) | (u32::from(self.ch[n].active) << 31);
        }
        v
    }

    /// Generate output up to `now`. Sample data is read from main RAM.
    pub fn catch_up_with(&mut self, now: u64, main: &[u8]) {
        let target = now * OUT_RATE / CLOCK;
        while self.made < target {
            let t = self.made * CLOCK / OUT_RATE;
            let (l, r) = self.mix(t, main);
            self.out.push_back(l);
            self.out.push_back(r);
            self.made += 1;
        }
        if !self.capture && self.out.len() > KEEP * 2 {
            let extra = self.out.len() - KEEP * 2;
            self.out.drain(..extra);
        }
    }

    fn mix(&mut self, t: u64, main: &[u8]) -> (i16, i16) {
        // Channels run (and finish) even while the master output is off.
        let (mut left, mut right) = (0i64, 0i64);
        for (n, c) in self.ch.iter_mut().enumerate() {
            if !c.active {
                continue;
            }
            let mut index = c.base_index + t.saturating_sub(c.base_tick) / c.period.max(1);
            if index >= c.total {
                match (c.cnt >> 27) & 3 {
                    2 => {
                        c.active = false; // one-shot finished
                        continue;
                    }
                    _ => {
                        let span = (c.total - c.loop_start).max(1);
                        index = c.loop_start + (index - c.loop_start) % span;
                    }
                }
            }
            let raw = sample(c, n, index, main);
            let s = if (c.cnt >> 29) & 3 == 3 {
                raw // square waves and noise stay crisp
            } else {
                // Sampled sound: interpolate from the sample before to this one, by how far the
                // channel is through it (one sample of delay, inaudible). The DS's analogue
                // output smooths the steps that nearest-sample playback leaves.
                let before = match (c.cnt >> 29) & 3 {
                    2 => c.adpcm_before as i16,
                    _ if index > 0 && index != c.loop_start => sample(c, n, index - 1, main),
                    _ => raw,
                };
                let frac = (t.saturating_sub(c.base_tick) % c.period.max(1)) as i64;
                let span = i64::from(raw) - i64::from(before);
                (i64::from(before) + span * frac / c.period.max(1) as i64) as i16
            };
            let vol = i64::from(c.cnt & 0x7F);
            let shift = [0, 1, 2, 4][((c.cnt >> 8) & 3) as usize];
            let pan = i64::from((c.cnt >> 16) & 0x7F);
            let v = (i64::from(s) * vol) >> (7 + shift);
            left += v * (127 - pan) / 127;
            right += v * pan / 127;
        }
        if self.master & 0x8000 == 0 {
            return (0, 0);
        }
        let master = i64::from(self.master & 0x7F);
        let scale = |x: i64| ((x * master / 127) / 2).clamp(-32768, 32767) as i16;
        (scale(left), scale(right))
    }
}

fn byte_at(main: &[u8], a: u32) -> u8 {
    if a >> 24 == 0x02 { main[a as usize & (crate::bus::MAIN_SIZE - 1)] } else { 0 }
}

/// Sample `index` of channel `n`.
fn sample(c: &mut Chan, n: usize, index: u64, main: &[u8]) -> i16 {
    match (c.cnt >> 29) & 3 {
        0 => (i16::from(byte_at(main, c.sad.wrapping_add(index as u32)) as i8)) << 8,
        1 => {
            let a = c.sad.wrapping_add((index * 2) as u32);
            i16::from_le_bytes([byte_at(main, a), byte_at(main, a + 1)])
        }
        2 => {
            // Decode forward from where the decoder stands (restarting at the loop point).
            if index < c.adpcm_at
                && let Some(state) = c.adpcm_loop
            {
                c.adpcm = state;
                c.adpcm_at = c.loop_start;
            }
            while c.adpcm_at < index {
                if c.adpcm_at == c.loop_start && c.adpcm_loop.is_none() {
                    c.adpcm_loop = Some(c.adpcm);
                }
                let i = c.adpcm_at;
                let b = byte_at(main, c.sad.wrapping_add(4 + (i / 2) as u32));
                let nibble = i32::from(if i & 1 == 0 { b & 15 } else { b >> 4 });
                let (pred, idx) = c.adpcm;
                c.adpcm_before = pred;
                let step = ADPCM_STEP[idx as usize];
                let mut diff = step >> 3;
                if nibble & 1 != 0 {
                    diff += step >> 2;
                }
                if nibble & 2 != 0 {
                    diff += step >> 1;
                }
                if nibble & 4 != 0 {
                    diff += step;
                }
                let pred = if nibble & 8 != 0 { (pred - diff).max(-0x7FFF) } else { (pred + diff).min(0x7FFF) };
                c.adpcm = (pred, (idx + ADPCM_INDEX[(nibble & 7) as usize]).clamp(0, 88));
                c.adpcm_at += 1;
            }
            c.adpcm.0 as i16
        }
        _ => {
            if (8..14).contains(&n) {
                let duty = u64::from((c.cnt >> 24) & 7);
                if duty == 7 || index % 8 <= duty { 0x7FFF } else { -0x7FFF }
            } else if n >= 14 {
                while c.noise_at < index {
                    if c.lfsr & 1 != 0 {
                        c.lfsr = (c.lfsr >> 1) ^ 0x6000;
                        c.current = -0x7FFF;
                    } else {
                        c.lfsr >>= 1;
                        c.current = 0x7FFF;
                    }
                    c.noise_at += 1;
                }
                c.current
            } else {
                0
            }
        }
    }
}
