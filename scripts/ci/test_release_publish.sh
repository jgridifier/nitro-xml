#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Catches: release driver missing VERSION single-source, defaulting to real publish, or ignoring tag/manifest/CHANGELOG drift.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

# Catches: accidental real publish as the default.
grep -q 'DRY_RUN="${DRY_RUN:-1}"' scripts/ci/release_publish.sh
grep -q 'DRY_RUN=1' .github/workflows/release.yml || grep -q 'dry_run' .github/workflows/release.yml

# Catches: tag/version drift — VERSION must exist and be semver-ish.
ver="$(tr -d '[:space:]' < VERSION)"
[[ "$ver" =~ ^[0-9]+\.[0-9]+\.[0-9]+([-.][0-9A-Za-z.]+)?$ ]]

# Catches: workflow not wired to the script / missing OIDC permissions for provenance.
grep -q 'scripts/ci/release_publish.sh' .github/workflows/release.yml
grep -q 'id-token: write' .github/workflows/release.yml

# Catches: VERSION / manifest / CHANGELOG drift on main before a release tag is ever pushed.
SKIP_NPM=1 SKIP_CRATES=1 SKIP_PYPI=1 DRY_RUN=1 bash scripts/ci/release_publish.sh >/dev/null

# Synthetic failure-mode tests (isolated temp copy; no network or builds).
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

setup_copy() {
  local dst="$1"
  rm -rf "$dst"
  mkdir -p "$dst/scripts/ci" "$dst/packages/nitro-xml" "$dst/packages/nitro-xml-react" \
    "$dst/rs/crates/nitro-xml-py" "$dst/python"
  cp scripts/ci/release_publish.sh "$dst/scripts/ci/"
  cp scripts/ci/publish_packages.json "$dst/scripts/ci/"
  cp VERSION CHANGELOG.md "$dst/"
  cp packages/nitro-xml/package.json "$dst/packages/nitro-xml/"
  cp packages/nitro-xml-react/package.json "$dst/packages/nitro-xml-react/"
  cp rs/Cargo.toml "$dst/rs/"
  cp rs/crates/nitro-xml-py/Cargo.toml "$dst/rs/crates/nitro-xml-py/"
  cp python/pyproject.toml "$dst/python/"
}

setup_copy "$TMP/case"

# 1. Matching tag passes.
GITHUB_REF_TYPE=tag GITHUB_REF_NAME="v${ver}" SKIP_NPM=1 SKIP_CRATES=1 SKIP_PYPI=1 \
  bash "$TMP/case/scripts/ci/release_publish.sh" >/dev/null

# 2. Catches: v0.2.0 tag-vs-VERSION mismatch (run 45022603413 failure mode) must fail fast.
if GITHUB_REF_TYPE=tag GITHUB_REF_NAME="v0.2.0" SKIP_NPM=1 SKIP_CRATES=1 SKIP_PYPI=1 \
  bash "$TMP/case/scripts/ci/release_publish.sh" >/dev/null 2>"$TMP/tag.err"; then
  echo "test_release_publish: expected tag mismatch to fail" >&2
  exit 1
fi
grep -q "tag v0.2.0 != v${ver} (VERSION file)" "$TMP/tag.err"

# 3. Catches: manifest drift must fail instead of silently downgrading package.json to VERSION.
python3 - "$TMP/case/packages/nitro-xml/package.json" <<'PY'
import json, sys
from pathlib import Path
p = Path(sys.argv[1])
d = json.loads(p.read_text())
d["version"] = "0.2.0"
p.write_text(json.dumps(d, indent=2) + "\n")
PY
if SKIP_NPM=1 SKIP_CRATES=1 SKIP_PYPI=1 bash "$TMP/case/scripts/ci/release_publish.sh" >/dev/null 2>"$TMP/drift.err"; then
  echo "test_release_publish: expected manifest drift to fail" >&2
  exit 1
fi
grep -q "version/changelog drift detected" "$TMP/drift.err"

# 4. Catches: SYNC_VERSIONS=1 must re-align all manifests (including nitro-xml-py).
python3 - "$TMP/case/rs/crates/nitro-xml-py/Cargo.toml" <<'PY'
import re, sys
from pathlib import Path
p = Path(sys.argv[1])
p.write_text(re.sub(r'(?m)^version = "[^"]+"', 'version = "0.2.0"', p.read_text(), count=1))
PY
SYNC_VERSIONS=1 SKIP_NPM=1 SKIP_CRATES=1 SKIP_PYPI=1 bash "$TMP/case/scripts/ci/release_publish.sh" >/dev/null
SKIP_NPM=1 SKIP_CRATES=1 SKIP_PYPI=1 bash "$TMP/case/scripts/ci/release_publish.sh" >/dev/null

# 5. Catches: missing CHANGELOG section for VERSION must fail.
printf "# Changelog\n\n## 0.2.0 — 2026-11-20\n" > "$TMP/case/CHANGELOG.md"
if SKIP_NPM=1 SKIP_CRATES=1 SKIP_PYPI=1 bash "$TMP/case/scripts/ci/release_publish.sh" >/dev/null 2>"$TMP/cl.err"; then
  echo "test_release_publish: expected missing CHANGELOG section to fail" >&2
  exit 1
fi
grep -q "CHANGELOG.md has no '## ${ver}' section" "$TMP/cl.err"

echo "test_release_publish: ok (VERSION=$ver)"
