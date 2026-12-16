//! Where code last started, per CPU, for diagnostic reports (the app's `diag`).

/// The last `len` places each CPU started running code: address, Thumb, and whether it was
/// recompiled code or the interpreter.
pub struct History {
    buf: Vec<u64>,
    pos: usize,
    count: u64,
}

impl History {
    /// `len` is rounded up to a power of two.
    pub fn new(len: usize) -> Box<History> {
        Box::new(History { buf: vec![0; len.max(16).next_power_of_two()], pos: 0, count: 0 })
    }

    #[inline]
    pub fn push(&mut self, pc: u32, thumb: bool, native: bool) {
        self.buf[self.pos] = u64::from(pc) | (u64::from(thumb) << 32) | (u64::from(native) << 33);
        self.pos = (self.pos + 1) & (self.buf.len() - 1);
        self.count += 1;
    }

    /// Oldest first.
    pub fn recent(&self) -> Vec<u64> {
        let n = self.buf.len();
        if self.count < n as u64 {
            return self.buf[..self.pos].to_vec();
        }
        self.buf[self.pos..].iter().chain(&self.buf[..self.pos]).copied().collect()
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_keeps_the_newest() {
        let mut h = History::new(16);
        for pc in 0..20u32 {
            h.push(pc * 4, false, pc % 2 == 0);
        }
        let r = h.recent();
        assert_eq!(r.len(), 16);
        assert_eq!(r[0] as u32, 4 * 4);
        assert_eq!(*r.last().unwrap() as u32, 19 * 4);
    }
}
