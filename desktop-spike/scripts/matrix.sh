#!/usr/bin/env bash
# Runs every Electron scenario 3x for A, B (16 ms trailing) and B with leading-edge flush.
cd "$(dirname "$0")/.."
for r in 1 2 3; do
  for sc in S0 S1 S2 S3 S4 S5; do
    for v in A B; do bun run bench/run.ts --variant=$v --scenario=$sc --tag=-r$r >/dev/null 2>&1 || echo "FAIL $v $sc $r"; done
    FLUSH_MODE=leading bun run bench/run.ts --variant=B --scenario=$sc --tag=-r$r >/dev/null 2>&1 || echo "FAIL Blead $sc $r"
  done
  for v in A B; do bun run bench/run.ts --variant=$v --scenario=S4 --p.mb=300 --p.rate=8 --tag=-300MB-r$r >/dev/null 2>&1 || echo "FAIL $v S4-300 $r"; done
done
echo ALLDONE
