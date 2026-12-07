#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""
E2E: dark-theme audit (#768). Every chrome element's computed colours must derive from `--nx-*`.

Method: load each full demo with ?theme=dark, walk every shadow root and record each element's
computed colour / background / border colours. Then overwrite every inline `--nx-*` colour token
with a sentinel and record again. A visible chrome element whose colour is unchanged and not
transparent is hard-coded (not derived from a token) and fails. Painted document content is the
only allow-list (canvas, slide thumbnails `.th`, `.dve-print-pages`).

Usage: python scripts/e2e/host-api/theme_audit.py [port]
Exit 0 = pass, 1 = fail.
"""
import sys, os, threading, time, http.server

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 4561
SITE = os.path.join(os.path.dirname(__file__), "..", "..", "..", "_site")


class _Handler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **kw):
        super().__init__(*a, directory=SITE, **kw)

    def log_message(self, *_):
        pass


httpd = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), _Handler)
threading.Thread(target=httpd.serve_forever, daemon=True).start()
time.sleep(0.3)

from playwright.sync_api import sync_playwright

CHROME = os.environ.get("HOST_API_CHROME")
COLOUR_TOKENS = ["ink", "ink-muted", "bg", "bg-subtle", "border", "accent", "accent-contrast", "sel",
                 "titlebar", "titlebar-ink", "canvas", "ok", "warn", "danger", "caret"]
SENTINELS = ["#ff0001", "#00ff02", "#0003ff", "#ff04ff", "#05ffff", "#ffff06", "#07a000", "#0800a0",
             "#a009a0", "#0a0aa1", "#b0b0b2", "#c0c0c3", "#d0d0d4", "#e0e0e5", "#f0f0f6"]

# v2 tokens (docs/theme.md "Design tokens v2"): each must resolve to a non-empty value on the frame root in every preset.
V2_TOKENS = ["sp-1", "sp-8", "radius-sm", "radius-lg", "radius-full", "text-xl", "surface-1", "surface-2", "surface-3",
             "ink-disabled", "border-strong", "hover", "pressed", "checked", "accent-hover", "accent-pressed", "focus",
             "focus-inner", "elev-1", "elev-2", "elev-3", "elev-4", "scrim", "dur-1", "dur-2", "dur-3", "dur-4",
             "ease", "ease-out", "ease-in"]

RESOLVE = """
(tokens) => {
  const ox = document.querySelector('.ox');
  const cs = getComputedStyle(ox);
  return tokens.filter((t) => !cs.getPropertyValue('--nx-' + t).trim());
}
"""

SNAPSHOT = """
() => {
  const ALLOW = 'canvas,.dom,.dom *,.th,.th *,.dve-print-pages,.dve-print-pages *,svg *';
  // Spreadsheet sheet paper, gridlines, cells and cell text are document content (own colours).
  const DOC = '.xg-root,.xg-gl,.xg-c,.xg-c *,.xg-t,.xg-tx,.xg-b,.xg-diag,.xg-spark,.xg-db,.xg-ic,.xg-cm,.xg-er,.xg-drawings,.xg-drawings *';
  // closest() that also climbs out of shadow roots (slide thumbnails are shadow hosts).
  const allowed = (e) => { for (let n = e; n; n = n.getRootNode().host) if (n.closest(ALLOW)) return true; return false; };
  const out = {};
  const walk = (root, path) => {
    let i = 0;
    for (const e of root.querySelectorAll('*')) {
      const id = path + '/' + e.tagName.toLowerCase() + '#' + (i++);
      if (e.shadowRoot) walk(e.shadowRoot, id);
      if (allowed(e) || e.matches(DOC) || !e.getClientRects().length) continue;
      const cs = getComputedStyle(e);
      if (cs.visibility === 'hidden') continue; // offscreen render hosts are not user-visible chrome
      const rec = { c: cs.color, b: cs.backgroundColor, d: e.className && e.className.baseVal === undefined ? e.className : e.tagName };
      for (const s of ['top', 'right', 'bottom', 'left'])
        if (parseFloat(cs['border-' + s + '-width']) > 0 && cs['border-' + s + '-style'] !== 'none') rec['r' + s] = cs['border-' + s + '-color'];
      const text = [...e.childNodes].some(n => n.nodeType === 3 && n.textContent.trim());
      rec.text = text;
      out[id] = rec;
    }
  };
  const app = document.getElementById('app');
  if (app) walk(app, '#app');
  for (const h of document.querySelectorAll('*')) if (h.shadowRoot && h.tagName.startsWith('NITRO-')) walk(h.shadowRoot, h.tagName);
  return out;
}
"""

SWAP = """
(args) => {
  const [tokens, sentinels] = args;
  const all = [];
  const collect = (root) => { for (const e of root.querySelectorAll('*')) { all.push(e); if (e.shadowRoot) collect(e.shadowRoot); } };
  collect(document); all.push(document.documentElement);
  let n = 0;
  for (const e of all) {
    if (!e.style) continue;
    tokens.forEach((t, i) => { if (e.style.getPropertyValue('--nx-' + t)) { e.style.setProperty('--nx-' + t, sentinels[i]); n++; } });
  }
  return n;
}
"""

failures = []


def fail(m):
    failures.append(m)
    print("  FAIL:", m, flush=True)


def ok(m):
    print("  PASS:", m, flush=True)


def transparent(c):
    return c in ("rgba(0, 0, 0, 0)", "transparent")


with sync_playwright() as p:
    for name in ("docx", "xlsx", "pptx"):
        print(f"\n=== {name} (dark) ===", flush=True)
        b = p.chromium.launch(**({"executable_path": CHROME} if CHROME else {}), args=["--no-sandbox"])
        pg = b.new_context(viewport={"width": 1440, "height": 900}).new_page()
        pg.goto(f"http://127.0.0.1:{PORT}/demo/{name}-full.html?theme=dark")
        pg.wait_for_selector("#app [role=tab]", timeout=30000)
        pg.wait_for_timeout(4000)
        missing = pg.evaluate(RESOLVE, V2_TOKENS)
        if missing:
            fail(f"{name}: v2 tokens unresolved in dark: {missing}")
        else:
            ok(f"{name}: {len(V2_TOKENS)} v2 tokens resolve in dark")
        before = pg.evaluate(SNAPSHOT)
        swapped = pg.evaluate(SWAP, [COLOUR_TOKENS, SENTINELS])
        if swapped == 0:
            fail(f"{name}: no inline --nx-* tokens found; dark theme was not applied")
        pg.wait_for_timeout(300)
        after = pg.evaluate(SNAPSHOT)
        if len(before) < 50:
            fail(f"{name}: only {len(before)} chrome elements found; audit walked nothing")
        bad = []
        for k, a in before.items():
            z = after.get(k)
            if z is None:
                continue
            checks = [("background", "b")] + [("border-" + s, "r" + s) for s in ("top", "right", "bottom", "left")]
            if a["text"]:
                checks.append(("color", "c"))
            for label, f in checks:
                if f in a and not transparent(a[f]) and a[f] == z.get(f):
                    bad.append(f"{k} .{a['d']} {label}={a[f]}")
        if bad:
            seen = set()
            for line in bad:
                key = line.split(" ", 1)[1]  # one report per class + property, not per element
                if key not in seen:
                    seen.add(key)
                    fail(f"{name}: not token-derived: {line}")
        else:
            ok(f"{name}: {len(before)} chrome elements, every colour follows --nx-* tokens")
        b.close()

# The other presets: the same tokens must resolve (xlsx only; the preset table is shared by the three apps).
with sync_playwright() as p:
    for preset in ("office", "quiet"):
        b = p.chromium.launch(**({"executable_path": CHROME} if CHROME else {}), args=["--no-sandbox"])
        pg = b.new_context(viewport={"width": 1440, "height": 900}).new_page()
        pg.goto(f"http://127.0.0.1:{PORT}/demo/xlsx-full.html?theme={preset}")
        pg.wait_for_selector(".ox [role=tab]", timeout=30000)
        missing = pg.evaluate(RESOLVE, V2_TOKENS)
        if missing:
            fail(f"xlsx: v2 tokens unresolved in {preset}: {missing}")
        else:
            ok(f"xlsx: {len(V2_TOKENS)} v2 tokens resolve in {preset}")
        b.close()

httpd.shutdown()
sys.exit(1 if failures else 0)
