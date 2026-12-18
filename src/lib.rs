#![deny(unsafe_code)]

//! An exFAT filesystem driver: a strict reader, a writer ([`write`]),
//! permissive on-disk primitives and a read-only salvage adapter
//! ([`salvage`]) built on them.
//!
//! The strict reader and the salvage adapter take `fs_core::BlockRead` only,
//! so they cannot write by type. Writing goes through [`write::WriteVolume`],
//! which takes a writable rust-fs-core device.
//!
//! # Test-support images
//!
//! The optional `test-support` feature exposes `fs_exfat::fixtures`, pure in-memory
//! encoders for boot copies, FAT words, allocation bits, upcase tables and
//! live/deleted directory entry sets, plus complete damaged-volume scenarios.
//! It is off by default, adds no dependencies, and never enables device writes.
//! These deliberately incomplete fixtures are not a formatter or evidence of
//! format correctness; healthy structures are checked against macOS oracles.
//!
//! The shared conformance set is `fs_core::layers::conformance::salvage`.
//! The `test-support` feature still exposes `fs_exfat::conformance` for
//! callers of the deprecated adapter. This crate tests both interfaces.
//!
//! ```toml
//! [dev-dependencies]
//! fs_exfat = { package = "rust-fs-exfat", version = "0.4.0", features = ["test-support"] }
//! ```
//!
//! ```
//! # #[cfg(feature = "test-support")] {
//! use fs_exfat::fixtures::{entry_set, Builder, ROOT_CLUSTER};
//!
//! let mut image = Builder::new();
//! image.directory(ROOT_CLUSTER, &[entry_set("sample.bin", false, 10, 4, true, true)]);
//! image.put(10, 0, b"data");
//! assert_eq!(image.image.len(), 835_584);
//! # }
//! ```

#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;

#[cfg(test)]
#[path = "../tests/write_support/mod.rs"]
mod write_support;

pub mod boot;
#[allow(unsafe_code)]
#[cfg(feature = "ffi")]
pub mod capi;
pub mod check;
#[cfg(feature = "cli")]
pub mod cli;
mod cluster_list;
#[cfg(feature = "test-support")]
pub mod conformance;
pub mod device;
pub mod directory;
pub mod error;
pub mod file;
#[cfg(feature = "test-support")]
pub mod fixtures;
pub mod interface;
pub mod layers;
pub mod metadata;
pub mod mkfs;
pub mod path;
pub mod primitives;
pub mod salvage;
#[cfg(all(any(unix, windows), any(feature = "cli", feature = "ffi")))]
mod system;
pub mod timestamp;
pub mod volume;
pub mod write;
#[cfg(all(any(unix, windows), any(feature = "cli", feature = "ffi")))]
mod write_claim;

#[cfg(test)]
extern crate self as fs_exfat;

pub use error::{Error, Result};
