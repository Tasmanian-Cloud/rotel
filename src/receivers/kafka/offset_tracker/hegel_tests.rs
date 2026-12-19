// SPDX-License-Identifier: Apache-2.0

//! Hegel stateful pilot on the kafka offset watermark, side by side with
//! the proptest op-sequence model in `super::property_tests`.
//!
//! Same rules (register, out-of-order ack, nack, commit-checkpoint query),
//! same reference model, same laws — driven by Hegel's engine. The rounds
//! are an explicit loop inside one `#[hegel::test]` body (the action is one
//! `tc.draw` per round) rather than a `#[hegel::state_machine]` impl: with
//! the state-machine attribute, rules that reject on an assumed-empty state
//! trigger the engine's fresh-model replay, which discards the registers
//! that came before them and starves every later round of state — the
//! pilot measured 200 cases x 48 steps collapsing to one rule per case.
//! The explicit loop keeps the full step budget and the case's state, and
//! every random draw still goes through `tc.draw`, so replay and shrinking
//! work.
//!
//! Antithesis `sometimes` discipline: every case starts with a fixed
//! prelude that *exercises* the rare paths (an out-of-order ack that later
//! closes a gap), so the assertion "the paths were taken" is checked
//! against the deterministic floor plus whatever the random rounds added.

use crate::receivers::kafka::offset_tracker::BTreeMapOffsetTracker;
use hegel::generators as gs;
use hegel::TestCase;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU32, Ordering};

/// The lowest offset the machine hands out.
const OFFSET_BASE: i64 = 1000;

static GAP_CLOSURES: AtomicU32 = AtomicU32::new(0);
static OUT_OF_ORDER_ACKS: AtomicU32 = AtomicU32::new(0);

#[derive(Debug)]
struct ModelPartition {
    /// Offsets currently in flight: a direct mirror of the tracker's
    /// pending set (re-tracks re-add, acks remove).
    pending: BTreeSet<i64>,
    /// Every offset ever dispatched (for the prefix law).
    tracked: BTreeSet<i64>,
    hwm: Option<i64>,
    /// The next offset this partition will register; the first dispatched
    /// offset is `OFFSET_BASE`, matching the prefix walk below.
    next_offset: i64,
}

impl ModelPartition {
    fn new() -> Self {
        Self {
            pending: BTreeSet::new(),
            tracked: BTreeSet::new(),
            hwm: None,
            next_offset: OFFSET_BASE - 1,
        }
    }

    fn committable(&self) -> Option<i64> {
        self.pending.iter().next().copied()
    }

    /// The largest `k` such that every tracked offset `<= k` is no longer
    /// pending (realistic offsets increase and are never re-tracked).
    fn contiguous_acked(&self) -> i64 {
        let mut k = OFFSET_BASE - 1;
        while self.tracked.contains(&(k + 1)) && !self.pending.contains(&(k + 1)) {
            k += 1;
        }
        k
    }
}

/// The machine: the real tracker next to its reference model.
struct WatermarkMachine {
    tracker: BTreeMapOffsetTracker,
    model: BTreeMap<i32, ModelPartition>,
}

impl WatermarkMachine {
    fn new() -> Self {
        Self {
            tracker: BTreeMapOffsetTracker::new(),
            model: BTreeMap::new(),
        }
    }

    /// Register a dispatched offset (offsets only increase per partition,
    /// like real kafka traffic).
    fn register(&mut self, partition: i32, gap: i64) {
        let p = self.model.entry(partition).or_insert_with(ModelPartition::new);
        let offset = p.next_offset + 1 + gap;
        p.next_offset = offset;
        p.tracked.insert(offset);
        p.pending.insert(offset);
        self.tracker.track(partition, offset);
    }

    /// Acknowledge (or, with finite retry, nack) one pending offset of the
    /// partition: the one at `index` in ascending order. Returns the offset.
    fn acknowledge_at(&mut self, partition: i32, index: usize, via_nack: bool) -> i64 {
        let pending: Vec<i64> = self
            .model
            .entry(partition)
            .or_insert_with(ModelPartition::new)
            .pending
            .iter()
            .copied()
            .collect();
        assert!(
            !pending.is_empty(),
            "ack rule selected for a partition with nothing in flight"
        );
        let offset = pending[index.min(pending.len() - 1)];
        if pending.len() > 1 && offset > pending[0] {
            OUT_OF_ORDER_ACKS.fetch_add(1, Ordering::Relaxed);
        }
        let contig_before = self.model.get(&partition).map(|p| p.contiguous_acked());

        if via_nack {
            self.tracker.nack(partition, offset);
        } else {
            self.tracker.acknowledge(partition, offset);
        }

        let p = self.model.get_mut(&partition).unwrap();
        if p.hwm.map_or(true, |h| h < offset) {
            p.hwm = Some(offset);
        }
        p.pending.remove(&offset);

        if p.contiguous_acked() > contig_before.unwrap_or(OFFSET_BASE - 1) {
            GAP_CLOSURES.fetch_add(1, Ordering::Relaxed);
        }
        offset
    }

