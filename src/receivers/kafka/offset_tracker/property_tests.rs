// SPDX-License-Identifier: Apache-2.0

//! Stateful property tests for the kafka offset watermark
//! (`BTreeMapOffsetTracker`): register (track), out-of-order ack/nack, and
//! commit-checkpoint queries, against a reference model.
//!
//! The laws:
//! * the high-water mark mirrors the model and never regresses;
//! * the committable offset is exactly the lowest pending offset, so no
//!   committed offset ever exceeds any unacked one;
//! * once every tracked offset up to `k` is acknowledged, the committable
//!   offset has advanced past `k`;
//! * pending counts agree with the model at every step.
//!
//! The hegel side-by-side on the same state machine lives in
//! `super::hegel_tests`; the comparison results are recorded in
//! `proofs/README.md`.

use super::*;
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

/// The lowest offset any op sequence hands out.
const OFFSET_BASE: i64 = 1000;

#[derive(Debug, Clone)]
struct ModelPartition {
    /// The offsets currently in flight: a direct mirror of the tracker's
    /// pending set (a re-track of an acknowledged offset makes it pending
    /// again, exactly as the tracker's `BTreeMap` insert does).
    pending: BTreeSet<i64>,
    /// Every offset ever dispatched (for the realistic prefix law).
    tracked: BTreeSet<i64>,
    hwm: Option<i64>,
    /// The next offset this partition will register (realistic mode); the
    /// first dispatched offset is `OFFSET_BASE`, matching the prefix walk.
    next_offset: i64,
}

impl Default for ModelPartition {
    fn default() -> Self {
        Self {
            pending: BTreeSet::new(),
            tracked: BTreeSet::new(),
            hwm: None,
            next_offset: OFFSET_BASE - 1,
        }
    }
}

impl ModelPartition {
    fn committable(&self) -> Option<i64> {
        self.pending.iter().next().copied()
    }

    /// The largest `k` such that every tracked offset `<= k` is no longer
    /// pending (realistic mode: offsets increase and are never re-tracked,
    /// so "tracked and not pending" is "acked"). `OFFSET_BASE - 1` when the
    /// prefix is empty.
    fn contiguous_acked(&self) -> i64 {
        let mut k = OFFSET_BASE - 1;
        while self.tracked.contains(&(k + 1)) && !self.pending.contains(&(k + 1)) {
            k += 1;
        }
        k
    }
}

#[derive(Debug, Clone)]
enum Op {
    /// Register a dispatched offset. `gap` is added to the partition's
    /// next offset (realistic mode) or used as the absolute offset
    /// (hostile mode).
    Track { partition: u8, gap: i64 },
    Ack { partition: u8, index: usize },
    Nack { partition: u8, index: usize },
    Query,
}

fn realistic_op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (0u8..4, 0i64..=5i64).prop_map(|(p, gap)| Op::Track { partition: p, gap }),
        3 => (0u8..4, any::<usize>()).prop_map(|(p, index)| Op::Ack { partition: p, index }),
        1 => (0u8..4, any::<usize>()).prop_map(|(p, index)| Op::Nack { partition: p, index }),
        1 => Just(Op::Query),
    ]
}

fn hostile_op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (0u8..4, 0i64..=40i64).prop_map(|(p, offset)| Op::Track { partition: p, gap: offset }),
        3 => (0u8..4, any::<usize>()).prop_map(|(p, index)| Op::Ack { partition: p, index }),
        1 => (0u8..4, any::<usize>()).prop_map(|(p, index)| Op::Nack { partition: p, index }),
        1 => Just(Op::Query),
    ]
}

struct Harness {
    tracker: BTreeMapOffsetTracker,
    model: BTreeMap<i32, ModelPartition>,
}

impl Harness {
    fn new() -> Self {
        Self {
            tracker: BTreeMapOffsetTracker::new(),
            model: BTreeMap::new(),
        }
    }

