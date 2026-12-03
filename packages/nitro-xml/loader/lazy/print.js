// SPDX-License-Identifier: MIT
// File > Print: a print view (options + clean preview) and the browser print dialog (Save as PDF works there).
// Lazy chunk, loaded by `print()` on the viewer element. Read-only: it never touches the document bytes.
//
// The pages come from the viewer's own painters: Word pages are the `.dve-print-page` nodes, PowerPoint slides
// are painted one by one through the normal slide navigation, Excel prints the rendered grid of each sheet.
// Sheets of paper are placeholders until they scroll into view (preview) or are printed, so a long document
// never holds every page's DOM twice. In `@media print` only the sheets are visible; the app chrome is hidden.

const PAPER = { letter: [816, 1056], a4: [794, 1123], legal: [816, 1344], a3: [1123, 1587] };
const TAG = "nitro-print";

const CSS = `
:host{position:fixed;inset:0;z-index:2147483000;display:block;font:13px/1.4 var(--nx-font-sans,"Segoe UI",system-ui,-apple-system,Arial,sans-serif);color:var(--nx-ink,#242424)}
.np{position:absolute;inset:0;display:flex;background:var(--nx-canvas,#e6e6e6)}
.panel{flex:none;width:280px;box-sizing:border-box;padding:16px;overflow:auto;background:var(--nx-bg,#fff);border-right:1px solid var(--nx-border,#e1dfdd)}
.panel h2{margin:0 0 4px;font-size:20px;font-weight:600}
.panel .sub{margin:0 0 14px;color:var(--nx-ink-muted,#605e5c)}
.panel label{display:block;margin:10px 0 3px;font-weight:600}
.panel input[type=text],.panel input[type=number],.panel select{width:100%;box-sizing:border-box;padding:5px 6px;font:inherit;color:inherit;background:var(--nx-bg,#fff);border:1px solid var(--nx-border,#c8c6c4);border-radius:var(--nx-radius,4px)}
.panel input[aria-invalid=true]{border-color:#c50f1f}
.panel .chk{display:flex;align-items:center;gap:6px;margin:10px 0 0;font-weight:400}
.panel .err{min-height:1.2em;margin:3px 0 0;color:#c50f1f;font-size:12px}
.panel .acts{display:flex;gap:8px;margin-top:18px}
.panel button{flex:1;padding:7px 10px;font:inherit;cursor:pointer;color:inherit;background:var(--nx-bg,#fff);border:1px solid var(--nx-border,#c8c6c4);border-radius:var(--nx-radius,4px)}
.panel button.go{color:var(--nx-accent-contrast,#fff);background:var(--nx-accent,#185abd);border-color:var(--nx-accent,#185abd)}
.panel button:disabled{opacity:.5;cursor:default}
.panel :focus-visible{outline:2px solid var(--nx-accent,#185abd);outline-offset:1px}
.pv{flex:1;min-width:0;overflow:auto;padding:20px}
.sheets{display:flex;flex-direction:column;align-items:center;gap:16px}
.sheet{position:relative;flex:none;overflow:hidden;background:#fff;color:#202124;box-shadow:0 1px 3px #20212430,0 4px 12px #20212420}
.sheet>.vh{position:absolute;display:block;min-height:0;transform-origin:0 0;overflow:hidden}
.foot{margin:12px 0 0;color:var(--nx-ink-muted,#605e5c)}
@media print{
:host{position:static;display:block}
.np{position:static;display:block;background:none}
.panel{display:none}
.pv{overflow:visible;padding:0}
.sheets{display:block;gap:0;zoom:1!important}
.sheet{box-shadow:none;break-inside:avoid}
.sheet+.sheet{break-before:page}
}
`;

const PRINT_ISOLATE = `@media print{html,body{margin:0!important;padding:0!important;background:none!important}body>:not(${TAG}){display:none!important}}`;

/** "1-3, 5, 7-" -> sorted unique 0-based indexes within `n`; null when the text is not a valid range. */
export function parseRange(text, n) {
  const t = String(text || "").trim();
  if (!t) return Array.from({ length: n }, (_, i) => i);
  const out = new Set();
  for (const part of t.split(",")) {
    const m = /^\s*(\d*)\s*(-)?\s*(\d*)\s*$/.exec(part);
    if (!m || (!m[1] && !m[3])) return null;
    const a = m[1] ? +m[1] : 1;
    const b = m[2] ? (m[3] ? +m[3] : n) : a;
    if (a < 1 || b < a || a > n) return null;
    for (let i = a; i <= Math.min(b, n); i++) out.add(i - 1);
  }
  return [...out].sort((x, y) => x - y);
}

