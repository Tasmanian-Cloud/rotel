// SPDX-License-Identifier: Apache-2.0

//! The exporter retry delay arithmetic, in milliseconds.
//!
//! `crate::exporters::http::retry` computes every retry delay through
//! `jittered_delay_ms`. The arithmetic lives here so it can be unit tested,
//! property tested, and extracted by Charon/Aeneas
//! (`proofs/extract/lib.rs`) without pulling the HTTP stack along.

/// Compute one jittered retry delay in milliseconds.
///
/// This is the exact arithmetic the exporter retry policy applies around its
/// exponential backoff: a half-width jitter of `raw % (backoff/2)` centered
/// on the backoff, floored at 1 ms so a retry is never a zero-delay busy
/// loop.
///
/// * `backoff_ms` — the current backoff in milliseconds (`>= 0`).
/// * `raw` — a random draw; sign and magnitude are the caller's choice.
///
/// Laws (see `proofs/lean/RotelExtract/Laws.lean` for the formal versions):
/// the result is always `>= 1`, and for `backoff_ms >= 0` it never reaches
/// `backoff_ms + max(backoff_ms / 2, 1)`; with a non-negative draw it stays
/// at or below `backoff_ms + max(backoff_ms / 2, 1) / 2`.
pub fn jittered_delay_ms(backoff_ms: i64, raw: i64) -> i64 {
    let mut v = backoff_ms / 2;
    // avoid division by zero
    if v == 0 {
        v = 1;
    }

    let jitter = (raw % v) - (v / 2);
    let mut sleep_ms = backoff_ms + jitter;
    if sleep_ms < 0 {
        sleep_ms = 1;
    }
    sleep_ms
}
