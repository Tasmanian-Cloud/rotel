# caretaker lint baseline

Measurements backing the `[lints]` section of `Cargo.toml`: which lints are
denied today (zero violations) and which are deferred because they fire on
the current codebase. Re-measure after burning down a lint, then flip it to
`deny`.

Toolchain: rustc/clippy 1.91.1 (pinned in `rust-toolchain.toml`).
Command used for the per-lint counts:

```sh
cargo clippy --all-targets --message-format=json -W clippy::<lint> ... \
  | grep -o '"code":{"code":"clippy::[a-z_]*"' | sort | uniq -c | sort -rn
```

## Denied today (zero current violations)

| Lint | Where | Violations |
|---|---|---|
| `clippy::unsafe_op_in_unsafe_fn` | `[lints.rust]` | 0 |

## Default warning baseline (measured 2026-12-12, this branch)

`cargo clippy --all-targets` on the branch emits 211 warning diagnostics
(lib + tests + bins, before duplicate collapsing), plus 12 `deprecated`
rustc warnings (opentelemetry semconv renames and one
`aws_config::BehaviorVersion`). Top offenders, all `warn`-by-default clippy
style/pedantic-adjacent lints:

| Lint | Count |
|---|---|
| `collapsible_if` | 59 |
| `default_constructed_unit_structs` | 11 |
| `derivable_impls` | 9 |
| `needless_borrows_for_generic_args` | 8 |
| `nonminimal_bool` | 6 |
| `new_without_default` | 6 |
| `needless_borrow` | 6 |
| `useless_conversion` | 5 |
| `too_many_arguments` | 5 |
| `needless_return` | 5 |
| `cloned_ref_to_slice_refs` | 5 |
| `bool_assert_comparison` | 5 |
| `ptr_arg` | 4 |
| `inconsistent_digit_grouping` | 4 |
| `type_complexity` | 3 |
| `result_large_err` | 3 |
| `map_flatten` | 3 |
| `manual_ok_err` | 3 |
| `manual_is_multiple_of` | 3 |
| long tail (22 lints) | 1-2 each |

`collapsible_if` (59) is auto-fixable via `cargo clippy --fix` and is the
cheapest first burn-down.

## Lints deliberately NOT denied yet

Enabling these today would turn existing code into errors; the counts below
are the burn-down target. Counts marked "clippy" were measured with the lint
enabled as a warning; counts marked "grep" are static-text approximations
(`grep -rE` over `src/` + `benches/`), to be confirmed with clippy before
enabling.

| Lint | Count | Method |
|---|---|---|
| `allow_attributes_without_reason` | 64 diagnostics at commit `40d0445` (34 bare `#[allow(` sites by grep) | clippy + grep |
| `clippy::unwrap_used` | ~1200 `.unwrap()` sites | grep |
| `clippy::expect_used` | ~164 `.expect(` sites | grep |
| `clippy::as_conversions` | ~147 numeric `as` casts | grep |
| `clippy::arithmetic_side_effects` | not greppable; measure with clippy before enabling | pending |
| `clippy::missing_panics_doc` | not measured | pending |
| `clippy::missing_safety_doc` | not measured | pending |

Suggested order: `collapsible_if` (auto-fix) -> `default_constructed_unit_structs`
(auto-fix) -> `derivable_impls` (auto-fix) -> restriction lints, module by
module, flipping each to `deny` in `[lints.clippy]` when it reaches zero.
