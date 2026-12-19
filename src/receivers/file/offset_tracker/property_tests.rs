// SPDX-License-Identifier: Apache-2.0

//! Stateful property tests for the file receiver offset watermark
//! (`FileOffsetTracker`): track, out-of-order ack/nack of line offsets, and
//! the persistable-resume queries, against a reference model.
//!
//! The laws:
//! * the high-water mark is the furthest acknowledged line and never
//!   regresses;
//! * the committable offset is the lowest pending begin offset;
//! * the persistable (resume) offset is the lowest pending begin offset,
//!   or — once everything is acknowledged — the end of the furthest
//!   acknowledged line; it never rewinds across a run of realistic,
//!   disjoint, increasing lines;
//! * once every line ending at or before byte `k` is acknowledged, the
//!   resume offset has advanced to at least `k`.

use super::*;
use crate::pure::offsets::LineOffset;
use crate::receivers::file::input::FileId;
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default, Clone)]
struct ModelFile {
    /// begin offset -> line length, for every dispatched line.
    lines: BTreeMap<u64, u32>,
    acked: BTreeSet<u64>,
    hwm: Option<LineOffset>,
    /// End of the last dispatched line (realistic mode: disjoint lines).
    next_end: u64,
}

impl ModelFile {
    fn pending(&self) -> impl Iterator<Item = u64> + '_ {
        self.lines
            .keys()
            .copied()
            .filter(|begin| !self.acked.contains(begin))
    }

    fn committable(&self) -> Option<u64> {
        self.pending().next()
    }

    fn persistable(&self) -> Option<u64> {
        match self.committable() {
            Some(lowest) => Some(lowest),
            None => self.hwm.map(|hwm| hwm.end_offset()),
        }
    }

    /// The end offset of the last line of the contiguous acked prefix: walk
    /// the dispatched lines in order and stop at the first unacked one.
    fn contiguous_prefix_end(&self) -> u64 {
        for begin in self.lines.keys() {
            if !self.acked.contains(begin) {
                // The first unacked line begins at or after the prefix end,
                // so its begin offset is a lower bound for the resume point.
                return *begin;
            }
        }
        // Everything acked: the prefix ends where the last line ends.
        self.hwm.map(|hwm| hwm.end_offset()).unwrap_or(0)
    }
}

#[derive(Debug, Clone)]
enum Op {
    Track { file: u8, gap: u32, len: u32 },
    Ack { file: u8, index: usize },
    Nack { file: u8, index: usize },
    Query,
}

fn file_op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (0u8..3, 0u32..=8u32, 1u32..=40u32)
            .prop_map(|(f, gap, len)| Op::Track { file: f, gap, len }),
        3 => (0u8..3, any::<usize>()).prop_map(|(f, index)| Op::Ack { file: f, index }),
        1 => (0u8..3, any::<usize>()).prop_map(|(f, index)| Op::Nack { file: f, index }),
        1 => Just(Op::Query),
    ]
}

struct Harness {
    tracker: FileOffsetTracker,
    /// Keyed by (dev, ino); `FileId` itself has no `Ord`, so the model keys
    /// on the tuple and maps to `FileId` at the tracker boundary.
    model: BTreeMap<(u64, u64), ModelFile>,
}

impl Harness {
    fn new() -> Self {
        Self {
            tracker: FileOffsetTracker::new(true),
            model: BTreeMap::new(),
        }
    }

    fn file_key(file: u8) -> (u64, u64) {
        (1, (file as u64) + 1)
    }

    fn file_id(key: (u64, u64)) -> FileId {
        FileId::new(key.0, key.1)
    }

    /// Apply one op; returns true when the contiguous acked prefix advanced
    /// (the gap-closure path).
    fn apply(&mut self, op: &Op) -> bool {
        match *op {
            Op::Track { file, gap, len } => {
                let key = Self::file_key(file);
                let f = self.model.entry(key).or_default();
                let begin = f.next_end + gap as u64;
                let line = LineOffset::new(begin, len);
                f.next_end = begin + len as u64;
                f.lines.insert(begin, len);
                self.tracker.track(Self::file_id(key), line);
                false
            }
            Op::Ack { file, index } | Op::Nack { file, index } => {
                let via_nack = matches!(op, Op::Nack { .. });
                let key = Self::file_key(file);
                let pending: Vec<u64> = self.model.entry(key).or_default().pending().collect();
                let prefix_before = self.model.entry(key).or_default().contiguous_prefix_end();

                let line = if pending.is_empty() {
                    // Realistic traffic never acknowledges a line that was
                    // never dispatched (an ack always names a dispatched
                    // line), so an empty pending set leaves the state
                    // untouched; the rewind-free resume law is stated for
                    // exactly this traffic.
                    return false;
                } else {
                    let begin = pending[index % pending.len()];
                    let len = self.model[&key].lines[&begin];
                    LineOffset::new(begin, len)
                };

                let file_id = Self::file_id(key);
                if via_nack {
                    self.tracker.nack(file_id, line);
                } else {
                    self.tracker.acknowledge(file_id, line);
                }

                let f = self.model.entry(key).or_default();
                if f.hwm.map_or(true, |h| h.offset < line.offset) {
                    f.hwm = Some(line);
                }
                f.acked.insert(line.offset);

                f.contiguous_prefix_end() > prefix_before
            }
            Op::Query => {
                self.check_resume_queries();
                false
            }
        }
    }

