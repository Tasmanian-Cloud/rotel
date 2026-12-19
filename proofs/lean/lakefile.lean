import Lake
open Lake DSL

package rotelProofs where
  leanOptions := #[
    { name := `autoImplicit, value := false },
    { name := `linter.style.nameCheck, value := false }
  ]

-- The Aeneas Lean backend is not vendored. Point `proofs/.box/aeneas-lean` at an
-- installation of the pinned release (sha256 in `proofs/PINS`):
--   ln -sfn "$AENEAS_LEAN_BACKEND" proofs/.box/aeneas-lean
-- See `proofs/README.md` for the full reproduction recipe (it documents
-- AENEAS_LEAN_BACKEND and the other machine-specific variables).
--
-- The backend's transitive dependencies (Mathlib and friends) are also not
-- rebuilt: on the build box they are already materialized and built inside
-- the backend installation's own `.lake/packages`, so every one of them is
-- path-required from there and Lake reuses the existing builds in place.
-- On a fresh host, drop the `require ... from ".box/aeneas/.lake/packages/…"`
-- lines and let Lake resolve the git dependencies normally (then run
-- `lake exe cache get` before building).
require mathlib from "../.box/aeneas-lean/.lake/packages/mathlib"
require batteries from "../.box/aeneas-lean/.lake/packages/batteries"
require aesop from "../.box/aeneas-lean/.lake/packages/aesop"
require proofwidgets from "../.box/aeneas-lean/.lake/packages/proofwidgets"
require plausible from "../.box/aeneas-lean/.lake/packages/plausible"
require Qq from "../.box/aeneas-lean/.lake/packages/Qq"
require Cli from "../.box/aeneas-lean/.lake/packages/Cli"
require LeanSearchClient from "../.box/aeneas-lean/.lake/packages/LeanSearchClient"
require importGraph from "../.box/aeneas-lean/.lake/packages/importGraph"

require aeneas from "../.box/aeneas-lean"

@[default_target]
lean_lib RotelExtract where
  roots := #[`RotelExtract]
