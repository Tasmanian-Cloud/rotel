# Rotel's proofs

*What is proved, how to reproduce it, and what is deliberately not proved.*

This package is the Charon → Aeneas → Lean4 pilot for Rotel. It follows the
wirefold/iotaDB pattern: one extraction root `#[path]`-includes the **real**
Rust sources, Charon lowers them to LLBC, Aeneas translates the LLBC to
Lean, and the handwritten Lean files prove laws about the generated
definitions. An axiom audit closes the package.

| piece | where | role |
|---|---|---|
| the extraction root | `extract/lib.rs` | `#[path]`-includes the real `src/pure/backoff.rs` and `src/pure/offsets.rs`; the `w_*` wrappers are Charon's roots |
| the generated Lean | `lean/RotelExtract.lean` | Aeneas's output over the real sources |
| the laws | `lean/RotelExtract/Laws.lean` | handwritten theorems about the generated definitions |
| the axiom audit | `lean/RotelExtract/Audit.lean` | `#print axioms` for every theorem |
| the pins | `PINS` | Aeneas release, Charon commit, Rust and Lean toolchains |
| the receipts | `RECEIPTS` | digests of the `.llbc` and generated `.lean` artifacts, `lake build` and `#print axioms` output |

## What is proved

The pure cores that production itself calls:

* **`pure::offsets::raise_watermark`** — the high-water-mark rule the kafka
  tracker applies on every acknowledgement
  (`src/receivers/kafka/offset_tracker.rs`). Laws: the mark never regresses;
  after `raise_watermark h o`, `h` is `Some max(h, o)`; the mark is `None`
  exactly when no offset was ever acknowledged.
* **`pure::offsets::raise_line_watermark`** — the same rule for the file
  tracker (`src/receivers/file/offset_tracker.rs`), over `LineOffset`s
  compared by begin offset.
* **`pure::offsets::LineOffset::end_offset`** — the resume-position
  arithmetic the file tracker persists (`offset + len`).

## What is deliberately NOT proved (the boundary)

* **The pending sets.** `ScalarLedger` / `LineLedger` keep pending offsets
  in `BTreeMap`s. The pinned Aeneas release has no map model: extracting
  those functions would turn `insert`/`remove`/`first` into opaque axioms,
  and a theorem about opaque axioms is vacuous. Their laws (committable =
  lowest pending; no committed offset above an unacked one; prefix
  advancement; watermark never rewinds) are covered by the stateful
  property tests in
  `src/receivers/kafka/offset_tracker/property_tests.rs`,
  `src/receivers/file/offset_tracker/property_tests.rs` and
  `src/receivers/kafka/offset_tracker/hegel_tests.rs` — each validated with mutation
  controls (see the verification report comment on pull request #8).
* **The retry-delay jitter laws.** `pure::backoff::jittered_delay_ms` is
  the jitter arithmetic `src/exporters/http/retry.rs` calls for every
  retry delay. It is extracted, but its laws — the result is always
  `>= 1`; it never reaches `backoff + width` where
  `width = max(backoff/2, 1)`; for a non-negative draw it stays at or
  below `backoff + width/2` — are NOT proved in Lean (no scalar
  `PartialEq` specification lemma in the pinned release). They are
  covered by the mutation-controlled property tests in
  `src/exporters/http/retry/property_tests.rs`.
* **The retry policy's wall-clock logic** (`Instant::now`, broadcast wake
 ups) — time-dependent, outside the pure extraction; covered by the
  property tests in `src/exporters/http/retry/property_tests.rs`.

Per the verification rules for this pilot (see the verification report
comment on pull request #8): nothing here invents a weaker hand-written model
and calls it a Charon/Aeneas proof — the hand-free theorems are about the
extracted definitions, and everything else is labelled a test.

## How to reproduce

On the shared build box (or any host with the pinned toolchain; see `PINS`),
inside a checkout of this branch:

```sh
# Machine-specific locations come from the environment; the script has no
# defaults and fails with a clear message when one of them is missing.
export AENEAS_BOX=/dir/with/the/pinned/charon+charon-driver+aeneas
export AENEAS_LEAN_BACKEND=/dir/of/the/prebuilt/lean-backend
export AENEAS_LOCK=/path/of/the/shared/lock

# 0. disk guard: keep the proof scratch tiny; df -h / first
mkdir -p proofs/.box && ln -sfn "$AENEAS_LEAN_BACKEND" proofs/.box/aeneas-lean

# 1. Charon: rotel-extract -> LLBC (run from the repo root so Source:
#    annotations stay relative and byte-stable). The script takes the shared
#    lock (flock "$AENEAS_LOCK") around the charon and aeneas calls.
SYSROOT=proofs/.box/aeneas-sysroot
export CHARON_MIRI_SYSROOT=$SYSROOT CHARON_MIRI_SYSROOTS=$SYSROOT MIRI_SYSROOT=$SYSROOT
"$AENEAS_BOX/charon" cargo --preset aeneas \
    --dest-file proofs/lean/rotel_extract.llbc \
    --start-from crate::w_jittered_delay_ms \
    --start-from crate::w_raise_watermark \
    --start-from crate::w_raise_line_watermark \
    --start-from crate::w_line_end_offset \
    -- --manifest-path proofs/extract/Cargo.toml --locked --offline --lib \
       --target-dir proofs/extract/target

# 1b. the script rewrites the absolute dest_file recorded in the LLBC
#     options to the repository-relative published path, so the committed
#     artifact never carries a machine path

# 2. Aeneas: LLBC -> Lean
"$AENEAS_BOX/aeneas" -backend lean -dest proofs/lean -no-progress-bar \
    proofs/lean/rotel_extract.llbc

# 3. Lean: build the backend-linked package, then the axiom audit
cd proofs/lean && ~/.elan/bin/lake build && ~/.elan/bin/lake env lean RotelExtract/Audit.lean
```

`RECEIPTS` records the exact runs: sha256 of the `.llbc` and of every
generated `.lean` file, the tool versions, the `lake build` result and the
`#print axioms` output.

## Receipts

See `RECEIPTS` (written by the green run; the digests there are checked
against this tree).
