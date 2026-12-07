#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Catches: check_publish_names.sh must stay read-only (no register/publish) and
# must document the recommended triple (npm nitro-xml, crates nitro-xml, PyPI nitro-xml).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
SCRIPT="$ROOT/scripts/ci/check_publish_names.sh"
DOC="$ROOT/docs/PUBLISHING_NAMES.md"

# Catches: script must refuse to imply registration / must say read-only.
grep -q 'Does not register or publish' "$SCRIPT"
grep -q 'Never registers or publishes' "$SCRIPT"

# Catches: recommendations must stay aligned across script + doc + product name.
grep -q 'nitro-xml' "$SCRIPT"
grep -q '@nitro-xml/react' "$SCRIPT"
grep -q 'Recommended publish name' "$DOC"
grep -q '`nitro-xml`' "$DOC"
grep -q '`@nitro-xml/react`' "$DOC"

# Catches: dry help path must not hit the network in a way that fails offline CI
# for --help (no curl).
bash "$SCRIPT" --help | grep -q 'Never registers or publishes'

# Live check when network is available (report-only so a taken name fails the
# follow-up packaging work, not this unit smoke).
if curl -sI -A 'nitro-xml-name-check/0.1' https://registry.npmjs.org/ >/dev/null 2>&1; then
  bash "$SCRIPT" --report-only
else
  echo "test_check_publish_names: skip live registry probe (offline)"
fi

# --- Packaging readiness (#761): version alignment, current-version changelog, dry-run only, pack-check gates ---
cd "$ROOT"
ver="$(tr -d '[:space:]' < VERSION)"
python3 - <<'PY'
import json, re, sys, tomllib
from pathlib import Path
ver = Path("VERSION").read_text().strip()
assert re.fullmatch(r"\d+\.\d+\.\d+", ver), f"VERSION {ver!r} is not X.Y.Z"
manifest = json.loads(Path("scripts/ci/publish_packages.json").read_text())
names = {e["name"] for e in manifest["npm"]}
errs = []
for e in manifest["npm"]:
    p = Path("packages") / e["dir"] / "package.json"
    if not p.is_file():
        print(f"test_check_publish_names: {e['name']} not in tree yet (npm_pack_check --require-all gates this)")
        continue
    d = json.loads(p.read_text())
    if d["name"] != e["name"]: errs.append(f"{p}: name {d['name']} != {e['name']}")
    if d["version"] != ver: errs.append(f"{p}: version {d['version']} != {ver}")
    for f in ("dependencies", "peerDependencies", "optionalDependencies"):
        for dep, rng in d.get(f, {}).items():
            if dep in names and rng != f"^{ver}": errs.append(f"{p}: {f}.{dep} {rng} != ^{ver}")
ws = tomllib.loads(Path("rs/Cargo.toml").read_text())
if ws["workspace"]["package"]["version"] != ver: errs.append("rs/Cargo.toml workspace version")
for dep, spec in ws["workspace"]["dependencies"].items():
    if isinstance(spec, dict) and "path" in spec and spec.get("version") != ver: errs.append(f"rs/Cargo.toml dependency {dep} version")
for c in Path("rs/crates").glob("*/Cargo.toml"):
    v = tomllib.loads(c.read_text())["package"].get("version")
    if isinstance(v, str) and v != ver: errs.append(f"{c}: version {v}")
py = tomllib.loads(Path(manifest["pypi"]["dir"], "pyproject.toml").read_text())["project"]
if py["version"] != ver: errs.append(f"pyproject version {py['version']}")
if py["name"] != manifest["pypi"]["name"] or not py.get("license") or not py.get("readme"): errs.append("pyproject name/license/readme")
# CHANGELOG: a section for the current VERSION that names every new package.
log = Path("CHANGELOG.md").read_text()
m = re.search(rf"^## {re.escape(ver)}\b.*?(?=^## )", log, re.S | re.M)
if not m: errs.append(f"CHANGELOG.md has no {ver} section")
else:
    for n in sorted(names - {"nitro-xml", "@nitro-xml/react"}) + ["nitro-xml` on PyPI"]:
        if n not in m.group(0): errs.append(f"CHANGELOG {ver} does not mention {n}")
if errs:
    sys.exit("test_check_publish_names: " + "\n  ".join(errs))
print("test_check_publish_names: versions aligned at", ver)
PY

