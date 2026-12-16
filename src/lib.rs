//! Static recompiler for Nintendo DS ROMs.
//!
//! Milestone 1: load a ROM ([`rom`]), decompress its code ([`blz`]), decode ARMv5TE control flow
//! ([`decode`]) and map how much of the ARM9 code can be found statically ([`analyse`]).
//!
//! Milestone 2: full instruction semantics ([`arm`], [`cpu`]) shared by an interpreter and by
//! generated code ([`codegen`]), the DS hardware the ARM9 sees ([`bus`]), high-level BIOS and
//! ARM7 stand-ins ([`hle`]) and the runtime that ties them together ([`runtime`]).

// The core (what the generated game code needs) is its own crate; its modules appear here
// under the same names, so `crate::cpu` and `nds_recomp::cpu` work as before.
pub use nds_core::{analyse, arm, arm7, blz, bus, cpu, decode, gpu, harvest, hle, rom, sound};
pub mod arm7code;
#[cfg(windows)]
pub mod builder;
#[cfg(windows)]
pub mod audio;
pub mod codegen;
pub mod colors;
pub mod controls;
pub mod menubar;
pub mod settings;
pub mod diag;
#[cfg(windows)]
pub mod d3d;
#[cfg(windows)]
pub mod gamepads;
pub mod report;
pub mod runtime;
#[cfg(windows)]
pub mod window;
