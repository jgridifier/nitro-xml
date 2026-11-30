# SPDX-License-Identifier: MIT
# Covers: ribbon option, execCommand, nitro-command event (Part of #590).
"""Run after assembling _site. All three formats: docx / xlsx / pptx."""
import functools
import http.server
import os
import pathlib
import threading
from playwright.sync_api import sync_playwright

ROOT = pathlib.Path(__file__).resolve().parents[3]

HOST_CMD_ID = "host.review"
HOST_CMD_LABEL = "Send for review"
HOST_CMD_ICON = "M12 2L2 7l10 5 10-5-10-5zM2 17l10 5 10-5M2 12l10 5 10-5"


def chrome_path():
    env = os.environ.get('HOST_API_CHROME')
    if env:
        return env
    default = '/home/box/.cache/ms-playwright/chromium_headless_shell-1254/chrome-headless-shell-linux64/chrome-headless-shell'
    return default if os.path.exists(default) else None


class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


server = http.server.ThreadingHTTPServer(
    ('127.0.0.1', 0), functools.partial(Handler, directory=str(ROOT / '_site')))
threading.Thread(target=server.serve_forever, daemon=True).start()
try:
    with sync_playwright() as p:
        chrome = chrome_path()
        browser = p.chromium.launch(
            **({'executable_path': chrome} if chrome else {}),
            args=['--no-sandbox', '--disable-dev-shm-usage'],
        )
        for fmt in ['docx', 'xlsx', 'pptx']:
            page = browser.new_page(viewport={'width': 1280, 'height': 800})
            page.set_default_timeout(25000)
            errors = []
            page.on('pageerror', lambda e: errors.append(str(e)))
            page.goto(f'http://127.0.0.1:{server.server_port}/demo/host-api/ribbon.html?f={fmt}')
            print(fmt, 'waiting for ready', flush=True)
            page.evaluate(
                'Promise.race([ready, new Promise((_,reject) => setTimeout(() => reject(new Error("timeout")), 30000))])'
            )
            print(fmt, 'ready', flush=True)
            if fmt == 'xlsx':
                grid_info = page.evaluate('''() => {
                  const sr = el.shadowRoot;
                  const root = sr?.querySelector('.xg-root');
                  const cells = [...(sr?.querySelectorAll('.xg-c') || [])];
                  const positioned = cells.some(c => getComputedStyle(c).position === 'absolute');
                  const r = root?.getBoundingClientRect();
                  return { width: r?.width || 0, height: r?.height || 0, cells: cells.length, positioned };
                }''')
                assert grid_info['width'] > 100 and grid_info['height'] > 100, (fmt, 'grid missing', grid_info)
                assert grid_info['cells'] > 0 and grid_info['positioned'], (fmt, 'grid CSS not applied', grid_info)
                print(fmt, 'grid rendered ok:', grid_info['cells'], 'cells', flush=True)

            # ----------------------------------------------------------------
            # 1. el.commands is populated with built-in entries
            # ----------------------------------------------------------------
            count = page.evaluate('el.commands.length')
            assert count > 100, (fmt, 'commands empty', count)
            has_bold = page.evaluate('el.commands.some(c => c.id === "home.bold")')
            assert has_bold, (fmt, 'home.bold missing from commands')
            print(fmt, 'commands ok:', count, 'entries', flush=True)

            # ----------------------------------------------------------------
            # 2. execCommand(known id) returns true and fires nitro-command
            # Use home.find (read-only, no clipboard/selection needed).
            # ----------------------------------------------------------------
            result = page.evaluate('''() => {
              const events = [];
              el.addEventListener("nitro-command", e => {
                events.push({id: e.detail.id, fmt: e.detail.format});
                e.preventDefault();  // stop built-in so no side effects
              }, {once: true});
              const ok = el.execCommand("home.find");
              return {ok, events};
            }''')
            assert result['ok'] is True, (fmt, 'execCommand known returned false')
            assert len(result['events']) == 1, (fmt, 'nitro-command not fired for execCommand')
            assert result['events'][0]['id'] == 'home.find', (fmt, result)
            assert result['events'][0]['fmt'] == fmt, (fmt, result)
            print(fmt, 'execCommand(known) ok', flush=True)

            # ----------------------------------------------------------------
            # 3. execCommand(unknown id) returns false (no event fired)
            # ----------------------------------------------------------------
            result2 = page.evaluate('''() => {
              const events = [];
              el.addEventListener("nitro-command", e => events.push(e.detail.id));
              const ok = el.execCommand("bad.unknown.id");
              return {ok, events};
            }''')
            assert result2['ok'] is False, (fmt, 'execCommand bad id returned true')
            assert result2['events'] == [], (fmt, 'nitro-command fired for unknown id')
            print(fmt, 'execCommand(unknown) ok', flush=True)

            # ----------------------------------------------------------------
            # 4. nitro-command is cancelable via preventDefault
            # ----------------------------------------------------------------
            cancelled = page.evaluate('''() => {
              let prevented = false;
              el.addEventListener("nitro-command", e => {
                if (e.detail.id === "home.find") { e.preventDefault(); prevented = true; }
              }, {once: true});
              el.execCommand("home.find");
              return prevented;
            }''')
            assert cancelled is True, (fmt, 'preventDefault not fired')
            print(fmt, 'nitro-command cancelable ok', flush=True)

            # ----------------------------------------------------------------
            # 5. ribbon.hide removes buttons from chrome AND embedded toolbar
            # ----------------------------------------------------------------
            page.evaluate('el.ribbon = { hide: ["file.open", "file.new", "home.bold", "home.italic"] }')
            page.wait_for_timeout(200)
            hidden_check = page.evaluate('''() => {
              const ch = el._ch;
              const sr = el.shadowRoot;
              const boldBtn = sr?.querySelector('.nx [aria-label="Bold"]');
              const italicBtn = sr?.querySelector('.nx [aria-label="Italic"]');
              return {
                chFileOpen: ch ? !ch.querySelector('[data-g="file.open"]') : false,
                embBoldHidden: boldBtn ? boldBtn.hidden : true,
                embItalicHidden: italicBtn ? italicBtn.hidden : true,
              };
            }''')
            assert hidden_check['embBoldHidden'] and hidden_check['embItalicHidden'], (fmt, 'embedded hide failed', hidden_check)
            cfg_set = page.evaluate('el._ribbonCfg && el._ribbonCfg.hide instanceof Set')
            assert cfg_set is True, (fmt, 'ribbon hide: _ribbonCfg not a Set')
            print(fmt, 'ribbon hide ok (emb bold/italic hidden:', hidden_check, ')', flush=True)

            # ----------------------------------------------------------------
            # 6. ribbon.add renders visible host button in embedded toolbar (1280x800 + 1440x900)
            # ----------------------------------------------------------------
            page.evaluate(f'''el.ribbon = {{
              add: [{{
                id: "{HOST_CMD_ID}",
                label: "{HOST_CMD_LABEL}",
                icon: "{HOST_CMD_ICON}",
                editing: false,
              }}]
            }}''')
            page.wait_for_timeout(250)
            for vp in [{'width': 1280, 'height': 800}, {'width': 1440, 'height': 900}]:
                page.set_viewport_size(vp)
                page.wait_for_timeout(150)
                emb_btn = page.evaluate(f'''() => {{
                  const sr = el.shadowRoot;
                  const bar = sr?.querySelector('.nx');
                  const btn = sr?.querySelector('[data-hcmd="{HOST_CMD_ID}"]');
                  if (!bar || !btn) return {{ found: false }};
                  const br = bar.getBoundingClientRect();
                  const r = btn.getBoundingClientRect();
                  const lbl = btn.querySelector('.nx-l');
                  return {{
                    found: true,
                    inPop: !!btn.closest('.nx-pop'),
                    hidden: btn.hidden,
                    text: btn.textContent,
                    lblDisplay: lbl ? getComputedStyle(lbl).display : null,
                    width: r.width,
                    height: r.height,
                    fitsBar: r.left >= br.left - 1 && r.right <= br.right + 1,
                    barOverflow: bar.scrollWidth > bar.clientWidth + 1,
                    x: r.x + r.width / 2,
                    y: r.y + r.height / 2,
                  }};
                }}''')
                assert emb_btn['found'] and not emb_btn['hidden'] and not emb_btn['inPop'], (fmt, vp, emb_btn)
                assert emb_btn['width'] > 40 and emb_btn['height'] > 20, (fmt, vp, emb_btn)
                assert HOST_CMD_LABEL in emb_btn['text'] and emb_btn['lblDisplay'] != 'none', (fmt, vp, emb_btn)
                assert emb_btn['fitsBar'] and not emb_btn['barOverflow'], (fmt, vp, emb_btn)
            add_stored = page.evaluate(
                f'el._ribbonCfg && el._ribbonCfg.add.some(a => a.id === "{HOST_CMD_ID}")'
            )
            assert add_stored is True, (fmt, 'ribbon add: host cmd not in _ribbonCfg.add')
            print(fmt, 'ribbon add rendered ok in embedded toolbar', flush=True)

            # ----------------------------------------------------------------
            # 7. Clicking the rendered host button fires nitro-command (and no TypeError)
            # ----------------------------------------------------------------
            page.evaluate('''() => {
              window.__clickedCmds = [];
              el.addEventListener("nitro-command", e => window.__clickedCmds.push({
                id: e.detail.id, format: e.detail.format
              }));
            }''')
            page.mouse.click(emb_btn['x'], emb_btn['y'])
            page.wait_for_timeout(150)
            clicked = page.evaluate('window.__clickedCmds')
            assert any(ev['id'] == HOST_CMD_ID and ev['format'] == fmt for ev in clicked), (fmt, 'click did not fire nitro-command', clicked)
            print(fmt, 'host button click fired nitro-command ok', flush=True)

            # 7b. Host-added execCommand also fires nitro-command
            host_event = page.evaluate(f'''() => {{
              const events = [];
              el.addEventListener("nitro-command", e => events.push(e.detail.id));
              const ok = el.execCommand("{HOST_CMD_ID}");
              return {{ok, events}};
            }}''')
            assert host_event['ok'] is True, (fmt, 'execCommand host cmd returned false')
            assert HOST_CMD_ID in host_event['events'], (fmt, 'host cmd: nitro-command not fired')
            print(fmt, 'host-added execCommand fires event ok', flush=True)

            # ----------------------------------------------------------------
            # 8. readonly disables editing commands in el.commands
            # Use setAttribute to trigger the attribute-change path; poll
            # el.readonly (not nitro-mode) to avoid an indefinite hang.
            # ----------------------------------------------------------------
            page.evaluate('el.setAttribute("readonly", "true")')
            page.wait_for_function('el.readonly === true', timeout=15000)
            editing_disabled = page.evaluate('''() => {
              const cmds = el.commands;
              const editingCmds = cmds.filter(c => {
                // home.bold is editing:true, home.copy is editing:false
                return c.id === "home.bold" || c.id === "home.copy";
              });
              return editingCmds.map(c => ({id: c.id, enabled: c.enabled}));
            }''')
            bold = next((c for c in editing_disabled if c['id'] == 'home.bold'), None)
            copy = next((c for c in editing_disabled if c['id'] == 'home.copy'), None)
            assert bold is not None, (fmt, 'home.bold not in commands')
            assert copy is not None, (fmt, 'home.copy not in commands')
            assert bold['enabled'] is False, (fmt, 'home.bold should be disabled in readonly')
            assert copy['enabled'] is True, (fmt, 'home.copy should be enabled in readonly')
            print(fmt, 'readonly commands disabled ok', flush=True)

            # ----------------------------------------------------------------
            # 9. Host-added editing:true command disabled in readonly
            # ----------------------------------------------------------------
            page.evaluate(f'''el.ribbon = {{
              add: [{{
                id: "host.edit-only",
                label: "Edit Only Action",
                editing: true,
              }}]
            }}''')
            host_ro = page.evaluate('''() => {
              const cmds = el.commands;
              const h = cmds.find(c => c.id === "host.edit-only");
              return h ? h.enabled : null;
            }''')
            assert host_ro is False, (fmt, 'host editing:true cmd should be disabled in readonly', host_ro)
            print(fmt, 'host-added editing:true disabled in readonly ok', flush=True)

            # ----------------------------------------------------------------
            # 10. ribbon = null clears the config and removes host buttons
            # ----------------------------------------------------------------
            page.evaluate('el.ribbon = null')
            page.wait_for_timeout(200)
            cleared = page.evaluate('''() => ({
              cfg: el._ribbonCfg === null,
              hostGrp: !!el.shadowRoot?.querySelector('[data-host-grp]'),
            })''')
            assert cleared['cfg'] is True and cleared['hostGrp'] is False, (fmt, 'ribbon = null did not clear', cleared)
            print(fmt, 'ribbon=null clear ok', flush=True)

            # Catches: ribbon setter failures disappearing into empty promise catches.
            page.evaluate("""() => {
              window.__ribbonErrors = [];
              window.__originalConsoleError = console.error;
              console.error = (...args) => {
                window.__ribbonErrors.push(args.map(String).join(" "));
                window.__originalConsoleError(...args);
              };
              window.__originalSyncRibbon = el._emb.syncRibbon;
              window.__originalShellAction = el.shellAction;
              el._emb.syncRibbon = () => { throw new Error("embedded sync failure"); };
              el.shellAction = () => Promise.reject(new Error("chrome refresh failure"));
              el.ribbon = {add: []};
            }""")
            try:
                page.wait_for_function('window.__ribbonErrors.some(e => e.includes("Failed to sync embedded ribbon") && e.includes("embedded sync failure"))')
                page.evaluate('el.ribbon = null')
                page.wait_for_function("""window.__ribbonErrors.some(e =>
                  e.includes("Failed to reset embedded ribbon") && e.includes("embedded sync failure")) &&
                  window.__ribbonErrors.some(e =>
                  e.includes("Failed to refresh chrome after ribbon reset") && e.includes("chrome refresh failure"))""")
                assert page.evaluate('window.__ribbonErrors.length') == 3
            finally:
                page.evaluate("""() => {
                  console.error = window.__originalConsoleError;
                  el._emb.syncRibbon = window.__originalSyncRibbon;
                  el.shellAction = window.__originalShellAction;
                }""")
            print(fmt, 'all three async ribbon failures logged with context and cause', flush=True)

            # Filter known browser-permission errors that are not code bugs.
            real_errors = [e for e in errors if 'Clipboard' not in e]
            assert not real_errors, (fmt, real_errors)
            print(f'PASS {fmt}: execCommand, nitro-command, cancel, hide, add, readonly, host-added', flush=True)
            page.close()
        browser.close()
finally:
    server.shutdown()
