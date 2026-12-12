// SPDX-License-Identifier: Apache-2.0

//! Property tests for `NestedBatch`: item conservation (no drop, no
//! duplication), order preservation, split-size bounds, empty-batch edges,
//! and the disabled passthrough.
//!
//! Every law here was validated with a mutation control (see
//! `proofs/README.md`): breaking the corresponding line in `batch.rs` must
//! turn the property red with a shrunk counterexample.

use super::{BatchSizer, BatchSplittable, NestedBatch};
use proptest::prelude::*;
use std::time::Duration;

/// A synthetic batch item: a bag of `n` logical units that splits at any
/// boundary. Keeps the properties free of OTLP protobuf scaffolding while
/// driving exactly the same `offer`/`split` machinery production uses.
#[derive(Clone, Debug, PartialEq)]
struct Units(u32);

impl BatchSizer for Units {
    fn size_of(&self) -> usize {
        self.0 as usize
    }
}

impl BatchSplittable for Units {
    fn split(&mut self, split_n: usize) -> Self {
        let moved = split_n.min(self.0 as usize);
        self.0 -= moved as u32;
        Units(moved as u32)
    }
}

fn units_vec() -> impl Strategy<Value = Vec<Units>> {
    proptest::collection::vec((1u32..=12u32).prop_map(Units), 0..24)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Every offered unit is accounted for exactly once: harvested, still
    /// buffered, or dropped by the documented `TooManyItemsError` contract.
    /// The live buffer never exceeds `max_size`.
    #[test]
    fn offer_conserves_every_unit(
        max_size in 1usize..=64,
        offers in proptest::collection::vec(units_vec(), 0..8),
    ) {
        let mut batch = NestedBatch::<Units>::new(max_size, Duration::from_secs(3600), false);
        let mut expected_total = 0usize;
        let mut harvested_total = 0usize;
        let mut dropped_total = 0usize;
        let mut in_batch = 0usize;

        for offer in &offers {
            let offer_size: usize = offer.iter().map(|u| u.size_of()).sum();
            expected_total += offer_size;
            match batch.offer(offer.clone()) {
                Ok(Some(harvest)) => {
                    let h: usize = harvest.iter().map(|u| u.size_of()).sum();
                    prop_assert!(h <= max_size,
                        "harvested batch of {} units exceeds max_size {}", h, max_size);
                    harvested_total += h;
                    in_batch = in_batch + offer_size - h;
                }
                Ok(None) => {
                    in_batch += offer_size;
                }
                Err(_) => {
                    // Documented contract: an oversized offer discards the
                    // buffered batch and the rest of this offer (see the
                    // regression test below).
                    dropped_total += in_batch + offer_size;
                    in_batch = 0;
                }
            }
            prop_assert!(in_batch <= max_size,
                "live buffer holds {} units, above max_size {}", in_batch, max_size);
        }

        let leftover = batch.take_batch();
        let leftover_total: usize = leftover.iter().map(|u| u.size_of()).sum();
        prop_assert_eq!(leftover_total, in_batch);
        prop_assert!(leftover_total <= max_size);
        prop_assert_eq!(harvested_total + dropped_total + leftover_total, expected_total,
            "units were dropped or duplicated (max_size={}, offers={:?})",
            max_size, offers);
    }

    /// With 2-unit items against an odd max_size the buffered total can
    /// never hit max_size exactly, so nothing splits at an exact boundary
    /// (an exact split leaves a zero-size residue item — see
    /// offer_conserves_every_unit, which covers those); the harvested
    /// batches plus the leftover must be the offered sequence, in order.
    #[test]
    fn unit_order_is_preserved(
        max_size in (13usize..=63usize).prop_map(|m| if m % 2 == 0 { m + 1 } else { m }),
        // At most 5 items (10 units) per offer, so a crossing remainder can
        // never exceed max_size and trip the documented oversized-offer loss.
        offers in proptest::collection::vec(
            proptest::collection::vec(Just(Units(2)), 0..5),
            0..8,
        ),
    ) {
        let mut batch = NestedBatch::<Units>::new(max_size, Duration::from_secs(3600), false);
        let mut actual: Vec<Units> = Vec::new();
        for offer in &offers {
            if let Ok(Some(harvest)) = batch.offer(offer.clone()) {
                actual.extend(harvest);
            }
        }
        actual.extend(batch.take_batch());
        // The output refines the input: every offered item comes back whole
        // or as consecutive pieces that sum to its size, in the offered
        // order, with nothing extra and nothing missing.
        let mut pieces: Vec<u32> = actual.iter().map(|u| u.0).filter(|n| *n > 0).collect();
        pieces.reverse();
        let expected_sizes: Vec<u32> = offers.iter().flatten().map(|u| u.0).collect();
        let mut inputs = expected_sizes.into_iter().rev().collect::<Vec<_>>();
        while let Some(want) = inputs.pop() {
            let mut acc = 0u32;
            while acc < want {
                let piece = pieces.pop().unwrap_or_else(|| {
                    panic!("offered a unit of {want} but the output ran out (got {acc})")
                });
                acc += piece;
                prop_assert!(acc <= want,
                    "a piece of {} overshot its offered item of {} (pieces merged across items)",
                    piece, want);
            }
        }
        prop_assert!(pieces.is_empty(), "output carries units that were never offered");
    }

    /// A disabled batch is a passthrough: whatever is offered comes straight
    /// back, unchanged and in order.
    #[test]
    fn disabled_batch_is_a_passthrough(
        max_size in 1usize..=64,
        offers in proptest::collection::vec(units_vec(), 0..8),
    ) {
        let mut batch = NestedBatch::<Units>::new(max_size, Duration::from_secs(3600), true);
        for offer in &offers {
            let returned = batch.offer(offer.clone()).unwrap();
            prop_assert_eq!(returned.as_deref(), Some(offer.as_slice()),
                "disabled batching must return the offer unchanged");
        }
        prop_assert!(batch.take_batch().is_empty(), "disabled batch must buffer nothing");
    }
}