    /// Resume queries must mirror the model.
    fn check_resume_queries(&self) {
        let all_committable = self.tracker.get_all_committable_offsets();
        let all_persistable = self.tracker.get_all_persistable_offsets();
        for (key, f) in &self.model {
            let file_id = Self::file_id(*key);
            match f.committable() {
                Some(lowest) => assert_eq!(
                    self.tracker.get_committable_offset(file_id),
                    Some(lowest),
                    "file {key:?}: committable must be the lowest pending begin offset"
                ),
                None => assert_eq!(
                    self.tracker.get_committable_offset(file_id),
                    None,
                    "file {key:?}: fully acked, must not report a committable offset"
                ),
            }
            assert_eq!(
                self.tracker.get_persistable_offset(file_id),
                f.persistable(),
                "file {key:?}: persistable offset diverged from the model"
            );
            assert_eq!(all_committable.get(&file_id), f.committable().as_ref());
            assert_eq!(all_persistable.get(&file_id), f.persistable().as_ref());
            assert_eq!(
                self.tracker.has_pending(file_id),
                f.committable().is_some(),
                "file {key:?}: has_pending diverged"
            );
        }
    }

    fn check_invariants(&self) {
        self.check_resume_queries();
        let mut total_pending = 0usize;
        for (key, f) in &self.model {
            let pending: Vec<u64> = f.pending().collect();
            total_pending += pending.len();

            let file_id = Self::file_id(*key);
            assert_eq!(
                self.tracker.get_high_water_mark(file_id),
                f.hwm,
                "file {key:?}: high-water mark must mirror the model"
            );
            assert_eq!(
                self.tracker.pending_count(file_id),
                pending.len(),
                "file {key:?}: pending count must mirror the model"
            );

            if let Some(committable) = f.committable() {
                assert!(
                    pending.iter().all(|&begin| begin >= committable),
                    "file {key:?}: committable {committable} exceeds a pending begin offset"
                );
            }
            // Once every line ending at or before byte k is acknowledged,
            // the resume offset has advanced to at least k.
            let prefix_end = f.contiguous_prefix_end();
            match f.persistable() {
                Some(resume) => assert!(
                    resume >= prefix_end,
                    "file {key:?}: resume offset {resume} behind the acknowledged prefix end \
                     {prefix_end}"
                ),
                None => assert!(
                    f.lines.is_empty(),
                    "file {key:?}: no resume offset although lines were dispatched"
                ),
            }
            if let Some(hwm) = f.hwm {
                assert!(
                    hwm.end_offset() >= prefix_end || f.committable().is_some(),
                    "file {key:?}: high-water mark end behind the acknowledged prefix"
                );
            }
        }
        assert_eq!(self.tracker.total_pending(), total_pending);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Realistic file reading: disjoint lines at increasing offsets, acks
    /// and nacks in arbitrary order. The resume offset must never rewind.
    #[test]
    fn file_watermark_laws_hold(
        ops in proptest::collection::vec(file_op_strategy(), 0..64),
    ) {
        let mut harness = Harness::new();
        let mut prev_resume: BTreeMap<(u64, u64), Option<u64>> = BTreeMap::new();

        for op in &ops {
            for (key, f) in &harness.model {
                prev_resume.insert(*key, f.persistable());
            }
            harness.apply(op);
            harness.check_invariants();
            for (key, was) in &prev_resume {
                let now = harness.model.get(key).and_then(|f| f.persistable());
                if let (Some(before), Some(after)) = (was, now) {
                    assert!(
                        after >= *before,
                        "file {key:?}: resume offset rewound from {before} to {after}"
                    );
                }
            }
        }
    }
}

/// `sometimes` coverage: a whole deterministic run must close at least one
/// gap (an ack advancing the contiguous acked prefix) and ack at least one
/// line out of order.
#[test]
fn sometimes_file_gap_closure_paths_are_exercised() {
    // `TestRunner::run` takes an `Fn` closure, so the counters are Cells.
    let gap_closures = std::cell::Cell::new(0usize);
    let out_of_order_acks = std::cell::Cell::new(0usize);

    let mut runner = proptest::test_runner::TestRunner::deterministic();
    let strategy = proptest::collection::vec(file_op_strategy(), 8..48);
    let result = runner.run(&strategy, |ops| {
        let mut harness = Harness::new();
        for op in &ops {
            if matches!(op, Op::Ack { .. } | Op::Nack { .. }) {
                let lands_out_of_order = match *op {
                    Op::Ack { file, index } | Op::Nack { file, index } => {
                        let pending: Vec<u64> = harness
                            .model
                            .get(&Harness::file_key(file))
                            .map(|f| f.pending().collect())
                            .unwrap_or_default();
                        match pending.first() {
                            Some(&lowest) if pending.len() > 1 => {
                                pending[index % pending.len()] > lowest
                            }
                            _ => false,
                        }
                    }
                    _ => false,
                };
                if lands_out_of_order {
                    out_of_order_acks.set(out_of_order_acks.get() + 1);
                }
            }
            if harness.apply(op) {
                gap_closures.set(gap_closures.get() + 1);
            }
            harness.check_invariants();
        }
        Ok(())
    });
    result.unwrap();

    assert!(
        out_of_order_acks.get() > 0,
        "sometimes violated: the whole run never acked a line out of order"
    );
    assert!(
        gap_closures.get() > 0,
        "sometimes violated: the whole run never closed a gap in the file receiver"
    );
}