/** Pure layout: which sheets of paper result from the units and options. Exported for tests. */
export function layoutSheets(units, o) {
  const sheets = [];
  units.forEach((u, ui) => {
    const landscapeUnit = u.w > u.h;
    let [pw, ph] = o.paper === "file" ? [u.w, u.h] : PAPER[o.paper] || PAPER.letter;
    const want = o.orient === "auto" ? (landscapeUnit && !u.paged ? "landscape" : "portrait") : o.orient;
    if ((want === "landscape") !== pw > ph) [pw, ph] = [ph, pw];
    const filled = Math.min(pw / u.w, ph / u.h);
    let k;
    if (u.paged) k = o.fit ? Math.min(1, filled) : o.scale / 100;
    else k = (o.paper === "file" && pw === u.w && ph === u.h ? 1 : filled) * (o.scale / 100);
    if (!(k > 0)) k = 1;
    if (!u.paged) {
      sheets.push({ ui, pw, ph, k, cx: 0, cy: 0, ox: (pw - u.w * k) / 2, oy: (ph - u.h * k) / 2, w: u.w, h: u.h });
      return;
    }
    const tw = pw / k;
    const th = ph / k;
    const cols = Math.max(1, Math.ceil(u.w / tw - 1e-6));
    const rows = Math.max(1, Math.ceil(u.h / th - 1e-6));
    for (let c = 0; c < cols; c++)
      for (let r = 0; r < rows; r++) sheets.push({ ui, pw, ph, k, cx: c * tw, cy: r * th, ox: 0, oy: 0, w: Math.min(tw, u.w - c * tw), h: Math.min(th, u.h - r * th) });
  });
  return sheets;
}

const px = (n) => `${Math.round(n * 100) / 100}px`;
const tick = (el) => (el._d ? el._d.tick() : Promise.resolve());

function px0(v) {
  return Number.parseFloat(v) || 0;
}

/** Word: the pages the print-layout painter already produced. */
function wordUnits(el) {
  const pages = [...el.shadowRoot.querySelectorAll(".dve-print-page")];
  return pages.map((p) => {
    const w = px0(p.style.width) || p.offsetWidth;
    const h = px0(p.style.height) || p.offsetHeight;
    return {
      w,
      h,
      make() {
        const c = p.cloneNode(true);
        c.removeAttribute("data-nitro-current");
        return c;
      },
    };
  });
}

/** cloneNode drops canvas pixels (charts, effects): copy them across. */
function deepClone(node) {
  const clone = node.cloneNode(true);
  const from = node.querySelectorAll("canvas");
  clone.querySelectorAll("canvas").forEach((c, i) => from[i] && c.getContext("2d").drawImage(from[i], 0, 0));
  return clone;
}

/** The bytes as they are now (edits included), without touching the save/dirty bookkeeping. */
async function currentBytes(el) {
  const d = el._d;
  if (el._readonly) return d._ensureOriginalBytes();
  return (await d._request("saved", () => d._worker.postMessage({ type: "save" }))).bytes;
}

const frame = () => new Promise((r) => requestAnimationFrame(() => r()));

/**
 * PowerPoint / Excel paint one slide or sheet at a time. A second, hidden element of the same kind opens the same
 * bytes and steps through them (as the slide thumbnails do), so the live viewer's position, focus and caret are untouched.
 */
async function visitUnits(el, pick) {
  const bytes = await currentBytes(el);
  const doc = el.ownerDocument;
  const h = doc.createElement(el.localName);
  const box = el.getBoundingClientRect();
  h.setAttribute("readonly", "");
  h.setAttribute("aria-hidden", "true");
  h.inert = true;
  h.style.cssText = `position:fixed;left:-9000px;top:0;width:${Math.max(640, box.width)}px;height:${Math.max(400, box.height)}px;visibility:hidden;pointer-events:none`;
  doc.body.append(h);
  try {
    await h.loadBuffer(bytes.slice(0), el._d._name);
    const { settle } = await import("./host-position.js");
    await settle(h);
    const count = ((await h.shellAction("ui")).ui.tabs || []).length;
    const units = [];
    for (let i = 0; i < count; i++) {
      await h.shellAction("sheet", String(i));
      let u = null;
      for (let t = 0; t < 40 && !u; t++) {
        h._d.pushEvent({ kind: 6, time_ms: performance.now(), width: box.width, height: box.height, dpr: 1 });
        await h._d.tick();
        await h._d._refining;
        await frame();
        u = pick(h.shadowRoot);
      }
      if (!u) throw new Error(`print: ${el.localName === "nitro-pptx" ? "slide" : "sheet"} ${i + 1} did not render`);
      units.push(u);
    }
    return units;
  } finally {
    h.remove();
  }
}

