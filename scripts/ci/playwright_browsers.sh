# SPDX-License-Identifier: MIT
# Shared Playwright browser install for CI gate scripts (#708).
#
# Source this file, then call:
#   install_playwright_browsers <dir> <browser...>
#
# It installs the named browsers (system deps first, plain install as
# fallback) and then probes each one with a headless launch. Either step
# failing aborts the calling script under `set -e` with a message that
# names the browser install — a broken install must never surface later
# as a misleading harness failure (the parity job failed three main runs
# that way: the install's silent `||` fallback swallowed the failure
# and the harness reported it as a fidelity regression at docx-pagecount).
#
# Pinning: `playwright install` downloads the browser build for the
# installed playwright package version, which is locked in
# parity/visual/bun.lock (playwright 1.64.0), so the browser binary is
# already pinned — no separate pin mechanism is needed.
install_playwright_browsers() {
  local dir="$1"; shift
  local browsers=("$@")
  if [ "${#browsers[@]}" -eq 0 ]; then
    echo "install_playwright_browsers: no browsers given" >&2
    return 1
  fi
  echo "playwright: installing browsers: ${browsers[*]}"
  if ( cd "$dir" && bunx playwright install --with-deps "${browsers[@]}" ); then
    :
  elif ( cd "$dir" && bunx playwright install "${browsers[@]}" ); then
    echo "playwright: install without system deps succeeded" >&2
  else
    echo "playwright: ERROR: browser install FAILED for: ${browsers[*]}" >&2
    echo "playwright: the CI job cannot run its browser-gated stages; fix the install (network, runner image, or Playwright version) and re-run — see #708" >&2
    return 1
  fi
  echo "playwright: probing headless launch: ${browsers[*]}"
  if ( cd "$dir" && bun probe-browsers.mjs "${browsers[@]}" ); then
    echo "playwright: browser launch probe ok: ${browsers[*]}"
  else
    echo "playwright: ERROR: browser launch probe FAILED for: ${browsers[*]}" >&2
    echo "playwright: the browser package installed but the binary will not start; fix the install and re-run — see #708" >&2
    return 1
  fi
}
