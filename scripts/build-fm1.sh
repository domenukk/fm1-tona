#!/usr/bin/env bash
set -euo pipefail

ROOT="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
if [[ -z "${FM1_RUST:-}" ]]; then
    if [[ -d "$ROOT/../fm1-rust" ]]; then
        FM1_RUST="$ROOT/../fm1-rust"
    else
        FM1_RUST="/home/antigravity/fm1-rust"
    fi
fi
TC_RUSTC="${RUSTC:-/home/antigravity/fm1-toolchain/pi32v2-rustc/bin/rustc}"
TC_LLVM="${PI32V2_BIN:-/home/antigravity/fm1-toolchain/pi32v2-llvm/bin}"
if [[ -z "${FM1_CLI:-}" ]]; then
    if [[ -x "$FM1_RUST/target/release/fm1" ]]; then
        FM1_CLI="$FM1_RUST/target/release/fm1"
    else
        FM1_CLI="$(command -v fm1)"
    fi
fi

export RUSTC="$TC_RUSTC"
export PI32V2_BIN="$TC_LLVM"
export RUSTC_BOOTSTRAP=1
export CARGO_TARGET_PI32V2_NONE_LINKER="$FM1_RUST/fm1/scripts/pi32v2-ld.sh"
unset CARGO_TARGET_PI32V2_NONE_RUSTFLAGS

FEATURES="${1:-}"
EXTRA_ARGS=()
LD_SCRIPTS="-C link-arg=-L$FM1_RUST/fm1-assets -C link-arg=-Tfm1-assets.ld"
if [[ "$FEATURES" == "flash-storage" ]]; then
    EXTRA_ARGS=(--features flash-storage)
    LD_SCRIPTS="-C link-arg=-L$FM1_RUST/fm1-assets -C link-arg=-L$FM1_RUST/fm1/runtime -C link-arg=-Tfm1-assets.ld -C link-arg=-Tfm1-storage.x -C link-arg=--emit-relocs"
else
    EXTRA_ARGS=(--no-default-features)
fi

if [[ "${FM1_LOCKED:-1}" != "0" ]]; then
    EXTRA_ARGS=(--locked "${EXTRA_ARGS[@]}")
fi

export RUSTFLAGS="-Dlinker-messages $LD_SCRIPTS -C llvm-args=-pi32v2-large-program=true"

cd "$ROOT"
cargo build --profile firmware -p tona-fm1 \
    --target "$FM1_RUST/fm1/targets/pi32v2-none.json" \
    -Zbuild-std=core,alloc,compiler_builtins \
    -Zbuild-std-features=compiler-builtins-mem \
    -Zjson-target-spec \
    "${EXTRA_ARGS[@]}"

OUT="$ROOT/target/firmware"
mkdir -p "$OUT"
ELF="$ROOT/target/pi32v2-none/firmware/tona-fm1"
cp "$ELF" "$OUT/fm1-tona.elf"
"$FM1_CLI" package "$OUT/fm1-tona.elf"

# Build XIP-padded binary (with valid 32-byte app_area_head in the 0x120 header) for fm1-live --bin boot & flash-storage tests
python3 - "$OUT/fm1-tona.bin" "$OUT/fm1-tona_xip.bin" <<'PY'
import struct, sys
src, dst = sys.argv[1], sys.argv[2]
data = open(src, "rb").read()
total = 0x120 + len(data)
hdr = bytearray(0x120)
# Matches fm1/runtime/storage.c:311-316 app_area_head layout (+4=addr, +8=size, +12=attr, +16=name[16])
struct.pack_into("<HHIIBBH16s", hdr, 0, 0, 0, 0x02000120, total, 0x83, 0, 0, b"app_area_head\0\0\0")
open(dst, "wb").write(bytes(hdr) + data)
print(f"Wrote {dst}: {len(data)} app bytes (+0x120 XIP app_area_head)")
PY

"$TC_LLVM/llvm-size" "$OUT/fm1-tona.elf" || true
ls -lh "$OUT/fm1-tona."*
