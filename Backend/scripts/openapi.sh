#!/usr/bin/env bash
# Regenerates the committed OpenAPI document from the implemented handlers.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo run -q -p medina-cli -- openapi > docs/api/openapi.json
echo "wrote docs/api/openapi.json"
