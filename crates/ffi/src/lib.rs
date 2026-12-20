//! The La Familia core as one native library.
//!
//! This crate adds nothing of its own. It exists so that the crates with a
//! `uniffi` feature are linked into a single `liblafamilia_ffi` that Android
//! and iPhone load, and so that the binding generator has one library to
//! read.

pub use lafamilia_core;

lafamilia_core::uniffi_reexport_scaffolding!();
