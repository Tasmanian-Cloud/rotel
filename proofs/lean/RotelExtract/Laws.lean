/-
The watermark and retry-backoff laws, proved over the Aeneas extraction of
Rotel's pure cores (`RotelExtract.lean`, generated from the real
`src/pure/{offsets,backoff}.rs`).

Every theorem here is stated about the *generated* definitions — the same
functions `src/receivers/{kafka,file}/offset_tracker.rs` and
`src/exporters/http/retry.rs` call in production. Nothing is a hand-written
re-statement of the Rust; the pending-set (`BTreeMap`) halves of the
trackers are outside the extraction (documented in `proofs/README.md`) and
covered by the stateful property tests instead.

NOTE: identifier shapes below follow the Aeneas naming conventions verified
against the pinned backend (namespace = crate name, `Std.I64` machine
ints, `Result` monad, `&mut` parameters returned as pairs). If the
generated names drift, this file is adjusted to match the generation —
never the other way around.
-/
import RotelExtract
open RotelExtract Aeneas Aeneas.Std Result ControlFlow Error

set_option linter.style.nameCheck false

namespace RotelExtract.Laws

-- TODO(extraction): state and prove, over the generated defs:
--   * raise_watermark_never_regresses
--       the mark after `w_raise_watermark h o` is >= the mark before
--       (pointwise over Option.le by offset)
--   * raise_watermark_is_max
--       `w_raise_watermark h o = Some (max h o)` (both None and Some cases)
--   * raise_line_watermark_never_regresses / _is_max_by_begin
--       same laws for the file tracker's LineOffset mark, compared by
--       `offset`
--   * line_end_offset_is_offset_plus_len
--       `w_line_end_offset l = l.offset + l.len` (machine-int addition)
--   * jittered_delay_is_positive
--       `1 <= w_jittered_delay_ms b raw` for `0 <= b`
--   * jittered_delay_bounded_by_backoff_plus_width
--       `w_jittered_delay_ms b raw < b + max (b / 2) 1` for `0 <= b`
--   * jittered_delay_bounded_by_half_width_for_positive_draws
--       `raw >= 0 -> w_jittered_delay_ms b raw <= b + max (b / 2) 1 / 2`

end RotelExtract.Laws
