/-
The axiom audit.

Every theorem the gate requires is printed with `#print axioms`. A green
run shows only the standard three (`propext`, `Classical.choice`,
`Quot.sound`) for every theorem — no `sorryAx`, no custom axioms. A
theorem that is not printed here is not audited.
-/
import RotelExtract.Laws

#print axioms RotelExtract.Laws.raise_watermark_never_regresses
#print axioms RotelExtract.Laws.raise_watermark_is_max
#print axioms RotelExtract.Laws.raise_line_watermark_never_regresses
#print axioms RotelExtract.Laws.raise_line_watermark_is_max_by_begin
#print axioms RotelExtract.Laws.line_end_offset_is_offset_plus_len
#print axioms RotelExtract.Laws.jittered_delay_is_positive
#print axioms RotelExtract.Laws.jittered_delay_bounded_by_backoff_plus_width
#print axioms RotelExtract.Laws.jittered_delay_bounded_by_half_width_for_positive_draws
