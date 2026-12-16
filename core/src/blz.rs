//! Backward LZ decompression, the scheme the Nitro SDK uses for ARM9 binaries and overlays.
//!
//! The compressed block is read from its end towards its start and expands in place, so the
//! output is the input followed by `extra` more bytes. The last 8 bytes of the input are a
//! footer: a word whose low 24 bits are the compressed block's length (counted back from the end
//! of the input) and whose top byte is the footer's own length, then the number of extra bytes.
//! Bytes before the compressed block are stored as they are.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlzError {
    TooShort,
    BadFooter,
    Corrupt(&'static str),
}

impl fmt::Display for BlzError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BlzError::TooShort => write!(f, "compressed data is shorter than its 8-byte footer"),
            BlzError::BadFooter => write!(f, "compression footer is inconsistent"),
            BlzError::Corrupt(why) => write!(f, "compressed data is corrupt: {why}"),
        }
    }
}

impl std::error::Error for BlzError {}

/// Largest output we accept, so a hostile footer can't make us allocate gigabytes.
const MAX_OUTPUT: usize = 64 * 1024 * 1024;

pub fn decompress(data: &[u8]) -> Result<Vec<u8>, BlzError> {
    let n = data.len();
    if n < 8 {
        return Err(BlzError::TooShort);
    }
    let word = u32::from_le_bytes([data[n - 8], data[n - 7], data[n - 6], data[n - 5]]);
    let extra = u32::from_le_bytes([data[n - 4], data[n - 3], data[n - 2], data[n - 1]]) as usize;
    let footer_len = (word >> 24) as usize;
    let enc_len = (word & 0x00FF_FFFF) as usize;
    if footer_len < 8 || footer_len > enc_len || enc_len > n {
        return Err(BlzError::BadFooter);
    }
    let total = n.checked_add(extra).filter(|&t| t <= MAX_OUTPUT).ok_or(BlzError::BadFooter)?;
    let mut out = vec![0u8; total];
    out[..n].copy_from_slice(data);

    let begin = n - enc_len;
    let mut src = n - footer_len;
    let mut dst = total;
    while src > begin {
        src -= 1;
        let mut flags = out[src];
        for _ in 0..8 {
            if src <= begin {
                break;
            }
            if flags & 0x80 != 0 {
                if src < begin + 2 {
                    return Err(BlzError::Corrupt("back-reference runs past the start"));
                }
                src -= 1;
                let hi = out[src];
                src -= 1;
                let lo = out[src];
                let disp = ((usize::from(hi & 0x0F) << 8) | usize::from(lo)) + 3;
                let len = usize::from(hi >> 4) + 3;
                if dst < len || dst - len < src {
                    return Err(BlzError::Corrupt("output overtakes input"));
                }
                for _ in 0..len {
                    dst -= 1;
                    let from = dst + disp;
                    if from >= total {
                        return Err(BlzError::Corrupt("back-reference points past the end"));
                    }
                    out[dst] = out[from];
                }
            } else {
                if dst == 0 || dst - 1 < src - 1 {
                    return Err(BlzError::Corrupt("output overtakes input"));
                }
                src -= 1;
                dst -= 1;
                out[dst] = out[src];
            }
            flags <<= 1;
        }
    }
    if dst != begin {
        return Err(BlzError::Corrupt("decompressed size doesn't match the footer"));
    }
    Ok(out)
}
