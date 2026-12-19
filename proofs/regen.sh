#!/bin/bash
# proofs/regen.sh — regenerate and check the Aeneas extraction of Rotel's
# pure cores, then build the Lean package and run the axiom audit.
#
#   proofs/regen.sh            regenerate RotelExtract.lean and build
#   proofs/regen.sh --check    regenerate and fail if it differs from the
#                              committed Lean file
#
# Runs on a host with the pinned toolchain (see PINS): charon + charon-driver
# + aeneas from an Aeneas installation, elan's lake/lean for v4.31.0, and the
# pinned Aeneas Lean backend linked at proofs/.box/aeneas-lean. The
# machine-specific locations come from the environment; there are no
# defaults:
#
#   AENEAS_BOX            directory holding the pinned charon, charon-driver
#                         and aeneas binaries
#   AENEAS_LEAN_BACKEND   directory of the prebuilt Aeneas Lean backend
#                         (lean-toolchain v4.31.0, prebuilt .lake tree)
#   AENEAS_LOCK           path of the shared lock that serializes the
#                         charon/aeneas invocations across proof lanes
#
# The script fails with a clear message when one of them is unset.
#
# The Lean build only reads the backend's prebuilt .lake tree (path
# dependency), so nothing under the backend directory is rebuilt.

set -eu

PROOF_DIR=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
REPO_DIR=$(CDPATH='' cd -- "$PROOF_DIR/.." && pwd)

for v in AENEAS_BOX AENEAS_LEAN_BACKEND AENEAS_LOCK; do
    [ -n "${!v:-}" ] || { echo "missing environment variable: $v (see the header of proofs/regen.sh)" >&2; exit 2; }
done
BOX=$AENEAS_BOX
CHARON="$BOX/charon"
CHARON_DRIVER="$BOX/charon-driver"
AENEAS="$BOX/aeneas"
LEAN_BACKEND_SRC=$AENEAS_LEAN_BACKEND
LOCK=$AENEAS_LOCK

for f in "$CHARON" "$CHARON_DRIVER" "$AENEAS"; do
    if [ ! -f "$f" ] || [ ! -x "$f" ]; then echo "missing tool: $f" >&2; exit 2; fi
done
[ -d "$LEAN_BACKEND_SRC" ] || { echo "missing Lean backend: $LEAN_BACKEND_SRC" >&2; exit 2; }

# Every charon/aeneas invocation takes the shared lock so concurrent proof
# lanes on the same host serialize.
locked() { flock "$LOCK" bash -c 'exec "$@"' _ "$@"; }

# Elan's shims (lake, lean) must be on PATH; the backend's lean-toolchain
# selects v4.31.0.
export PATH="$HOME/.elan/bin:$PATH"

# The backend's own lean-toolchain governs the lake build; link it where the
# lakefile's `require` path resolves. .box/ is gitignored (tools, not source).
mkdir -p "$PROOF_DIR/.box"
ln -sfn "$LEAN_BACKEND_SRC" "$PROOF_DIR/.box/aeneas-lean"

CRATE=rotel_extract
LLBC="$PROOF_DIR/lean/$CRATE.llbc"
GENERATED="$PROOF_DIR/lean/RotelExtract.lean"
EXTRACT_TARGET="$PROOF_DIR/extract/target"

cd "$REPO_DIR"

# Charon extracts with its own pinned rustc and needs std compiled with full
# MIR; keep the sysroot inside this lane so the shared cache is not touched.
CHARON_TOOLCHAIN=$(locked "$CHARON" toolchain-version)
SYSROOT="$PROOF_DIR/.box/aeneas-sysroot/$CHARON_TOOLCHAIN"
export CHARON_MIRI_SYSROOT="$SYSROOT"
export CHARON_MIRI_SYSROOTS="$SYSROOT"
export MIRI_SYSROOT="$SYSROOT"

run_extract() {
    mkdir -p "$PROOF_DIR/lean" "$PROOF_DIR/extract/target"
    locked "$CHARON" cargo --preset aeneas \
        --dest-file "$LLBC" \
        --start-from crate::w_jittered_delay_ms \
        --start-from crate::w_raise_watermark \
        --start-from crate::w_raise_line_watermark \
        --start-from crate::w_line_end_offset \
        -- --manifest-path "$PROOF_DIR/extract/Cargo.toml" --offline --lib \
           --target-dir "$EXTRACT_TARGET"
    # Charon records the --dest-file argument verbatim in the LLBC options
    # record; rewrite it to the repository-relative published path so the
    # committed artifact never carries a machine path. This must happen
    # before anything hashes or publishes the file.
    sed -i "s|\"dest_file\"[[:space:]]*:[[:space:]]*\"[^\"]*\"|\"dest_file\":\"proofs/lean/$CRATE.llbc\"|" "$LLBC"
    locked "$AENEAS" -backend lean -dest "$PROOF_DIR/lean" -no-progress-bar "$LLBC"
    # Aeneas may leave trailing blanks; normalize so --check is byte-stable.
    sed -i 's/[[:blank:]]*$//' "$GENERATED"
}

run_lean() {
    (cd "$PROOF_DIR/lean" && lake build RotelExtract.Laws && lake env lean RotelExtract/Audit.lean)
}

case "${1:-}" in
--check)
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    cp "$GENERATED" "$tmp/RotelExtract.committed.lean"
    "$0" --regen-only
    if ! diff -u "$tmp/RotelExtract.committed.lean" "$GENERATED"; then
        echo "stale: RotelExtract.lean does not match regeneration from current source" >&2
        exit 1
    fi
    echo "extraction is fresh"
    run_lean
    ;;
--regen-only)
    flock "$LOCK" "$0" --regen-locked
    ;;
--regen-locked)
    run_extract
    ;;
"")
    flock "$LOCK" "$0" --regen-locked
    run_lean
    ;;
*)
    echo "usage: $0 [--check|--regen-only|--regen-locked]" >&2
    exit 2
    ;;
esac

echo "== receipts =="
locked "$CHARON" toolchain-version
locked "$AENEAS" -version
sha256sum "$LLBC" "$GENERATED"
