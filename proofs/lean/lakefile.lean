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
require aeneas from "../../.box/aeneas/backends/lean"

@[default_target]
lean_lib RotelExtract where
  roots := #[`RotelExtract]