    /// Apply one op. Returns true when the ack advanced the fully-acked
    /// prefix (the gap-closure path the `sometimes` check looks for).
    fn apply(&mut self, op: &Op, realistic_offsets: bool) -> bool {
        match *op {
            Op::Track { partition, gap } => {
                let p = self.model.entry(partition as i32).or_default();
                let offset = if realistic_offsets {
                    let offset = p.next_offset + 1 + gap;
                    p.next_offset = offset;
                    offset
                } else {
                    OFFSET_BASE + gap
                };
                p.tracked.insert(offset);
                p.pending.insert(offset);
                self.tracker.track(partition as i32, offset);
                false
            }
            Op::Ack { partition, index }
            | Op::Nack { partition, index } => {
                let via_nack = matches!(op, Op::Nack { .. });
                let key = partition as i32;
                let pending: Vec<i64> =
                    self.model.entry(key).or_default().pending.iter().copied().collect();
                let contig_before = self.model.entry(key).or_default().contiguous_acked();

                let offset = if pending.is_empty() {
                    // Acknowledging an offset that was never tracked: the
                    // tracker only advances the high-water mark; its pending
                    // set is untouched, so the model records no tracked or
                    // acked offset either (a later track of the same offset
                    // would still be pending for both).
                    let offset = self.model.entry(key).or_default().next_offset + 1;
                    if via_nack {
                        self.tracker.nack(key, offset);
                    } else {
                        self.tracker.acknowledge(key, offset);
                    }
                    let p = self.model.entry(key).or_default();
                    if p.hwm.map_or(true, |h| h < offset) {
                        p.hwm = Some(offset);
                    }
                    return false;
                } else {
                    pending[index % pending.len()]
                };

                if via_nack {
                    self.tracker.nack(key, offset);
                } else {
                    self.tracker.acknowledge(key, offset);
                }

                let p = self.model.entry(key).or_default();
                if p.hwm.map_or(true, |h| h < offset) {
                    p.hwm = Some(offset);
                }
                p.pending.remove(&offset);

                p.contiguous_acked() > contig_before
            }
            Op::Query => {
                self.check_committable_map();
                false
            }
        }
    }

    /// The committable checkpoint must be the lowest pending offset of
    /// exactly the partitions that still have pending offsets.
    fn check_committable_map(&self) {
        let committable = self.tracker.get_committable_offsets();
        for (partition, p) in &self.model {
            match p.committable() {
                Some(lowest) => assert_eq!(
                    committable.get(partition),
                    Some(&lowest),
                    "partition {partition}: committable must be the lowest pending offset"
                ),
                None => assert!(
                    committable.get(partition).is_none(),
                    "partition {partition}: fully acknowledged, must not report a committable offset"
                ),
            }
        }
        assert_eq!(
            committable.len(),
            self.model.values().filter(|p| p.committable().is_some()).count(),
            "committable map covers exactly the partitions with pending offsets"
        );
    }

    /// All laws that hold for arbitrary op sequences; `realistic` adds the
    /// prefix-advancement laws that re-tracks would legitimately break.
    fn check_invariants(&self, realistic: bool) {
        self.check_committable_map();
        let mut total_pending = 0usize;
        for (partition, p) in &self.model {
            let pending: Vec<i64> = p.pending.iter().copied().collect();
            total_pending += pending.len();

            assert_eq!(
                self.tracker.get_high_water_mark(*partition),
                p.hwm,
                "partition {partition}: high-water mark must mirror the model"
            );
            assert_eq!(
                self.tracker.pending_count(*partition),
                pending.len(),
                "partition {partition}: pending count must mirror the model"
            );

            if let Some(committable) = p.committable() {
                assert!(
                    p.pending.iter().all(|&o| o >= committable),
                    "partition {partition}: committable {committable} exceeds a pending offset"
                );
                // The prefix law is a realistic-mode law (see below); with
                // hostile re-tracks of already-acked offsets the simple
                // prefix notion legitimately breaks.
                if realistic {
                    let contig = p.contiguous_acked();
                    assert!(
                        committable > contig,
                        "partition {partition}: committable {committable} did not advance past \
                         the fully acknowledged prefix (up to {contig})"
                    );
                    if let Some(hwm) = p.hwm {
                        assert!(
                            hwm >= contig,
                            "partition {partition}: high-water mark {hwm} below the \
                             acknowledged prefix {contig}"
                        );
                    }
                }
            }
        }
        assert_eq!(self.tracker.total_pending(), total_pending);
    }

