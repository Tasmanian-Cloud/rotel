import Lake
open Lake DSL

package rotelProofs where
  leanOptions := #[
    { name := `autoImplicit, value := false },
    { name := `linter.style.nameCheck, value := false }
  ]

-- The Aeneas Lean backend is not vendored. Point `proofs/.box/aeneas` at an
-- installation of the pinned release (sha256 in `proofs/PINS`); on the build
-- box this is
--   ln -sfn /home/ctown-admin/factory/.tools/aeneas-lean proofs/.box/aeneas
-- See `proofs/README.md` for the full reproduction recipe.
--
-- The backend's transitive dependencies (Mathlib and friends) are also not
-- rebuilt: on the build box they are already materialized and built inside
-- the backend installation's own `.lake/packages`, so every one of them is
-- path-required from there and Lake reuses the existing builds in place.
-- On a fresh host, drop the `require ... from ".box/aeneas/.lake/packages/…"`
-- lines and let Lake resolve the git dependencies normally (then run
-- `lake exe cache get` before building).
require mathlib from "../../.box/aeneas/.lake/packages/mathlib"
require batteries from "../../.box/aeneas/.lake/packages/batteries"
require aesop from "../../.box/aeneas/.lake/packages/aesop"
require proofwidgets from "../../.box/aeneas/.lake/packages/proofwidgets"
require plausible from "../../.box/aeneas/.lake/packages/plausible"
require Qq from "../../.box/aeneas/.lake/packages/Qq"
require Cli from "../../.box/aeneas/.lake/packages/Cli"
require LeanSearchClient from "../../.box/aeneas/.lake/packages/LeanSearchClient"
require importGraph from "../../.box/aeneas/.lake/packages/importGraph"

require aeneas from "../../.box/aeneas/backends/lean"

@[default_target]
lean_lib RotelExtract where
  roots := #[`RotelExtract]
