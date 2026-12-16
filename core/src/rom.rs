//! Nintendo DS ROM loading: header, ARM9/ARM7 binaries, module parameters, autoload
//! sections, the file allocation table and overlays.
//!
//! Written from the publicly documented cartridge layout. Every read is bounds-checked, so a
//! truncated or hostile ROM gives an error rather than a panic.

use crate::blz;
use serde::Serialize;
use std::fmt;

/// Marker the Nitro SDK places in an ARM9 binary right after its module parameters, and as the
/// first word of the 12-byte footer that follows the ARM9 binary in the ROM.
const NITROCODE_BE: u32 = 0xDEC0_0621;
const NITROCODE_LE: u32 = 0x2106_C0DE;

#[derive(Debug)]
pub enum RomError {
    TooSmall,
    OutOfBounds(&'static str),
    Decompress(String, blz::BlzError),
}

impl fmt::Display for RomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RomError::TooSmall => write!(f, "file is too small to be a DS ROM (no 512-byte header)"),
            RomError::OutOfBounds(what) => write!(f, "{what} points outside the file"),
            RomError::Decompress(what, e) => write!(f, "{what}: {e}"),
        }
    }
}

impl std::error::Error for RomError {}

pub fn le16(b: &[u8], o: usize) -> Option<u16> {
    b.get(o..o.checked_add(2)?).map(|s| u16::from_le_bytes([s[0], s[1]]))
}

pub fn le32(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o.checked_add(4)?)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn slice<'a>(b: &'a [u8], off: u32, len: u32, what: &'static str) -> Result<&'a [u8], RomError> {
    let start = off as usize;
    let end = start.checked_add(len as usize).ok_or(RomError::OutOfBounds(what))?;
    b.get(start..end).ok_or(RomError::OutOfBounds(what))
}

