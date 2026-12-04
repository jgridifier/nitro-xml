# Sourced near the top of heavy scripts/ci/*.sh. On a pull_request whose diff
# against the base touches ONLY top-level prose docs (README, PROVENANCE,
# CONTRIBUTING, AGENTS, CLAUDE, NOTICE, LICENSE*) or docs/**/*.md, the job
# exits 0 immediately, so the check still reports green without a build.
# Conservative: any other path, any failure to determine the diff, or any
# non-PR event runs the full job. Never used by licenses/ship-check.
if [ "${GITHUB_EVENT_NAME:-}" = "pull_request" ] && [ -n "${GITHUB_EVENT_PATH:-}" ]; then
  _d="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
  _base="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["pull_request"]["base"]["sha"])' "$GITHUB_EVENT_PATH" 2>/dev/null || true)"
  if [ -n "$_base" ] && git -C "$_d" fetch -q --depth=1 origin "$_base" 2>/dev/null; then
    _files="$(git -C "$_d" diff --name-only "$_base" HEAD 2>/dev/null || true)"
    if [ -n "$_files" ] && ! printf '%s\n' "$_files" | grep -qvE '^(README|PROVENANCE|CONTRIBUTING|AGENTS|CLAUDE)\.md$|^(NOTICE|LICENSE[^/]*)$|^docs/.*\.md$'; then
      echo "skip-if-docs-only: PR touches only prose docs; skipping this job."
      exit 0
    fi
  fi
  unset _d _base _files
fi