# Catches: a publish command without a dry-run flag creeping into a CI script. Real publishing lives only in
# release_publish.sh behind DRY_RUN=0 (default 1), which has its own check in test_release_publish.sh.
bad="$(grep -nE '(npm publish|twine upload|cargo publish|maturin publish|maturin upload)' scripts/ci/*.sh scripts/ci/*.mjs \
  | grep -v -e 'scripts/ci/release_publish.sh' -e 'scripts/ci/test_check_publish_names.sh' \
  | grep -vE '^[^:]+:[0-9]+:\s*(#|echo)' | grep -vE -e '--dry-run' -e 'cargo publish -n' || true)"
[[ -z "$bad" ]] || { echo "test_check_publish_names: publish command without dry-run flag:" >&2; echo "$bad" >&2; exit 1; }
grep -q 'DRY_RUN="${DRY_RUN:-1}"' scripts/ci/release_publish.sh
grep -q 'npm pack --dry-run' scripts/ci/release_publish.sh
grep -q 'npm pack --dry-run' scripts/ci/npm_pack_check.mjs

# Pack-check gates against a synthetic tree (npm pack --dry-run only; nothing is published).
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
mkdir -p "$T/root/packages/nitro-xml-node/dist" "$T/root/packages/nitro-xml/loader"
echo "$ver" > "$T/root/VERSION"
cat > "$T/m.json" <<JSON
{"npm":[{"dir":"nitro-xml-node","name":"@nitro-xml/node","kind":"wrapper","needsCore":false,"maxUnpackedBytes":262144},
        {"dir":"nitro-xml-vue","name":"@nitro-xml/vue","kind":"wrapper","needsCore":true,"maxUnpackedBytes":262144}]}
JSON
N="$T/root/packages/nitro-xml-node"
echo "export {};" > "$N/dist/index.js"; echo "export {};" > "$N/dist/index.d.ts"
echo "# node" > "$N/README.md"; echo MIT > "$N/LICENSE"
write_pkg() { cat > "$N/package.json" <<JSON
{"name":"@nitro-xml/node","version":"$1","license":"MIT","type":"module","types":"./dist/index.d.ts",
 "exports":{".":{"types":"./dist/index.d.ts","import":"./dist/index.js"}},"files":["dist","README.md","LICENSE"]}
JSON
}
pack() { (cd "$ROOT" && NITRO_PACK_ROOT="$T/root" NITRO_PACK_MANIFEST="$T/m.json" node scripts/ci/npm_pack_check.mjs "$T/out" "$@") ; }
write_pkg "$ver"
pack >/dev/null                                     # complete package passes; missing vue is PENDING
if pack --require-all >/dev/null 2>&1; then echo "test_check_publish_names: --require-all must fail on a missing package" >&2; exit 1; fi
write_pkg 0.2.0
if pack >/dev/null 2>"$T/err"; then echo "test_check_publish_names: version drift must fail" >&2; exit 1; fi; grep -q "AssertionError" "$T/err"
write_pkg "$ver"; rm "$N/README.md"
if pack >/dev/null 2>"$T/err"; then echo "test_check_publish_names: missing README must fail" >&2; exit 1; fi; grep -q "AssertionError" "$T/err"
echo "# node" > "$N/README.md"; rm "$N/LICENSE"
if pack >/dev/null 2>"$T/err"; then echo "test_check_publish_names: missing LICENSE must fail" >&2; exit 1; fi; grep -q "AssertionError" "$T/err"
echo MIT > "$N/LICENSE"
cat > "$N/package.json" <<JSON
{"name":"@nitro-xml/node","version":"$ver","license":"MIT","type":"module","exports":{".":{"import":"./dist/index.js"}},"files":["dist","README.md","LICENSE"]}
JSON
if pack >/dev/null 2>"$T/err"; then echo "test_check_publish_names: missing types must fail" >&2; exit 1; fi; grep -q "AssertionError" "$T/err"
cat > "$N/package.json" <<JSON
{"name":"@nitro-xml/node","version":"$ver","license":"MIT","type":"module","types":"./dist/index.d.ts","exports":{".":{"types":"./dist/index.d.ts","import":"./dist/index.js"}}}
JSON
if pack >/dev/null 2>"$T/err"; then echo "test_check_publish_names: missing files allowlist must fail" >&2; exit 1; fi; grep -q "AssertionError" "$T/err"

echo "test_check_publish_names: ok"