/// CRC-16 (polynomial 0xA001 reflected, initial value 0xFFFF), as used for the header checksum.
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
        }
    }
    crc
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleParams {
    /// Offset of the structure inside the (raw) ARM9 binary.
    pub offset: usize,
    pub autoload_list_start: u32,
    pub autoload_list_end: u32,
    pub autoload_start: u32,
    pub static_bss_start: u32,
    pub static_bss_end: u32,
    pub compressed_static_end: u32,
    pub sdk_version: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Autoload {
    pub dest: u32,
    pub size: u32,
    pub bss_size: u32,
    /// Offset of this section's bytes inside the decompressed binary.
    #[serde(skip)]
    pub image_offset: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Binary {
    pub rom_offset: u32,
    pub entry: u32,
    pub ram_addr: u32,
    pub rom_size: u32,
    pub compressed: bool,
    pub params: Option<ModuleParams>,
    pub autoloads: Vec<Autoload>,
    /// The binary as the CPU sees it after the SDK's start-up code has decompressed it.
    #[serde(skip)]
    pub image: Vec<u8>,
}

impl Binary {
    /// End (exclusive, RAM address) of the static part, before the autoload data.
    pub fn static_end(&self) -> u32 {
        match &self.params {
            Some(p) if p.autoload_start > self.ram_addr => p.autoload_start,
            _ => self.ram_addr.wrapping_add(self.image.len() as u32),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Overlay {
    pub id: u32,
    pub ram_addr: u32,
    pub ram_size: u32,
    pub bss_size: u32,
    pub static_init_start: u32,
    pub static_init_end: u32,
    pub file_id: u32,
    pub compressed: bool,
    #[serde(skip)]
    pub image: Vec<u8>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Rom {
    pub title: String,
    pub game_code: String,
    pub maker_code: String,
    pub header_crc_ok: bool,
    pub arm9: Binary,
    pub arm7: Binary,
    pub arm9_overlays: Vec<Overlay>,
    pub arm7_overlays: Vec<Overlay>,
    pub file_count: usize,
}

fn ascii(b: &[u8]) -> String {
    b.iter()
        .take_while(|&&c| c != 0)
        .map(|&c| if c.is_ascii_graphic() || c == b' ' { c as char } else { '?' })
        .collect()
}

fn find_params(image: &[u8], footer_hint: Option<usize>) -> Option<ModuleParams> {
    let magic_at = footer_hint
        .filter(|&o| le32(image, o + 0x1C) == Some(NITROCODE_BE) && le32(image, o + 0x20) == Some(NITROCODE_LE))
        .map(|o| o + 0x1C)
        .or_else(|| {
            (0..image.len().saturating_sub(8))
                .step_by(4)
                .find(|&o| le32(image, o) == Some(NITROCODE_BE) && le32(image, o + 4) == Some(NITROCODE_LE))
        })?;
    let o = magic_at.checked_sub(0x1C)?;
    let w = |i: usize| le32(image, o + i * 4);
    Some(ModuleParams {
        offset: o,
        autoload_list_start: w(0)?,
        autoload_list_end: w(1)?,
        autoload_start: w(2)?,
        static_bss_start: w(3)?,
        static_bss_end: w(4)?,
        compressed_static_end: w(5)?,
        sdk_version: w(6)?,
    })
}

fn load_binary(rom: &[u8], hdr: usize, is_arm9: bool) -> Result<Binary, RomError> {
    let what = if is_arm9 { "ARM9 binary" } else { "ARM7 binary" };
    let field = |i: usize| le32(rom, hdr + i * 4).ok_or(RomError::TooSmall);
    let (rom_offset, entry, ram_addr, rom_size) = (field(0)?, field(1)?, field(2)?, field(3)?);
    let mut image = slice(rom, rom_offset, rom_size, what)?.to_vec();
    let mut params = None;
    let mut compressed = false;
    let mut autoloads = Vec::new();

    if is_arm9 {
        let footer = rom_offset as usize + rom_size as usize;
        let hint = (le32(rom, footer) == Some(NITROCODE_BE))
            .then(|| le32(rom, footer + 4).map(|v| v as usize))
            .flatten();
        params = find_params(&image, hint);
        if let Some(p) = &mut params {
            if p.compressed_static_end != 0 {
                let end = p.compressed_static_end.wrapping_sub(ram_addr) as usize;
                let head = image.get(..end).ok_or(RomError::OutOfBounds("ARM9 compressed end"))?;
                let mut out = blz::decompress(head)
                    .map_err(|e| RomError::Decompress("ARM9 binary".into(), e))?;
                out.extend_from_slice(&image[end..]);
                image = out;
                compressed = true;
                // The start-up code clears this field once it has decompressed itself.
                let field_at = p.offset + 5 * 4;
                if let Some(s) = image.get_mut(field_at..field_at + 4) {
                    s.copy_from_slice(&0u32.to_le_bytes());
                }
            }
            let list = p.autoload_list_start.wrapping_sub(ram_addr) as usize;
            let list_end = p.autoload_list_end.wrapping_sub(ram_addr) as usize;
            let mut data = p.autoload_start.wrapping_sub(ram_addr) as usize;
            let mut at = list;
            while at + 12 <= list_end && at + 12 <= image.len() {
                let (dest, size, bss_size) = (
                    le32(&image, at).unwrap_or(0),
                    le32(&image, at + 4).unwrap_or(0),
                    le32(&image, at + 8).unwrap_or(0),
                );
                autoloads.push(Autoload { dest, size, bss_size, image_offset: data });
                data = data.saturating_add(size as usize);
                at += 12;
            }
        }
    }

    Ok(Binary { rom_offset, entry, ram_addr, rom_size, compressed, params, autoloads, image })
}

fn load_overlays(rom: &[u8], table_off: u32, table_size: u32, fat: &[u8]) -> Result<Vec<Overlay>, RomError> {
    let table = slice(rom, table_off, table_size, "overlay table")?;
    let mut out = Vec::new();
    for e in table.as_chunks::<32>().0 {
        let w = |i: usize| le32(e, i * 4).unwrap_or(0);
        let file_id = w(6);
        let flags = w(7);
        let start = le32(fat, file_id as usize * 8).ok_or(RomError::OutOfBounds("overlay file id"))?;
        let end = le32(fat, file_id as usize * 8 + 4).ok_or(RomError::OutOfBounds("overlay file id"))?;
        let raw = slice(rom, start, end.saturating_sub(start), "overlay file")?;
        let compressed = flags & 0x0100_0000 != 0;
        let image = if compressed {
            let len = (flags & 0x00FF_FFFF) as usize;
            let part = raw.get(..len.min(raw.len())).unwrap_or(raw);
            blz::decompress(part).map_err(|err| RomError::Decompress(format!("overlay {}", w(0)), err))?
        } else {
            raw.to_vec()
        };
        out.push(Overlay {
            id: w(0),
            ram_addr: w(1),
            ram_size: w(2),
            bss_size: w(3),
            static_init_start: w(4),
            static_init_end: w(5),
            file_id,
            compressed,
            image,
        });
    }
    Ok(out)
}

impl Rom {
    pub fn parse(rom: &[u8]) -> Result<Rom, RomError> {
        if rom.len() < 0x200 {
            return Err(RomError::TooSmall);
        }
        let header_crc_ok = le16(rom, 0x15E) == Some(crc16(&rom[..0x15E]));
        let w = |o: usize| le32(rom, o).unwrap_or(0);
        let fat = slice(rom, w(0x48), w(0x4C), "file allocation table")?;
        Ok(Rom {
            title: ascii(&rom[0..12]),
            game_code: ascii(&rom[0x0C..0x10]),
            maker_code: ascii(&rom[0x10..0x12]),
            header_crc_ok,
            arm9: load_binary(rom, 0x20, true)?,
            arm7: load_binary(rom, 0x30, false)?,
            arm9_overlays: load_overlays(rom, w(0x50), w(0x54), fat)?,
            arm7_overlays: load_overlays(rom, w(0x58), w(0x5C), fat)?,
            file_count: fat.len() / 8,
        })
    }
}
