<!-- SPDX-License-Identifier: MIT -->
# Releasing Nitro XML (npm · crates.io · PyPI · GitHub Releases)

Single version source: repo-root [`VERSION`](../VERSION). Git tags must be
`v$(cat VERSION)` (for example `v0.4.0`), every package manifest must match
`VERSION`, and [`CHANGELOG.md`](../CHANGELOG.md) must have a `## <VERSION>`
section before tagging or releasing.

## Current status

- **Latest published (npm):** `0.2.0` (`nitro-xml@0.2.0`, `@nitro-xml/react@0.2.0`,
  tagged at `ee9789c`, documented in `CHANGELOG.md` under `## 0.2.0 — 2026-11-20`).
- **Tagged, never published:** `v0.3.0` (Dec 3, dry-run only; the real attempt failed with npm
  `EOTP`). It has no GitHub Release and no package on any registry.
- **Next release line:** `0.4.0` (`VERSION` = `0.4.0`, `CHANGELOG.md` under `## 0.4.0`). It is the
  first release carrying the 0.3.0 changes plus everything merged since.
- **Why `v0.2.0` workflow run `45022603413` failed and had 0 GitHub assets:**
  1. Commit `ee9789c` bumped `packages/*/package.json` to `0.2.0` but left
     `VERSION` at `0.1.0`, so `scripts/ci/release_publish.sh` exited with
     `release_publish: tag v0.2.0 != v0.1.0 (VERSION file)`.
  2. `.github/workflows/release.yml` sets `permissions: contents: read` and only
     invokes `scripts/ci/release_publish.sh`, so CI could not upload `.tgz` /
     `.whl` assets to the GitHub Release; `v0.1.0` and `v0.2.0` went live via
     manual `npm publish` instead.
  3. `scripts/ci/release_publish.sh` now fails fast on tag, manifest, or
     `CHANGELOG.md` drift before building, and `scripts/ci/ship_check.sh` runs
     `test_release_publish.sh` and `test_crates_package_dry_run.sh` on every PR.

## Dry-run (default)

```bash
DRY_RUN=1 bash scripts/ci/release_publish.sh
```

To also pack local `.tgz` / `.whl` assets and `SHA256SUMS.txt` into
`out/release/` without uploading anything:

```bash
DRY_RUN=1 PACK_ASSETS=1 bash scripts/ci/release_publish.sh
```

Or push a `v*` tag / run the **release** workflow with dry-run enabled. No
packages are uploaded while `DRY_RUN=1`.

## Release procedure (with GitHub Release assets)

### Before tagging `v<VERSION>`
1. Ensure [`VERSION`](../VERSION), `packages/*/package.json`, `rs/Cargo.toml`,
   `rs/crates/nitro-xml-py/Cargo.toml`, `python/pyproject.toml`, and
   `CHANGELOG.md` (`## <VERSION>`) are aligned (or run
   `SYNC_VERSIONS=1 SKIP_NPM=1 SKIP_CRATES=1 SKIP_PYPI=1 bash scripts/ci/release_publish.sh`
   and commit the result).
2. Verify release checks pass locally:
   ```bash
   bash scripts/ci/test_release_publish.sh
   bash scripts/ci/test_check_publish_names.sh
   NITRO_CRATES_PACKAGE_SKIP_DRY_RUN=1 bash scripts/ci/test_crates_package_dry_run.sh
   ```
3. Push tag `v$(cat VERSION)` after Head of Product sign-off.

### Documented release path (npm + GitHub Release assets)
Because `.github/workflows/release.yml` has `permissions: contents: read`, run
from a clean checkout of the signed-off tag `v$(cat VERSION)` with npm and `gh`
authentication (skipping registries that are not configured yet):

```bash
DRY_RUN=0 PACK_ASSETS=1 UPLOAD_GITHUB_ASSETS=1 SKIP_CRATES=1 SKIP_PYPI=1 \
  bash scripts/ci/release_publish.sh
```

This publishes the npm packages with `--provenance`, writes `.tgz` tarballs and
`SHA256SUMS.txt` to `out/release/`, and attaches them to GitHub Release
`v$(cat VERSION)` via `gh release upload --clobber` (or `gh release create`).
If running `release.yml` in GitHub Actions with `RELEASE_DRY_RUN=false`,
Jared can enable automatic asset attachment in `.github/workflows/release.yml`
by setting `contents: write` under `permissions:` and passing
`UPLOAD_GITHUB_ASSETS: 1` + `GH_TOKEN: ${{ github.token }}` to
`scripts/ci/release_publish.sh`.

## One-time setup (Jared)

See also [PUBLISHING_NAMES.md](PUBLISHING_NAMES.md) for name registration.

### npm
1. Create user + org/scope **`nitro-xml`**.
2. Create granular access token (automation) with publish on `nitro-xml` and
   `@nitro-xml/*`.
3. Repo secret **`NPM_TOKEN`** (used as `NODE_AUTH_TOKEN`).
4. Provenance: workflow already has `id-token: write` and `npm publish --provenance`.

### crates.io
1. Log in with GitHub at https://crates.io/
2. Create API token → repo secret **`CARGO_REGISTRY_TOKEN`**.
3. First publish order: `nitro-xml-opc` → `nitro-xml-render` → format crates →
   `nitro-xml` → `nitro-xml-wasm` (see `scripts/ci/crates_package_dry_run.sh`).

### PyPI (trusted publishing / OIDC)
1. Create account at https://pypi.org/
2. Project **`nitro-xml`**: Publishing → Trusted publishers → add GitHub
   - Owner: `jgridifier`
   - Repository: `nitro-xml`
   - Workflow: `release.yml`
   - Environment: `release`
3. No long-lived PyPI password required when OIDC is configured.
4. Create GitHub Environment **`release`** (optional reviewers).

### Flip dry-run off
Repository variable **`RELEASE_DRY_RUN=false`** (Actions → Variables), or
`workflow_dispatch` with dry-run unchecked. Keep `true` until the first
intentional publish.

## Do not
- Commit tokens
- Raise loader / perf budgets in a release PR
- Edit branch protection from agents
