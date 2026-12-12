//! The extraction root for Charon and Aeneas.
//!
//! The modules below are the **real** sources, included by `#[path]`, so the
//! extracted definitions are the ones the pipeline runs:
//!
//! * `backoff` — the exporter retry-delay arithmetic
//!   (`src/pure/backoff.rs`); `src/exporters/http/retry.rs` calls
//!   `jittered_delay_ms` for every retry it schedules.
//! * `offsets` — the offset-watermark arithmetic
//!   (`src/pure/offsets.rs`); the kafka and file offset trackers call
//!   `raise_watermark` / `raise_line_watermark` on every acknowledgement,
//!   and the file tracker computes resume positions through `LineOffset`.
//!
//! The `w_*` wrappers only fix concrete types and give Charon named roots;
//! they restate no logic. The pending-set halves of the trackers
//! (`ScalarLedger` / `LineLedger`, `BTreeMap`-based) are deliberately NOT
//! extracted: the pinned Aeneas release has no map model, so those
//! functions would degrade to opaque axioms. Their laws are covered by the
//! stateful property tests (`src/receivers/*/offset_tracker/property_tests.rs`,
//! `src/receivers/kafka/offset_tracker/hegel_tests.rs`) instead, and the boundary is
//! documented in `proofs/README.md`.
//!
//! Regenerate with the commands in `proofs/README.md`.

#![forbid(unsafe_code)]

#[path = "../../../src/pure/backoff.rs"]
pub mod backoff;

#[path = "../../../src/pure/offsets.rs"]
pub mod offsets;

/// One jittered retry delay, in milliseconds: the exact function
/// `src/exporters/http/retry.rs` calls for every retry it schedules.
pub fn w_jittered_delay_ms(backoff_ms: i64, raw: i64) -> i64 {
    backoff::jittered_delay_ms(backoff_ms, raw)
}

/// Raise a partition's high-water mark to `offset` if it is further along:
/// the exact function the kafka tracker calls on every acknowledgement.
pub fn w_raise_watermark(hwm: &mut Option<i64>, offset: i64) {
    offsets::raise_watermark(hwm, offset)
}

/// Raise a file's high-water mark to `line` if it begins later: the exact
/// function the file tracker calls on every acknowledgement.
pub fn w_raise_line_watermark(hwm: &mut Option<offsets::LineOffset>, line: offsets::LineOffset) {
    offsets::raise_line_watermark(hwm, line)
}

/// The end byte position of a line: what the file tracker persists once a
/// file's lines are all acknowledged.
pub fn w_line_end_offset(line: offsets::LineOffset) -> u64 {
    line.end_offset()
}