function slideUnit(sr) {
  const s = sr.querySelector(".dom > [aria-roledescription=slide]");
  if (!s) return null;
  const w = px0(s.style.width) || s.offsetWidth;
  const h = px0(s.style.height) || s.offsetHeight;
  const c = deepClone(s);
  c.style.transform = "none";
  c.removeAttribute("aria-label");
  c.setAttribute("aria-hidden", "true");
  c.querySelectorAll(".pptx-sel").forEach((n) => n.remove());
  return { w, h, make: () => deepClone(c) };
}

function sheetUnit(sr) {
  const q = sr.querySelector(".xg-q-main");
  const plane = q && q.querySelector(".xg-plane");
  if (!plane) return null;
  let w = 0;
  let h = 0;
  for (const c of plane.querySelectorAll(".xg-cells > *")) {
    w = Math.max(w, c.offsetLeft + c.offsetWidth);
    h = Math.max(h, c.offsetTop + c.offsetHeight);
  }
  w = Math.min(w || q.clientWidth, q.clientWidth) || 1;
  h = Math.min(h || q.clientHeight, q.clientHeight) || 1;
  const c = deepClone(plane);
  c.querySelector(".xg-overlay")?.remove();
  c.style.transform = "none";
  c.style.position = "absolute";
  return { w, h, paged: true, grid: true, make: () => deepClone(c) };
}

async function collect(el) {
  const fmt = el.localName.slice(6);
  if (fmt === "docx") {
    await (await import("./host-position.js")).settle(el);
    return wordUnits(el);
  }
  if (fmt === "pptx") return visitUnits(el, slideUnit);
  return visitUnits(el, sheetUnit);
}

/** The viewer's CSS, re-scoped from the shadow root (`:host`) to the wrapper of each sheet. */
function viewerCss(el) {
  const css = [...el.shadowRoot.querySelectorAll("style")].map((s) => s.textContent).join("\n");
  return css.replace(/:host\(([^)]*)\)/g, ".vh$1").replace(/:host/g, ".vh");
}

function tokens(el) {
  const v = [];
  for (let i = 0; i < el.style.length; i++) if (el.style[i].startsWith("--")) v.push(el.style[i] + ":" + el.style.getPropertyValue(el.style[i]));
  return v.join(";");
}

function field(id, label, control) {
  return `<label for="${id}">${label}</label>${control}`;
}

/**
 * Open the print view (default) or go straight to the browser print dialog (`{ preview: false }`).
 * Resolves once the view is open (preview) or the browser print dialog has finished (direct).
 */