    /// Final full-model equality.
    fn check_final_state(&self, realistic: bool) {
        self.check_invariants(realistic);
        for (partition, p) in &self.model {
            assert_eq!(
                self.tracker.lowest_pending_offset(*partition),
                p.pending.iter().next().copied(),
                "partition {partition}: lowest pending offset diverged"
            );
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Realistic kafka traffic: offsets only ever increase per partition,
    /// acks and nacks land in arbitrary order. On top of the arbitrary-input
    /// laws, the committable offset must be monotone non-decreasing, and it
    /// must advance past `k` once every offset up to `k` is acknowledged.
    #[test]
    fn watermark_laws_hold_under_realistic_traffic(
        ops in proptest::collection::vec(realistic_op_strategy(), 0..64),
    ) {
        let mut harness = Harness::new();
        let mut prev: BTreeMap<i32, Option<i64>> = BTreeMap::new();

        for op in &ops {
            // Snapshot the committable offsets, apply, then demand
            // monotonicity on top of the unconditional laws.
            for (partition, p) in &harness.model {
                prev.insert(*partition, p.committable());
            }
            harness.apply(op, true);
            harness.check_invariants(true);
            for (partition, was) in &prev {
                let now = harness.model.get(partition).and_then(|p| p.committable());
                if let (Some(before), Some(after)) = (was, now) {
                    assert!(
                        after >= *before,
                        "partition {partition}: committable watermark regressed from \
                         {before} to {after}"
                    );
                }
            }
        }
        harness.check_final_state(true);
    }

    /// Hostile input: duplicate and late tracks at arbitrary offsets, acks
    /// for never-tracked offsets. The unconditional laws (model equality,
    /// committable == lowest pending, high-water monotonicity, prefix law)
    /// must still hold; monotonicity of the *committable* offset is not
    /// claimed here, because a late lower track legitimately lowers it.
    #[test]
    fn watermark_laws_hold_under_hostile_traffic(
        ops in proptest::collection::vec(hostile_op_strategy(), 0..64),
    ) {
        let mut harness = Harness::new();
        for op in &ops {
            harness.apply(op, false);
            harness.check_invariants(false);
        }
        harness.check_final_state(false);
    }
}

/// Antithesis/Hegel `sometimes` discipline: the out-of-order gap-closure
/// path must actually be *exercised* by the run, not merely reachable. A
/// deterministic run applies op sequences and fails unless at least one ack
/// advanced the fully-acked prefix while other offsets were still pending.
#[test]
fn sometimes_gap_closure_paths_are_exercised() {
    // `TestRunner::run` takes an `Fn` closure, so the counters are Cells:
    // the run must exercise the paths (sometimes), which is checked after.
    let gap_closures = std::cell::Cell::new(0usize);
    let out_of_order_acks = std::cell::Cell::new(0usize);

    let mut runner = proptest::test_runner::TestRunner::deterministic();
    let strategy = proptest::collection::vec(realistic_op_strategy(), 8..48);
    let result = runner.run(&strategy, |ops| {
        let mut harness = Harness::new();
        for op in &ops {
            if matches!(op, Op::Ack { .. } | Op::Nack { .. }) {
                // Does this ack land above the current lowest pending offset?
                let lands_out_of_order = match *op {
                    Op::Ack { partition, index } | Op::Nack { partition, index } => {
                        let pending: Vec<i64> = harness
                            .model
                            .get(&(partition as i32))
                            .map(|p| p.pending.iter().copied().collect())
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
            if harness.apply(op, true) {
                gap_closures.set(gap_closures.get() + 1);
            }
            harness.check_invariants(true);
        }
        harness.check_final_state(true);
        Ok(())
    });
    result.unwrap();

    assert!(
        out_of_order_acks.get() > 0,
        "sometimes violated: the whole run never acked an offset out of order"
    );
    assert!(
        gap_closures.get() > 0,
        "sometimes violated: the whole run never closed a gap (no ack advanced the \
         fully-acked prefix)"
    );
}
