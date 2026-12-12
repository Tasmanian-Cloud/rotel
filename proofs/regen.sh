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
# pinned Aeneas Lean backend linked at proofs/.box/aeneas. On the fleet build
# box (nervous-system-twn) that is:
#
#   BOX=/home/ctown-admin/factory/apeiron-aeneas-build/identity
#   BACKEND=/home/ctown-admin/factory/.tools/aeneas-lean
#   proofs/regen.sh
#
# The charon/aeneas invocations take the shared aeneas.lock so concurrent
# proof lanes on the same box serialize:
#
#   flock /home/ctown-admin/factory/.target/aeneas.lock proofs/regen.sh
#
# The Lean build only reads the backend's prebuilt .lake tree (path
# dependency), so nothing under the backend directory is rebuilt.

set -eu

PROOF_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_DIR=$(CDPATH= cd -- "$PROOF_DIR/.." && pwd)

BOX=${AENEAS_BOX:-/home/ctown-admin/factory/apeiron-aeneas-build/identity}
CHARON="$BOX/charon"
CHARON_DRIVER="$BOX/charon-driver"
AENEAS="$BOX/aeneas"
LEAN_BACKEND_SRC=${AENEAS_LEAN_BACKEND:-/home/ctown-admin/factory/.tools/aeneas-lean}
LOCK=${AENEAS_LOCK:-/home/ctown-admin/factory/.target/aeneas.lock}

for f in "$CHARON" "$CHARON_DRIVER" "$AENEAS"; do
    [ -f "$f" ] && [ -x "$f" ] || { echo "missing tool: $f" >&2; exit 2; }
done
[ -d "$LEAN_BACKEND_SRC" ] || { echo "missing Lean backend: $LEAN_BACKEND_SRC" >&2; exit 2; }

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
CHARON_TOOLCHAIN=$("$CHARON" toolchain-version)
SYSROOT="$PROOF_DIR/.box/aeneas-sysroot/$CHARON_TOOLCHAIN"
export CHARON_MIRI_SYSROOT="$SYSROOT"
export CHARON_MIRI_SYSROOTS="$SYSROOT"
export MIRI_SYSROOT="$SYSROOT"

run_extract() {
    mkdir -p "$PROOF_DIR/lean" "$PROOF_DIR/extract/target"
    "$CHARON" cargo --preset aeneas \
        --dest-file "$LLBC" \
        --start-from crate::w_jittered_delay_ms \
        --start-from crate::w_raise_watermark \
        --start-from crate::w_raise_line_watermark \
        --start-from crate::w_line_end_offset \
        -- --manifest-path "$PROOF_DIR/extract/Cargo.toml" --offline --lib \
           --target-dir "$EXTRACT_TARGET"
    "$AENEAS" -backend lean -dest "$PROOF_DIR/lean" -no-progress-bar "$LLBC"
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
"$CHARON" toolchain-version
"$AENEAS" -version
sha256sum "$LLBC" "$GENERATED"
