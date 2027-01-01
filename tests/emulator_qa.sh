#!/usr/bin/env bash
set -euo pipefail

ROOT="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
cd "$ROOT"

if [[ -z "${FM1_LIVE:-}" ]]; then
    if command -v fm1-live >/dev/null 2>&1; then
        FM1_LIVE="$(command -v fm1-live)"
    else
        FM1_LIVE="/home/antigravity/fm1-emu/target/release/fm1-live"
    fi
fi

XIP_BIN="${XIP_BIN:-target/firmware/fm1-tona_xip.bin}"
if [[ ! -x "$FM1_LIVE" ]]; then
    echo "ERROR: fm1-live not executable: $FM1_LIVE" >&2
    exit 1
fi
if [[ ! -f "$XIP_BIN" ]]; then
    echo "ERROR: XIP binary not found: $XIP_BIN" >&2
    exit 1
fi

mkdir -p build

echo "=== Check 1: 6 s Monkey Business benchmark + Audio QA ==="
OUT6="$(FM1_BENCH_KEYS="600:PLAY,660:PLAY^" \
    FM1_BENCH_WAV=build/monkey_business.raw \
    "$FM1_LIVE" --bin "$XIP_BIN" --entry 0x02000120 --bench 6000 2>&1)"
echo "$OUT6"
echo "$OUT6" | grep -q "starved: 0" || {
    echo "FAIL: 6 s benchmark reported audio starvation" >&2
    exit 1
}
python3 tests/check_audio.py build/monkey_business.raw build/monkey_business.wav

echo ""
echo "=== Check 2: 20 s interactive torture test + Audio QA ==="
TORTURE_KEYS="600:PLAY,660:PLAY^,1000:SEQ,1080:SEQ^,1500:D#4,1580:D#4^,2000:EDIT,2080:EDIT^,2500:G#3,2580:G#3^,3000:e2:+3,3500:e3:+2,4000:G#4,4080:G#4^,4500:e2:+7,5000:e4:+5,5500:C#5,5580:C#5^,6000:C4@110,6300:C4^,6500:E4@90,6800:E4^,7000:G4@120,7300:G4^,7500:D#5,7580:D#5^,8000:HOME,8080:HOME^,8500:FX,8580:FX^,9000:FX,9080:FX^,9500:F3,9580:F3^,10000:G3,10080:G3^,10500:SEL,10580:SEL^,11000:F3,11080:F3^,11500:F3,11580:F3^,12000:SEL,12080:SEL^,12500:GLO,12580:GLO^,13000:A#4,13080:A#4^,13500:ARP,13580:ARP^,14000:ARP,14080:ARP^,14500:C4@100,14800:C4^,15000:E4@80,15300:E4^,15500:HOME,15580:HOME^,16000:HOME,16080:HOME^,16500:F3,16580:F3^,17000:G3,17080:G3^,17500:LFO,17580:LFO^,18000:ENV,18080:ENV^"
OUT20="$(FM1_BENCH_KEYS="$TORTURE_KEYS" \
    FM1_BENCH_WAV=build/torture.raw \
    "$FM1_LIVE" --bin "$XIP_BIN" --entry 0x02000120 --bench 20000 2>&1)"
echo "$OUT20"
echo "$OUT20" | grep -q "starved: 0" || {
    echo "FAIL: 20 s interactive torture test reported audio starvation" >&2
    exit 1
}
python3 tests/check_audio.py build/torture.raw build/torture.wav

echo ""
echo "=== Check 3: 2.2 s strict hardware alignment/trap audit ==="
OUT_STRICT="$(FM1_STRICT=1 FM1_STRICT_LOG=1 \
    FM1_BENCH_KEYS="600:PLAY,660:PLAY^" \
    "$FM1_LIVE" --bin "$XIP_BIN" --entry 0x02000120 --bench 2200 2>&1)"
echo "$OUT_STRICT"
TRAPS="$(echo "$OUT_STRICT" | grep -ciE "trap|misalign" || true)"
echo "Strict trap/misalign lines: $TRAPS"
if [[ "$TRAPS" -ne 0 ]]; then
    echo "FAIL: strict audit reported $TRAPS trap/misalign line(s)" >&2
    exit 1
fi

echo ""
echo "ALL EMULATOR QA CHECKS PASSED"
