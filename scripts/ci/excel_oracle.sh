#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Excel-saved values as the oracle (#641 M1). Recalculate every formula cell of
# the xlsx fixtures and compare with the value stored in the file. Report only:
# exits 0 on mismatches, non-zero only if the tool itself fails.
# Output: $OUT_DIR (default target/excel-oracle) / report.json and report.md.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$PWD
export PATH="$HOME/.cargo/bin:$PATH"
OUT_DIR=${OUT_DIR:-$ROOT/target/excel-oracle}
mkdir -p "$OUT_DIR"

echo "excel-oracle: building xlsx_excel_oracle"
( cd rs && cargo build --release -q -p nitro-xml-xlsx --example xlsx_excel_oracle )
BIN="${CARGO_TARGET_DIR:-$ROOT/rs/target}/release/examples/xlsx_excel_oracle"

mapfile -t FILES < <(python3 -I - "$ROOT" << 'PY'
import json, os, sys, zipfile
root = sys.argv[1]
manifest = json.load(open(os.path.join(root, "fixtures/manifest.json"), encoding="utf-8"))
for entry in manifest.get("fixtures", []):
    if entry.get("format") != "xlsx":
        continue
    path = os.path.join(root, entry["path"])
    if os.path.exists(path) and zipfile.is_zipfile(path):
        print(path)
PY
)
[ "${#FILES[@]}" -gt 0 ] || { echo "excel-oracle: no xlsx fixtures" >&2; exit 1; }

echo "excel-oracle: recalculating ${#FILES[@]} fixtures"
"$BIN" "${FILES[@]}" > "$OUT_DIR/raw.json"
python3 -I scripts/ci/excel_oracle.py "$OUT_DIR/raw.json" "$OUT_DIR/report.json" "$OUT_DIR/report.md"
