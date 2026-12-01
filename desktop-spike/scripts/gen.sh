#!/usr/bin/env bash
# Generates TS from the repo protos into desktop-spike/src/gen without touching
# the repo's buf.gen.yaml. Only the three services the spike uses (plus deps).
set -euo pipefail
cd "$(dirname "$0")/../.."
go tool buf generate proto --template desktop-spike/buf.gen.yaml \
  --path proto/fugue/host/v1 --path proto/fugue/transcript/v1 --path proto/fugue/workspace/v1