#[test]
fn empty_batch_edges() {
    let mut batch = NestedBatch::<Units>::new(8, Duration::from_secs(1), false);

    // A fresh batch holds nothing.
    assert!(batch.take_batch().is_empty());

    // Offering nothing changes nothing.
    let resp = batch.offer(Vec::new()).unwrap();
    assert!(resp.is_none());
    assert!(batch.take_batch().is_empty());

    // An exact fit flushes immediately: the fill loop runs, hits max_size
    // and takes the batch.
    let harvested = batch.offer(vec![Units(8)]).unwrap();
    assert_eq!(
        harvested.map(|h| h.iter().map(|u| u.size_of()).sum::<usize>()),
        Some(8),
        "an exact-fit offer harvests immediately"
    );
    // An exact-boundary split leaves a zero-size residue item behind (see
    // unit_order_is_preserved); it carries no units.
    assert_eq!(batch.take_batch().iter().map(|u| u.size_of()).sum::<usize>(), 0);
}

#[test]
fn single_item_larger_than_the_batch_errors() {
    let mut batch = NestedBatch::<Units>::new(8, Duration::from_secs(1), false);
    // A single item whose split leaves a remainder above max_size errors
    // (17 = 2*max + 1, mirroring the in-tree 21-into-10 test).
    assert!(batch.offer(vec![Units(9)]).is_ok(), "a 9-unit item splits into 8 + 1, which fits");
    assert!(batch.offer(vec![Units(17)]).is_err());
}

/// REGRESSION (known issue, documented so a future fix flips this
/// deliberately): `NestedBatch::offer` harvests the full batch with
/// `take_batch()` *before* validating the remaining offered items, and the
/// `TooManyItemsError` return path drops the harvested batch with it. The
/// pipeline caller (`generic_pipeline.rs`) treats the error as "drop this
/// message", so one oversized request silently discards every message
/// already buffered in the batch. This test pins the current behaviour; the
/// property `offer_conserves_every_unit` accounts the lost units under
/// `dropped_total`.
#[test]
fn regression_oversized_offer_drops_the_buffered_batch() {
    let mut batch = NestedBatch::<Units>::new(10, Duration::from_secs(1), false);
    assert!(batch.offer(vec![Units(6)]).unwrap().is_none());

    let err = batch.offer(vec![Units(21)]);
    assert!(err.is_err(), "an offer larger than max_size must error");

    // The buffered 6 units are gone with the error.
    let leftover = batch.take_batch();
    assert_eq!(
        leftover.iter().map(|u| u.size_of()).sum::<usize>(),
        0,
        "oversized offer discarded the previously buffered batch (known issue)"
    );
}
