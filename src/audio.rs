//! Sound out of the speakers, through the Windows wave-out API: the mixer's 32768 Hz stereo
//! samples go into a ring of small buffers that the system plays in turn.

#![allow(unsafe_code)]

use std::collections::VecDeque;
use windows_sys::Win32::Media::Audio::{
    CALLBACK_NULL, HWAVEOUT, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, waveOutClose, waveOutOpen, waveOutPrepareHeader,
    waveOutReset, waveOutUnprepareHeader, waveOutWrite,
};

/// Stereo frames per buffer (about 16 ms), and how many buffers can be queued.
pub const FRAMES: usize = 512;
const BUFFERS: usize = 16;
/// Buffers of silence queued at the start (the game then fills the queue to `TARGET`).
const CUSHION: usize = 1;
/// How much sound to keep queued (stereo frames, about 62 ms: less delay between an action
/// and its sound). The frame clock is nudged to
/// keep the queue near this level.
pub const TARGET: usize = FRAMES * 4;
/// Below this (about 31 ms), frames run back to back to refill the queue.
pub const LOW: usize = FRAMES * 2;
/// Most audio kept waiting (a quarter-second): beyond that the oldest is dropped, so sound
/// never lags the picture.
const MAX_PENDING: usize = crate::sound::OUT_RATE as usize / 4 * 2;
/// WAVEHDR flag: the system still holds this buffer.
const WHDR_INQUEUE: u32 = 0x10;

pub struct Output {
    dev: HWAVEOUT,
    /// Allocated once at full size and never resized: the system keeps pointers into it.
    headers: Vec<WAVEHDR>,
    buffers: Vec<Box<[i16]>>,
    pending: VecDeque<i16>,
}

impl Output {
    /// Open the default sound device, or `None` if there isn't one.
    pub fn open() -> Option<Output> {
        let rate = crate::sound::OUT_RATE as u32;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 2,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut dev: HWAVEOUT = 0;
        // SAFETY: `dev` and `format` are valid for the call; no callback is used.
        let r = unsafe { waveOutOpen(&mut dev, WAVE_MAPPER, &format, 0, 0, CALLBACK_NULL) };
        if r != 0 {
            return None;
        }
        let mut buffers: Vec<Box<[i16]>> = (0..BUFFERS).map(|_| vec![0i16; FRAMES * 2].into_boxed_slice()).collect();
        let headers: Vec<WAVEHDR> = buffers
            .iter_mut()
            .map(|data| WAVEHDR {
                lpData: data.as_mut_ptr().cast(),
                dwBufferLength: (FRAMES * 4) as u32,
                dwBytesRecorded: 0,
                dwUser: 0,
                dwFlags: 0,
                dwLoops: 0,
                lpNext: std::ptr::null_mut(),
                reserved: 0,
            })
            .collect();
        let mut out = Output { dev, headers, buffers, pending: VecDeque::new() };
        for h in &mut out.headers {
            // SAFETY: neither the headers nor the sample buffers move again (no resizing)
            // until `drop` unprepares them.
            unsafe { waveOutPrepareHeader(dev, h, std::mem::size_of::<WAVEHDR>() as u32) };
        }
        out.pending.extend(std::iter::repeat_n(0, FRAMES * 2 * CUSHION));
        out.feed();
        Some(out)
    }

    /// Queue new samples (interleaved stereo) at this volume (0–1) and hand full buffers to
    /// the system.
    pub fn push(&mut self, samples: impl Iterator<Item = i16>, volume: f32) {
        if volume >= 1.0 {
            self.pending.extend(samples);
        } else {
            self.pending.extend(samples.map(|s| (f32::from(s) * volume) as i16));
        }
        if self.pending.len() > MAX_PENDING {
            let extra = self.pending.len() - MAX_PENDING;
            self.pending.drain(..extra);
        }
        self.feed();
    }

    /// Stereo frames queued: waiting here plus held by the system.
    pub fn queued(&self) -> usize {
        let held = self.headers.iter().filter(|h| h.dwFlags & WHDR_INQUEUE != 0).count();
        self.pending.len() / 2 + held * FRAMES
    }

    /// Hand any waiting samples to buffers the system has finished with.
    pub fn top_up(&mut self) {
        self.feed();
    }

    fn feed(&mut self) {
        for i in 0..BUFFERS {
            if self.pending.len() < FRAMES * 2 {
                break;
            }
            if self.headers[i].dwFlags & WHDR_INQUEUE != 0 {
                continue;
            }
            for slot in self.buffers[i].iter_mut() {
                *slot = self.pending.pop_front().unwrap_or(0);
            }
            // SAFETY: the buffer is prepared and not queued; its data stays valid.
            unsafe { waveOutWrite(self.dev, &mut self.headers[i], std::mem::size_of::<WAVEHDR>() as u32) };
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        // SAFETY: stop playback, give every buffer back, then close the device.
        unsafe {
            waveOutReset(self.dev);
            for h in &mut self.headers {
                waveOutUnprepareHeader(self.dev, h, std::mem::size_of::<WAVEHDR>() as u32);
            }
            waveOutClose(self.dev);
        }
    }
}
