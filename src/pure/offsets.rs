// SPDX-License-Identifier: Apache-2.0

//! Pure offset-watermark bookkeeping for the kafka and file receivers.
//!
//! The production trackers (`crate::receivers::kafka::offset_tracker`,
//! `crate::receivers::file::offset_tracker`) own the locking and the id
//! maps; the pending-set and high-water-mark arithmetic lives here in plain
//! safe `std` code. `proofs/extract/lib.rs` `#[path]`-includes this file, so
//! what Charon/Aeneas extract is the exact code production runs.

use std::collections::BTreeMap;

/// The position and length of one line in a file.
///
/// `offset` is the byte position where the line begins and `len` is the
/// line's byte length (including the newline), so `end_offset` is the
/// position to resume reading from. Moved here from the file offset tracker
/// so the pure ledger, its tests, and the extraction all use the same type
/// production uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineOffset {
    /// Byte position where the line begins.
    pub offset: u64,
    /// Length of the line in bytes (including newline).
    pub len: u32,
}

impl LineOffset {
    /// Create a new LineOffset.
    pub fn new(offset: u64, len: u32) -> Self {
        Self { offset, len }
    }

    /// Get the ending byte position (offset + len).
    pub fn end_offset(&self) -> u64 {
        self.offset + self.len as u64
    }
}

/// Advance a partition's high-water mark to `offset` if it is further along.
///
/// This is the one rule both trackers use: the first acknowledged offset
/// sets the mark, later acknowledgements move it only forward. The mark
/// never regresses.
pub fn raise_watermark(hwm: &mut Option<i64>, offset: i64) {
    match *hwm {
        Some(h) if h < offset => *hwm = Some(offset),
        Some(_) => {}
        None => *hwm = Some(offset),
    }
}

/// Advance a file's high-water mark to `line_offset` if it begins later.
///
/// The mark keeps the whole `LineOffset` (begin and length) of the furthest
/// acknowledged line, so once everything is acknowledged the resume position
/// is the end of the last acknowledged line.
pub fn raise_line_watermark(hwm: &mut Option<LineOffset>, line_offset: LineOffset) {
    match *hwm {
        Some(h) if h.offset < line_offset.offset => *hwm = Some(line_offset),
        Some(_) => {}
        None => *hwm = Some(line_offset),
    }
}

/// One partition's ledger: pending offsets and the high-water mark (kafka
/// receiver).
///
/// `pending` holds the offsets that have been dispatched but not yet
/// acknowledged, kept sorted so the lowest pending offset is the first key.
pub struct ScalarLedger {
    pending: BTreeMap<i64, ()>,
    hwm: Option<i64>,
}

impl Default for ScalarLedger {
    fn default() -> Self {
        Self::new()
    }
}

impl ScalarLedger {
    /// Create a new empty ledger.
    pub fn new() -> Self {
        Self {
            pending: BTreeMap::new(),
            hwm: None,
        }
    }

    /// Register a dispatched offset. Tracking the same offset twice keeps
    /// one entry.
    pub fn track(&mut self, offset: i64) {
        self.pending.insert(offset, ());
    }

    /// Acknowledge an offset: advance the high-water mark if this offset is
    /// further along, then drop it from the pending set. Acknowledging an
    /// offset that is not pending still moves the mark (the caller observed
    /// the export) and otherwise leaves the pending set unchanged.
    pub fn acknowledge(&mut self, offset: i64) {
        raise_watermark(&mut self.hwm, offset);
        self.pending.remove(&offset);
    }

    /// The lowest pending offset, or `None` when nothing is pending. This is
    /// the offset the partition can safely re-consume from after a crash.
    pub fn committable(&self) -> Option<i64> {
        self.pending.keys().next().copied()
    }

    /// Alias of `committable`.
    pub fn lowest_pending(&self) -> Option<i64> {
        self.committable()
    }

    /// The highest acknowledged offset, or `None` before the first one.
    pub fn high_water_mark(&self) -> Option<i64> {
        self.hwm
    }

    /// The number of pending offsets.
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Whether any offset is pending.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
}

/// One file's ledger: pending line offsets and the high-water mark (file
/// receiver).
///
/// `pending` maps each in-flight line's begin offset to its length, kept
/// sorted so the lowest pending begin offset is the first key.
pub struct LineLedger {
    pending: BTreeMap<u64, u32>,
    hwm: Option<LineOffset>,
}

impl Default for LineLedger {
    fn default() -> Self {
        Self::new()
    }
}

impl LineLedger {
    /// Create a new empty ledger.
    pub fn new() -> Self {
        Self {
            pending: BTreeMap::new(),
            hwm: None,
        }
    }

    /// Register a dispatched line (idempotent per begin offset).
    pub fn track(&mut self, line_offset: LineOffset) {
        self.pending.insert(line_offset.offset, line_offset.len);
    }

    /// Acknowledge a line: advance the high-water mark if it begins later,
    /// then drop it from the pending set.
    pub fn acknowledge(&mut self, line_offset: LineOffset) {
        raise_line_watermark(&mut self.hwm, line_offset);
        self.pending.remove(&line_offset.offset);
    }

    /// The lowest pending begin offset, or `None` when nothing is pending.
    pub fn committable(&self) -> Option<u64> {
        self.pending.keys().next().copied()
    }

    /// The offset to persist: the lowest pending begin offset (re-read the
    /// unacked lines), or — once everything is acknowledged — the end of the
    /// furthest acknowledged line. `None` when the file has no state at all.
    pub fn persistable(&self) -> Option<u64> {
        match self.committable() {
            Some(lowest) => Some(lowest),
            None => self.hwm.map(|hwm| hwm.end_offset()),
        }
    }

    /// The furthest acknowledged line, or `None` before the first one.
    pub fn high_water_mark(&self) -> Option<LineOffset> {
        self.hwm
    }

    /// The number of pending lines.
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Whether any line is pending.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
}
