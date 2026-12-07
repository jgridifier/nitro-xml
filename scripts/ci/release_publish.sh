#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Multi-registry release driver. Default is DRY-RUN (no uploads).
#
# Single version source: repo-root VERSION (must match git tag v* when tagging,
# every package manifest, and a `## <VERSION>` section in CHANGELOG.md).
#
# Env:
#   DRY_RUN=1              (default) — npm pack --dry-run / cargo publish -n / pypi dry-run
#   DRY_RUN=0              — real publish (requires secrets / OIDC); never set in PRs
#   SKIP_NPM=1 SKIP_CRATES=1 SKIP_PYPI=1 — skip a registry
#   Real publishes (DRY_RUN=0) preflight NODE_AUTH_TOKEN, CARGO_REGISTRY_TOKEN, and
#   MATURIN_PYPI_TOKEN or ACTIONS_ID_TOKEN_REQUEST_URL for every registry not skipped.
#   SYNC_VERSIONS=1        — patch manifests in-place to match VERSION (default 0: fail on drift)
#   PACK_ASSETS=1          — pack .tgz / .whl / SHA256SUMS.txt into RELEASE_OUT_DIR (default 1 when DRY_RUN=0)
#   UPLOAD_GITHUB_ASSETS=1 — upload packed assets to GitHub Release v<VERSION> via gh (requires contents:write)
#   RELEASE_OUT_DIR=...    — output directory for packed assets (default: out/release)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

DRY_RUN="${DRY_RUN:-1}"
SYNC_VERSIONS="${SYNC_VERSIONS:-0}"
PACK_ASSETS="${PACK_ASSETS:-$([[ "$DRY_RUN" == "0" ]] && echo 1 || echo 0)}"
UPLOAD_GITHUB_ASSETS="${UPLOAD_GITHUB_ASSETS:-0}"
RELEASE_OUT_DIR="${RELEASE_OUT_DIR:-$ROOT/out/release}"

VERSION="$(tr -d '[:space:]' < VERSION)"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+([-.][0-9A-Za-z.]+)?$ ]]; then
  echo "release_publish: invalid VERSION=$VERSION" >&2
  exit 1
fi

echo "release_publish: version=${VERSION} dry_run=${DRY_RUN}"

# Fail fast on tag/version mismatch before building or modifying anything.
if [[ "${GITHUB_REF_TYPE:-}" == "tag" || -n "${RELEASE_TAG:-}" ]]; then
  tag="${RELEASE_TAG:-${GITHUB_REF_NAME:-}}"
  if [[ "$tag" != "v${VERSION}" ]]; then
    echo "release_publish: tag $tag != v${VERSION} (VERSION file)" >&2
    exit 1
  fi
fi

