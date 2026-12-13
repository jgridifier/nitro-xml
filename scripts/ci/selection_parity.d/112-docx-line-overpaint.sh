#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
set -euo pipefail
echo "selection: docx line-end typing does not overpaint (#1045)"
node tests/interaction/docx-line-overpaint.mjs
