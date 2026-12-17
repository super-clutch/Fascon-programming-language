#!/bin/sh
# tsoa_bench_ilp32.sh — 32 ビット（i686）の計測: 1.0.0（--ptr-bits 32 と当時のランタイム）と今の Fascon（--target i686）と
# 手書きの C（AoS）を、6 万タスクと 1,048,576 タスク（32 ビットのアリーナの上限 2^20）で、GCC / clang × -m32 -msse2
# -mfpmath=sse / -m32 -march=native のビルドを交互に走らせて測る
# the 32-bit (i686) benchmark: 1.0.0 (--ptr-bits 32 with its runtime), Fascon now (--target i686) and hand-written C
# (AoS) at 60,000 and 1,048,576 tasks (the 32-bit arena limit, 2^20), with GCC / clang × -m32 -msse2 -mfpmath=sse /
# -m32 -march=native builds run alternately
#
#   sh bench/tsoa_bench_ilp32.sh <1.0.0 の fascon / fascon 1.0.0> <今の fascon / fascon now> [回数 / rounds] [出力 / out dir]
#   python3 bench/tsoa_summary.py <出力 / out dir>/results.tsv --names "Fascon 1.0.0 (--ptr-bits 32),Fascon now (--target i686)"
set -e
BEFORE=$1
AFTER=$2
ROUNDS=${3:-5}
OUT=${4:-bench/tsoa-ilp32-build}
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT"
: > "$OUT/results.tsv"
BINS=""
for cap in 60000 1048576; do
    d="$OUT/$cap"
    mkdir -p "$d"
    sed "s/@CAP@/$cap/g" "$HERE/tsoa_bench.fsc.in" > "$d/tsoa_bench.fsc"
    "$BEFORE" build "$d/tsoa_bench.fsc" --out-dir "$d/before" --ptr-bits 32 > /dev/null
    "$AFTER" build "$d/tsoa_bench.fsc" --out-dir "$d/after" --target i686 > /dev/null
    "$AFTER" regions "$d/tsoa_bench.fsc" --lang en --target i686 > "$d/regions-after.txt"
    for cc in gcc clang; do
        for m in base native; do
            fl="-msse2 -mfpmath=sse"
            [ "$m" = native ] && fl="-march=native -mfpmath=sse"
            for v in before after; do
                "$cc" -m32 -O2 -std=c11 $fl -DNT=$cap -I"$d/$v" "$HERE/tsoa_harness.c" -o "$d/h-$v-$cc-$m" 2> /dev/null
                BINS="$BINS $d/h-$v-$cc-$m"
            done
        done
    done
done
r=1
while [ $r -le "$ROUNDS" ]; do
    for b in $BINS; do
        name=$(basename "$b")
        cap=$(basename "$(dirname "$b")")
        "$b" "$cap ${name#h-}" | sed "s/^/$r\t/" >> "$OUT/results.tsv"
    done
    r=$((r + 1))
done
echo "results: $OUT/results.tsv"