# Verify or (when SYNC_VERSIONS=1) synchronize all package manifests and CHANGELOG.md against VERSION.
check_or_sync_versions() {
  python3 - "$SYNC_VERSIONS" "${SKIP_CHANGELOG_CHECK:-0}" <<'PY'
import json
import re
import sys
import tomllib
from pathlib import Path

sync = sys.argv[1] == "1"
skip_changelog = sys.argv[2] == "1"
ver = Path("VERSION").read_text().strip()
errors = []

manifest = json.loads(Path("scripts/ci/publish_packages.json").read_text())
names = {e["name"] for e in manifest["npm"]}
for entry in manifest["npm"]:
    pkg = Path("packages") / entry["dir"] / "package.json"
    if not pkg.is_file():
        continue
    data = json.loads(pkg.read_text())
    if sync:
        changed = data.get("version") != ver
        data["version"] = ver
        for field in ("dependencies", "peerDependencies", "optionalDependencies"):
            for dep in data.get(field, {}):
                if dep in names and data[field][dep] != f"^{ver}":
                    data[field][dep] = f"^{ver}"
                    changed = True
        if changed:
            pkg.write_text(json.dumps(data, indent=2) + "\n")
    else:
        if data.get("version") != ver:
            errors.append(f"{pkg}: version {data.get('version')!r} != VERSION {ver!r}")
        for field in ("dependencies", "peerDependencies", "optionalDependencies"):
            for dep, rng in data.get(field, {}).items():
                if dep in names and rng != f"^{ver}":
                    errors.append(f"{pkg}: {field}.{dep} {rng!r} != '^{ver}'")

cargo_path = Path("rs/Cargo.toml")
if cargo_path.is_file():
    cargo_text = cargo_path.read_text()
    if sync:
        cargo_text2, n = re.subn(
            r'(?m)^version = "[^"]+"',
            f'version = "{ver}"',
            cargo_text,
            count=1,
        )
        if n != 1:
            raise SystemExit("release_publish: could not patch rs/Cargo.toml workspace version")
        cargo_text2 = re.sub(
            r'(nitro-xml(?:-opc|-render|-xlsx|-docx|-pptx|-wasm)? = \{ version = ")[^"]+(", path)',
            rf'\g<1>{ver}\2',
            cargo_text2,
        )
        if cargo_text2 != cargo_text:
            cargo_path.write_text(cargo_text2)
    else:
        ws = tomllib.loads(cargo_text)
        ws_ver = ws.get("workspace", {}).get("package", {}).get("version")
        if ws_ver != ver:
            errors.append(f"rs/Cargo.toml: workspace.package.version {ws_ver!r} != VERSION {ver!r}")
        for dep, spec in ws.get("workspace", {}).get("dependencies", {}).items():
            if isinstance(spec, dict) and "path" in spec and spec.get("version") != ver:
                errors.append(f"rs/Cargo.toml: workspace.dependencies.{dep} {spec.get('version')!r} != VERSION {ver!r}")

py_cargo = Path("rs/crates/nitro-xml-py/Cargo.toml")
if py_cargo.is_file():
    py_cargo_text = py_cargo.read_text()
    py_pkg_ver = tomllib.loads(py_cargo_text).get("package", {}).get("version")
    if isinstance(py_pkg_ver, str):
        if sync:
            if py_pkg_ver != ver:
                py_cargo_text2, n = re.subn(
                    r'(?m)^version = "[^"]+"',
                    f'version = "{ver}"',
                    py_cargo_text,
                    count=1,
                )
                if n != 1:
                    raise SystemExit("release_publish: could not patch rs/crates/nitro-xml-py/Cargo.toml version")
                py_cargo.write_text(py_cargo_text2)
        elif py_pkg_ver != ver:
            errors.append(f"{py_cargo}: version {py_pkg_ver!r} != VERSION {ver!r}")

for py in sorted(Path(".").glob("**/pyproject.toml")):
    if "nitro-xml-py" in str(py) or py.parent.name in ("python", "nitro-xml-py"):
        t = py.read_text()
        if sync:
            t2, n = re.subn(r'(?m)^version = "[^"]+"', f'version = "{ver}"', t, count=1)
            if n and t2 != t:
                py.write_text(t2)
        else:
            py_ver = tomllib.loads(t).get("project", {}).get("version")
            if py_ver != ver:
                errors.append(f"{py}: project.version {py_ver!r} != VERSION {ver!r}")

if not skip_changelog:
    cl = Path("CHANGELOG.md")
    if not cl.is_file():
        errors.append("CHANGELOG.md missing")
    else:
        pattern = re.compile(rf"^##\s+{re.escape(ver)}\b", re.M)
        if not pattern.search(cl.read_text()):
            errors.append(f"CHANGELOG.md has no '## {ver}' section")

if errors:
    msg = "release_publish: version/changelog drift detected (align manifests or pass SYNC_VERSIONS=1):\n  - " + "\n  - ".join(errors)
    raise SystemExit(msg)

action = "synced manifests to" if sync else "verified manifests match"
print(f"release_publish: {action} {ver}")
PY
}

check_or_sync_versions

