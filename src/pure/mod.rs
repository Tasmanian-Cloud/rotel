// SPDX-License-Identifier: Apache-2.0

//! Pure, dependency-free algorithmic cores.
//!
//! Everything here is plain safe Rust over `std` only: no tokio, no metrics,
//! no locks, no feature gates. The production code in this crate calls these
//! items directly, so the Charon/Aeneas extraction in `proofs/` proves
//! properties of the exact functions the pipeline runs (see
//! `proofs/README.md`), and the property tests in `tests`-style modules
//! exercise them without standing up any runtime.

pub(crate) mod backoff;
pub(crate) mod offsets;
