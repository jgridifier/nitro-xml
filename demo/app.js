// SPDX-License-Identifier: MIT
/** Shared demo host: format + mode, sample load, local file picker, mode toggle. */

const TAG = { xlsx: "nitro-xlsx", docx: "nitro-docx", pptx: "nitro-pptx" };
const DEFINE = {
  xlsx: "defineNitroXlsx",
  docx: "defineNitroDocx",
  pptx: "defineNitroPptx",
};
const SAMPLE = {
  xlsx: "./samples/sample.xlsx",
  docx: "./samples/notes.docx",
  pptx: "./samples/deck.pptx",
};

const LOADER = "./nitro-xml/loader/";

// Editing is on for every format whose editor is wired through the WASM handle.
// `?readonly` opens the viewer without the editor (embedding a read-only view of an agent's changes).
const VIEWER_ONLY = new URLSearchParams(location.search).has("readonly");
const EDITABLE = { xlsx: true, docx: true, pptx: true };
// (the Read-only pill follows EDITABLE; `?readonly` only changes how the element opens)

export async function boot(opts) {
  const format = opts.format;
  let mode = ["embedded", "view"].includes(opts.mode) ? opts.mode : "full";
  const app = document.getElementById("app");
  const [loader, office] = await Promise.all([
    import(LOADER + "index.js"),
    import(LOADER + "lazy/ribbon/index.js"),
  ]);
  // The PowerPoint demo defaults to the Office look; xlsx and docx keep Nitro Quiet. `?theme=office|quiet|dark|auto`
  // switches either (docs/theme.md).
  const asked = new URLSearchParams(location.search).get("theme");
  const theme = ["office", "quiet", "dark", "auto"].includes(asked) ? asked : format === "pptx" ? "office" : "quiet";
  const dark = theme === "dark" || (theme === "auto" && matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
  await loader.initCore({ fontSource: false });
  loader[DEFINE[format]]();

  const tag = TAG[format];
  if (new URLSearchParams(location.search).has("bare")) return bare(tag, mode, format, asked);
  const makeEl = () => {
    const e = document.createElement(tag);
    // `readonly="false"` opens the editor; the bare attribute keeps the viewer read-only.
    // mode="view" is read-only unless the host sets readonly="false" (`?edit` on the view demo).
    const editable = EDITABLE[format] && !VIEWER_ONLY && (mode !== "view" || new URLSearchParams(location.search).has("edit"));
    e.setAttribute("readonly", editable ? "false" : "");
    e.setAttribute("mode", mode);
    // This page is the workbook, so arrows and typing work as soon as it is open. An embedded element never takes focus.
    if (editable && format === "xlsx" && mode === "full") e.setAttribute("autofocus", "");
    // Ctrl+S and the Save button download through the element; name the file after the opened one.
    e._fileName = () => lastName;
    return e;
  };
  /** @type {ArrayBuffer | null} */
  let lastBytes = null;
  let lastName = SAMPLE[format].split("/").pop();
  let ui = null;
  let token = 0;

  function waitFrames(n = 2) {
    return new Promise((resolve) => {
      let left = n;
      const step = () => {
        left -= 1;
        if (left <= 0) resolve();
        else requestAnimationFrame(step);
      };
      requestAnimationFrame(step);
    });
  }

  async function settlePaint(el) {
    // Match visual harness: push Resize then tick so print/slide layout paints.
    const d = el.document;
    if (d) {
      const dpr = window.devicePixelRatio || 1;
      const w = el.clientWidth || 800;
      const h = el.clientHeight || 600;
      d.pushEvent({ kind: 6, time_ms: performance.now(), width: w, height: h, dpr });
    }
    for (let i = 0; i < 24; i++) {
      if (typeof el._tick === "function") el._tick();
      await waitFrames(1);
      const sr = el.shadowRoot;
      if (!sr) continue;
      const msg = sr.querySelector(".msg");
      // The loading skeleton ("Opening…") lives in .msg too; it is not a failure, so keep waiting
      // (a second load started straight after this one, as a test's reload does, shows it again).
      const loading = msg && msg.querySelector('[data-state="loading"], .vw-sk');
      if (msg && !msg.hidden && msg.textContent && !loading) return msg.textContent;
      const painted =
        sr.querySelector(".dve-print-page") ||
        sr.querySelector(".xg-root") ||
        (sr.querySelector(".dom") && sr.querySelector(".dom").childElementCount > 0);
      if (painted && i >= 3) break;
    }
    return "";
  }

  const leave = () => !ui?.dirty || confirm("You have unsaved changes. Discard them?");

  async function openBytes(buf, name) {
    const mine = ++token;
    lastBytes = buf;
    lastName = name || lastName;
    ui.loading(`Opening ${lastName}…`);
    const el = ui.el;
    // Dismiss the veil as soon as the page is visible. ready() used to wait for
    // loadBuffer's UI round trip plus settlePaint, which is after the test (and a
    // user) can already see lines and click.
    const paintSeen = () => {
      const sr = el.shadowRoot;
      return !!(sr && sr.querySelector(".dve-print-line, .xg-c, [aria-roledescription=slide]"));
    };
    let raf = 0;
    const kick = () => {
      if (mine !== token) return;
      if (paintSeen()) {
        ui.ready();
        return;
      }
      raf = requestAnimationFrame(kick);
    };
    raf = requestAnimationFrame(kick);
    try {
      await el.loadBuffer(buf.slice(0), lastName);
      kick();
      const problem = await settlePaint(el);
      if (mine !== token) return;
      if (problem) throw new Error(problem);
      ui.ready();
      ui.doc(lastName, EDITABLE[format] ? "" : "Read-only");
      ui.opened(buf, lastName);
    } catch (e) {
      if (mine === token) ui.error(`Couldn’t open ${lastName}: ${e?.message || e}`);
    } finally {
      if (raf) cancelAnimationFrame(raf);
    }
  }

  async function openSample() {
    ui.loading("Opening the sample…");
    try {
      const url = new URL(SAMPLE[format], import.meta.url);
      const res = await fetch(url);
      if (!res.ok) throw new Error(`sample fetch failed: ${res.status}`);
      await openBytes(await res.arrayBuffer(), SAMPLE[format].split("/").pop());
    } catch (e) {
      ui.error(e?.message || String(e));
    }
  }

  function mount() {
    ui?.destroy();
    document.title = `Nitro XML · ${office.APP_INFO[format].name} · ${{ embedded: "simplified", view: "view", full: "full" }[mode]} toolbar`;
    ui = office.mountOffice({
      container: app,
      el: makeEl(),
      format,
      mode,
      theme,
      chrome: mode === "full",
      edit: EDITABLE[format] && !VIEWER_ONLY && mode !== "view",
      // Framed (the site's front page shows the viewer alone): no strip of links above the app.
      links: window.parent !== window ? [] : [
        ["./index.html", "All demos"],
        [`?theme=${theme === "office" ? "quiet" : "office"}`, theme === "office" ? "Quiet look" : "Office look"],
        ["#diagnostics", "Diagnostics"],
        ["https://github.com/jgridifier/nitro-xml", "GitHub"],
      ],
      async onMode(m) {
        if (m === mode) return;
        // Remounting reopens the file; carry unsaved edits across as the new starting bytes.
        const carry = ui?.dirty ? await ui.snapshot() : null;
        if (carry) lastBytes = carry.buffer.slice(carry.byteOffset, carry.byteOffset + carry.byteLength);
        mode = m;
        history.replaceState(null, "", `./${format}-${m}.html${location.search}`);
        mount();
        if (lastBytes) {
          await openBytes(lastBytes, lastName);
          carry && ui.markDirty();
        } else ui.empty();
      },
      onFile: async (f) => leave() && openBytes(await f.arrayBuffer(), f.name),
      onSample() {
        if (leave()) openSample();
      },
      onClose() {
        if (!leave()) return;
        token++;
        lastBytes = null;
        ui.doc("", "");
        ui.empty();
      },
    });
    ui.empty();
  }

  mount();
  await openSample();
}

export function shell(format, mode) {
  document.body.innerHTML = '<div id="app" class="demo-root"></div>';
  return boot({ format, mode });
}

/** `?bare`: the element alone, filling the page, as a host app would embed it (no demo header). */
function bare(tag, mode, format, asked) {
  const p = new URLSearchParams(location.search);
  const el = document.createElement(tag);
  el.setAttribute("mode", mode);
  if (p.has("readonly")) el.setAttribute("readonly", p.get("readonly"));
  // mode=full draws the Office frame inside the element; `?toolbar=plain` is a host's opt-out.
  if (p.has("toolbar")) el.setAttribute("toolbar", p.get("toolbar"));
  if (p.has("view-actions")) el.setAttribute("view-actions", p.get("view-actions"));
  if (p.has("file-name")) el.setAttribute("file-name", p.get("file-name"));
  el.style.cssText = "display:flex;flex-direction:column;height:100vh;width:100vw";
  // Only an explicit `?theme=` is applied; otherwise the element follows the page and prefers-color-scheme.
  if (asked) el.setAttribute("theme", asked);
  document.documentElement.style.colorScheme = asked === "dark" ? "dark" : "";
  document.body.style.margin = "0";
  el.setAttribute("src", p.get("src") || new URL(SAMPLE[format], import.meta.url).href);
  window.addEventListener("nitro-request-edit", (e) => document.body.setAttribute("data-edit-requested", e.type));
  document.getElementById("app").replaceChildren(el);
}