# Fail fast on missing credentials before any registry publish. Dry-runs skip this
# (they never upload). A missing crates token must not leave npm already published.
if [[ "$DRY_RUN" != "1" ]]; then
  missing=()
  if [[ "${SKIP_NPM:-0}" != "1" && -z "${NODE_AUTH_TOKEN:-}" ]]; then
    missing+=("NODE_AUTH_TOKEN (npm; repo secret NPM_TOKEN)")
  fi
  if [[ "${SKIP_CRATES:-0}" != "1" && -z "${CARGO_REGISTRY_TOKEN:-}" ]]; then
    missing+=("CARGO_REGISTRY_TOKEN (crates.io)")
  fi
  if [[ "${SKIP_PYPI:-0}" != "1" && -z "${MATURIN_PYPI_TOKEN:-}" && -z "${ACTIONS_ID_TOKEN_REQUEST_URL:-}" ]]; then
    missing+=("MATURIN_PYPI_TOKEN or GitHub OIDC (ACTIONS_ID_TOKEN_REQUEST_URL) for PyPI")
  fi
  if ((${#missing[@]} > 0)); then
    echo "release_publish: missing credentials for a real publish (set SKIP_* to omit a registry):" >&2
    for item in "${missing[@]}"; do
      echo "  - $item" >&2
    done
    exit 1
  fi
  echo "release_publish: credentials present for enabled registries"
fi

if [[ "$PACK_ASSETS" == "1" ]]; then
  mkdir -p "$RELEASE_OUT_DIR"
fi

# --- npm ---
if [[ "${SKIP_NPM:-0}" != "1" ]]; then
  echo "release_publish: npm"
  if [[ ! -f packages/nitro-xml/pkg/nitro_xml_wasm_bg.wasm ]]; then
    bash scripts/build-wasm.sh
  fi
  cp -f LICENSE LICENSE-THIRD-PARTY NOTICE packages/nitro-xml/
  (
    cd packages/nitro-xml
    if [[ "$DRY_RUN" == "1" ]]; then
      npm pack --dry-run
    else
      npm publish --access public --provenance
    fi
    if [[ "$PACK_ASSETS" == "1" ]]; then
      npm pack --pack-destination "$RELEASE_OUT_DIR"
    fi
  )
  # Wrapper packages from scripts/ci/publish_packages.json (those not in the tree yet are skipped here and
  # reported PENDING by npm_pack_check.mjs).
  while IFS=$'\t' read -r dir shipsSource; do
    [[ -f "packages/$dir/package.json" ]] || continue
    (
      cd "packages/$dir"
      npm install --ignore-scripts
      # shipsSource packages (e.g. @nitro-xml/svelte) ship source and have no build script.
      if [[ "$shipsSource" == "true" ]]; then
        echo "release_publish: skipping npm run build for $dir (shipsSource)"
      else
        if ! node -e 'const s = require("./package.json").scripts || {}; process.exit(s.build ? 0 : 1)'; then
          echo "release_publish: packages/$dir has no build script (add one, or mark shipsSource in scripts/ci/publish_packages.json)" >&2
          exit 1
        fi
        npm run build
      fi
      if [[ "$DRY_RUN" == "1" ]]; then
        npm pack --dry-run
      else
        npm publish --access public --provenance
      fi
      if [[ "$PACK_ASSETS" == "1" ]]; then
        npm pack --pack-destination "$RELEASE_OUT_DIR"
      fi
    )
  done < <(node -e '
    const m = JSON.parse(require("fs").readFileSync("scripts/ci/publish_packages.json", "utf8"));
    for (const e of m.npm) {
      if (e.kind === "core") continue;
      process.stdout.write(e.dir + "\t" + (e.shipsSource === true ? "true" : "false") + "\n");
    }
  ')
  if [[ -f scripts/ci/npm_pack_check.mjs ]]; then
    if [[ "$PACK_ASSETS" == "1" ]]; then
      node scripts/ci/npm_pack_check.mjs "${RELEASE_OUT_DIR}/pack-check"
    else
      pack_tmp="$(mktemp -d)"
      node scripts/ci/npm_pack_check.mjs "$pack_tmp"
      rm -rf "$pack_tmp"
    fi
  fi
fi

# --- crates.io ---
if [[ "${SKIP_CRATES:-0}" != "1" ]]; then
  echo "release_publish: crates"
  if [[ -x scripts/ci/crates_package_dry_run.sh || -f scripts/ci/crates_package_dry_run.sh ]]; then
    if [[ "$DRY_RUN" == "1" ]]; then
      bash scripts/ci/crates_package_dry_run.sh
    else
      cd rs
      for crate in nitro-xml-opc nitro-xml-render nitro-xml-xlsx nitro-xml-docx nitro-xml-pptx nitro-xml nitro-xml-wasm; do
        cargo publish -p "$crate" --token "${CARGO_REGISTRY_TOKEN:?Set CARGO_REGISTRY_TOKEN or SKIP_CRATES=1}"
      done
      cd "$ROOT"
    fi
  else
    echo "release_publish: WARN — crates_package_dry_run.sh missing (merge crates.io packaging PR first)" >&2
    if [[ "$DRY_RUN" != "1" ]]; then
      exit 1
    fi
  fi
fi

# --- PyPI ---
if [[ "${SKIP_PYPI:-0}" != "1" ]]; then
  echo "release_publish: pypi"
  if [[ -x scripts/ci/pypi_build_dry_run.sh ]]; then
    bash scripts/ci/pypi_build_dry_run.sh
    if [[ "$DRY_RUN" != "1" ]]; then
      mkdir -p "$RELEASE_OUT_DIR"
      (
        cd "$ROOT/python"
        # shellcheck source=/dev/null
        source .venv/bin/activate
        maturin build --release --out "$RELEASE_OUT_DIR"
        if [[ -z "${MATURIN_PYPI_TOKEN:-}" && -z "${ACTIONS_ID_TOKEN_REQUEST_URL:-}" ]]; then
          echo "release_publish: PyPI publish requires MATURIN_PYPI_TOKEN or GitHub OIDC (or set SKIP_PYPI=1)" >&2
          exit 1
        fi
        maturin upload --non-interactive "$RELEASE_OUT_DIR"/nitro_xml-"${VERSION}"-*.whl
      )
    elif [[ "$PACK_ASSETS" == "1" ]]; then
      (
        cd "$ROOT/python"
        # shellcheck source=/dev/null
        source .venv/bin/activate
        maturin build --release --out "$RELEASE_OUT_DIR"
      )
    fi
  else
    echo "release_publish: WARN — scripts/ci/pypi_build_dry_run.sh missing (land PyPI PR first)" >&2
    if [[ "$DRY_RUN" != "1" ]]; then
      exit 1
    fi
  fi
fi

# --- Release asset checksums & optional GitHub Release upload ---
if [[ "$PACK_ASSETS" == "1" ]]; then
  shopt -s nullglob
  assets=("$RELEASE_OUT_DIR"/*.tgz "$RELEASE_OUT_DIR"/*.whl)
  shopt -u nullglob
  if (( ${#assets[@]} > 0 )); then
    (
      cd "$RELEASE_OUT_DIR"
      : > SHA256SUMS.txt
      shopt -s nullglob
      for f in *.tgz *.whl; do
        sha256sum "$f" >> SHA256SUMS.txt
      done
      shopt -u nullglob
    )
    echo "release_publish: staged ${#assets[@]} release asset(s) in ${RELEASE_OUT_DIR}"
    if [[ "$UPLOAD_GITHUB_ASSETS" == "1" ]]; then
      if gh release view "v${VERSION}" >/dev/null 2>&1; then
        gh release upload "v${VERSION}" "${assets[@]}" "$RELEASE_OUT_DIR/SHA256SUMS.txt" --clobber
      else
        gh release create "v${VERSION}" "${assets[@]}" "$RELEASE_OUT_DIR/SHA256SUMS.txt" --title "v${VERSION}" --notes "Release v${VERSION}"
      fi
    else
      echo "release_publish: to attach assets to GitHub Release v${VERSION}, run:"
      echo "  gh release upload \"v${VERSION}\" ${assets[*]} \"${RELEASE_OUT_DIR}/SHA256SUMS.txt\" --clobber"
    fi
  fi
fi

echo "release_publish: done (dry_run=${DRY_RUN})"
