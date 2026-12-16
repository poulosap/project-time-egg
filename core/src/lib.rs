//! The core of nds-recomp: what the recompiled game code itself needs. The two processors
//! ([`cpu`], [`arm`]), the DS hardware ([`bus`], [`gpu`], [`sound`], [`arm7`], [`hle`]), loading
//! the ROM ([`rom`], [`blz`]), finding its code ([`decode`], [`analyse`]), recording run-time code
//! ([`harvest`]) and running it ([`runtime`]).
//!
//! It is its own crate so the generated game crates depend only on this: changing the window,
//! menus or tools (the `nds-recomp` crate) doesn't make every generated crate compile again.

pub mod analyse;
pub mod arm;
pub mod arm7;
pub mod blz;
pub mod bus;
pub mod cpu;
pub mod decode;
pub mod gpu;
pub mod harvest;
pub mod history;
pub mod hle;
pub mod rom;
pub mod runtime;
pub mod sound;