export async function print(el, opts = {}) {
  if (!el._d) throw new Error("no document");
  if (el._print) return el._print.done;
  const fmt = el.localName.slice(6);
  const doc = el.ownerDocument;
  const returnFocus = doc.activeElement;
  // Laying out a long document can take a while: say so, and ignore a second request meanwhile.
  const busy = doc.createElement("nitro-print-busy");
  busy.setAttribute("role", "status");
  busy.setAttribute("data-testid", "print-busy");
  busy.style.cssText = "position:fixed;inset:0;z-index:2147483000;display:flex;align-items:center;justify-content:center;font:14px system-ui,sans-serif;color:var(--nx-ink,#242424);background:color-mix(in srgb,var(--nx-bg,#fff) 70%,transparent)";
  busy.textContent = "Preparing pages to print…";
  doc.body.appendChild(busy);
  let preparing;
  el._print = { done: new Promise((r) => (preparing = r)), close() {} };
  let units;
  try {
    units = await collect(el);
  } catch (e) {
    el._print = null;
    throw e;
  } finally {
    busy.remove();
    preparing();
  }
  if (!units.length) throw new Error("nothing to print");

  const o = { paper: "file", orient: "auto", scale: 100, fit: false, grid: true, range: "" };
  if (fmt === "xlsx") o.paper = "letter";
  const host = doc.createElement(TAG);
  host.setAttribute("data-testid", "print-dialog");
  const sr = host.attachShadow({ mode: "open" });
  const preview = opts.preview !== false;
  const style = doc.createElement("style");
  style.textContent = CSS + (preview ? "" : "@media screen{:host{display:none}}") + viewerCss(el);
  const pageStyle = doc.createElement("style");
  pageStyle.setAttribute("data-nitro-print", "");
  const chromeVars = tokens(el);
  const themeAttr = el.getAttribute("data-theme");
  if (themeAttr) host.setAttribute("data-theme", themeAttr);
  if (chromeVars) host.style.cssText = chromeVars;

  const opt = (v, t, sel) => `<option value="${v}"${v === sel ? " selected" : ""}>${t}</option>`;
  const noun = fmt === "pptx" ? "slides" : fmt === "xlsx" ? "sheets" : "pages";
  sr.innerHTML = `<div class="np" role="dialog" aria-modal="true" aria-label="Print"><div class="panel">
<h2>Print</h2><p class="sub" data-testid="print-page-count" aria-live="polite"></p>
${field("np-range", "Pages", `<input id="np-range" data-testid="print-range" type="text" placeholder="All, or e.g. 1-3, 5" autocomplete="off" aria-describedby="np-err" />`)}
<p class="err" id="np-err" role="alert"></p>
${field("np-paper", "Paper size", `<select id="np-paper" data-testid="print-paper">${fmt === "xlsx" ? "" : opt("file", "As in the file", o.paper)}${opt("letter", "Letter", o.paper)}${opt("a4", "A4", o.paper)}${opt("legal", "Legal", o.paper)}${opt("a3", "A3", o.paper)}</select>`)}
${field("np-orient", "Orientation", `<select id="np-orient" data-testid="print-orientation">${opt("auto", fmt === "xlsx" ? "Portrait" : "As in the file", "auto")}${fmt === "xlsx" ? "" : opt("portrait", "Portrait", "")}${opt("landscape", "Landscape", "")}</select>`)}
${field("np-scale", "Scale (%)", `<input id="np-scale" data-testid="print-scale" type="number" min="10" max="400" step="5" value="100" />`)}
${fmt === "xlsx" ? `<label class="chk"><input type="checkbox" id="np-fit" data-testid="print-fit" />Fit sheet on one page</label><label class="chk"><input type="checkbox" id="np-grid" data-testid="print-gridlines" checked />Print gridlines</label>` : ""}
<div class="acts"><button type="button" class="go" data-testid="print-submit">Print</button><button type="button" data-testid="print-cancel">Cancel</button></div>
<p class="foot">Print opens your browser's print dialog. Choose "Save as PDF" as the destination to save a PDF.</p>
</div><div class="pv" data-testid="print-preview" tabindex="-1"><div class="sheets" part="sheets"></div></div></div>`;
  sr.prepend(style);
  const $ = (s) => sr.querySelector(s);
  const sheetsEl = $(".sheets");
  const err = $("#np-err");
  const rangeIn = $("#np-range");
  const goBtn = $(".go");

  let list = [];
  let sel = [];
  const live = new Set();
  let io = null;

  const fill = (i) => {
    const s = list[i];
    const box = sheetsEl.children[sel.indexOf(i)];
    if (!box || box.firstChild) return;
    const wrap = doc.createElement("div");
    wrap.className = "vh";
    wrap.style.cssText = `left:0;top:0;width:${px(units[s.ui].w)};height:${px(units[s.ui].h)};transform:translate(${px(s.ox)},${px(s.oy)}) scale(${s.k}) translate(${px(-s.cx)},${px(-s.cy)});`;
    wrap.appendChild(units[s.ui].make());
    if (units[s.ui].grid && !o.grid) wrap.querySelectorAll(".xg-lines").forEach((n) => n.remove());
    box.appendChild(wrap);
    live.add(i);
  };
  const drop = (i) => {
    const box = sheetsEl.children[sel.indexOf(i)];
    if (box) box.replaceChildren();
    live.delete(i);
  };

  const relayout = () => {
    const n = Number(o.scale);
    err.textContent = "";
    rangeIn.removeAttribute("aria-invalid");
    list = layoutSheets(units, { ...o, scale: n > 0 ? n : 100 });
    const r = parseRange(o.range, list.length);
    if (!r) {
      err.textContent = `Enter ${noun} like 1-3, 5 (1 to ${list.length}).`;
      rangeIn.setAttribute("aria-invalid", "true");
      goBtn.disabled = true;
      return;
    }
    goBtn.disabled = false;
    sel = r;
    io && io.disconnect();
    live.clear();
    sheetsEl.replaceChildren(
      ...sel.map((i) => {
        const b = doc.createElement("div");
        b.className = "sheet";
        b.dataset.testid = "print-page";
        b.dataset.index = String(i + 1);
        b.style.cssText = `width:${px(list[i].pw)};height:${px(list[i].ph)};page:np${list[i].pw}x${list[i].ph}`;
        b.dataset.paper = `${Math.round(list[i].pw)}x${Math.round(list[i].ph)}`;
        return b;
      }),
    );
    const maxW = Math.max(...sel.map((i) => list[i].pw), 1);
    const avail = Math.max(120, ($(".pv").clientWidth || 800) - 40);
    sheetsEl.style.zoom = String(Math.min(1, avail / maxW));
    $("[data-testid=print-page-count]").textContent = `${sel.length} of ${list.length} ${list.length === 1 ? noun.replace(/s$/, "") : noun} · ${sel.length} sheet${sel.length === 1 ? "" : "s"} of paper`;
    const sizes = [...new Set(sel.map((i) => `${list[i].pw}x${list[i].ph}`))];
    pageStyle.textContent = PRINT_ISOLATE + "@page{margin:0}" + sizes.map((s) => `@page np${s}{size:${s.replace("x", "px ")}px;margin:0}`).join("");
    io = new IntersectionObserver(
      (ents) => {
        for (const e of ents) {
          const i = sel[[...sheetsEl.children].indexOf(e.target)];
          if (e.isIntersecting) fill(i);
          else if (!printing) drop(i);
        }
      },
      { root: $(".pv"), rootMargin: "600px 0px" },
    );
    for (const c of sheetsEl.children) io.observe(c);
  };

  let printing = false;
  const fillAll = () => {
    printing = true; // keep every sheet until the print is over
    for (const i of sel) fill(i);
  };
  const finished = () => {
    printing = false;
    if (!preview) close();
    else relayout();
  };

  const submit = () =>
    new Promise((resolve) => {
      fillAll();
      doc.defaultView.addEventListener("afterprint", () => { finished(); resolve(); }, { once: true });
      doc.defaultView.print();
    });

  let resolveDone;
  const done = new Promise((r) => (resolveDone = r));
  const close = () => {
    io && io.disconnect();
    doc.removeEventListener("keydown", onKey, true);
    doc.defaultView.removeEventListener("beforeprint", fillAll);
    host.remove();
    pageStyle.remove();
    el._print = null;
    if (returnFocus && returnFocus.focus) returnFocus.focus();
    el.dispatchEvent(new CustomEvent("nitro-print-close", { bubbles: true, composed: true }));
    resolveDone();
  };
  const onKey = (e) => {
    if (e.key === "Escape" && preview) {
      e.preventDefault();
      e.stopPropagation();
      close();
    } else if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "p") {
      // The browser's own print would capture the page behind the view; the view is the print.
      e.preventDefault();
      e.stopPropagation();
      if (!goBtn.disabled) void submit();
    }
  };
  doc.addEventListener("keydown", onKey, true);
  doc.defaultView.addEventListener("beforeprint", fillAll);
  el._print = { done, close };

  if (fmt === "xlsx") {
    $("#np-fit").onchange = (e) => { o.fit = e.target.checked; relayout(); };
    $("#np-grid").onchange = (e) => { o.grid = e.target.checked; relayout(); };
  }
  rangeIn.oninput = () => { o.range = rangeIn.value; relayout(); };
  $("#np-paper").onchange = (e) => { o.paper = e.target.value; relayout(); };
  $("#np-orient").onchange = (e) => { o.orient = e.target.value; relayout(); };
  $("#np-scale").oninput = (e) => { o.scale = e.target.value === "" ? 100 : Number(e.target.value); relayout(); };
  goBtn.onclick = () => void submit();
  $("[data-testid=print-cancel]").onclick = close;

  doc.head.appendChild(pageStyle);
  doc.body.appendChild(host);
  relayout();
  if (!preview) {
    await submit();
    return;
  }
  rangeIn.focus();
  el.dispatchEvent(new CustomEvent("nitro-print-open", { bubbles: true, composed: true, detail: { sheets: list.length } }));
}