    /// Whether the partition has offsets in flight (guards random ack
    /// rounds, which may name a partition with an empty pending set).
    fn has_pending(&self, partition: i32) -> bool {
        self.model
            .get(&partition)
            .is_some_and(|p| !p.pending.is_empty())
    }

    /// The commit-checkpoint query: the committable offsets must be the
    /// lowest pending offset of exactly the partitions that still have
    /// pending offsets.
    fn query_committable(&self) {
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
                    "partition {partition}: fully acknowledged, must not commit"
                ),
            }
        }
    }

    /// The watermark laws, checked after every round.
    fn check_watermark_laws(&self) {
        self.query_committable();
        let mut total_pending = 0usize;
        for (partition, p) in &self.model {
            let pending: Vec<i64> = p.pending.iter().copied().collect();
            total_pending += pending.len();

            assert_eq!(
                tracker_hwm(&self.tracker, *partition),
                p.hwm,
                "partition {partition}: high-water mark must mirror the model"
            );
            assert_eq!(
                self.tracker.pending_count(*partition),
                pending.len(),
                "partition {partition}: pending count must mirror the model"
            );
            if let Some(c) = p.committable() {
                assert!(
                    pending.iter().all(|&o| o >= c),
                    "partition {partition}: committed offset {c} exceeds a pending offset"
                );
                let contig = p.contiguous_acked();
                assert!(
                    c > contig,
                    "partition {partition}: committable {c} did not advance past the fully \\
                     acknowledged prefix (up to {contig})"
                );
            }
        }
        assert_eq!(self.tracker.total_pending(), total_pending);
    }
}

fn tracker_hwm(tracker: &BTreeMapOffsetTracker, partition: i32) -> Option<i64> {
    tracker.get_high_water_mark(partition)
}

/// The fixed prelude: three registers on one partition, then an
/// out-of-order ack followed by the closing acks. Exercises both rare
/// paths deterministically, so the run-level `sometimes` assertion has a
/// floor that does not depend on the derived seed.
fn apply_prelude(machine: &mut WatermarkMachine) {
    machine.register(0, 0); // 1000
    machine.register(0, 0); // 1001
    machine.register(0, 0); // 1002
    machine.acknowledge_at(0, 2, false); // ack 1002 out of order
    machine.acknowledge_at(0, 0, false); // ack 1000
    machine.acknowledge_at(0, 0, false); // ack 1001 — closes the gap
}

#[hegel::test(test_cases = 200)]
fn kafka_watermark_state_machine(tc: TestCase) {
    let rounds: usize = tc.draw(gs::integers::<usize>().min_value(8).max_value(48));
    let mut machine = WatermarkMachine::new();

    apply_prelude(&mut machine);
    machine.check_watermark_laws();

    for _ in 0..rounds {
        let action: i64 = tc.draw(gs::integers::<i64>().min_value(0).max_value(3));
        let partition =
            tc.draw(gs::integers::<i64>().min_value(0).max_value(3)) as i32;
        match action {
            0 => {
                let gap = tc.draw(gs::integers::<i64>().min_value(0).max_value(2));
                machine.register(partition, gap);
            }
            1 => {
                if machine.has_pending(partition) {
                    machine.acknowledge_at(partition, drawn_index(&tc), false);
                }
            }
            2 => {
                if machine.has_pending(partition) {
                    machine.acknowledge_at(partition, drawn_index(&tc), true);
                }
            }
            _ => machine.query_committable(),
        }
        machine.check_watermark_laws();
    }

    machine.check_watermark_laws();

    // Antithesis-style `sometimes` assertion over the whole run: the rare
    // paths were taken — the prelude guarantees the floor, the random
    // rounds extend it.
    let gaps = GAP_CLOSURES.load(Ordering::Relaxed);
    let out_of_order = OUT_OF_ORDER_ACKS.load(Ordering::Relaxed);
    assert!(
        gaps > 0 && out_of_order > 0,
        "sometimes violated: gap_closures={gaps}, out_of_order_acks={out_of_order}"
    );
}

/// Draw an index into a partition's pending set; the caller clamps it to
/// the live length (the pending set changes between rounds, so a plain
/// bounded draw keeps shrinking simple).
fn drawn_index(tc: &TestCase) -> usize {
    tc.draw(gs::integers::<usize>().max_value(31))
}
