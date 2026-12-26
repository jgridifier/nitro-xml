// SPDX-License-Identifier: MIT
// Print and "Save as PDF" (lazy; off the first-load budget). Everything here prepares the page for the browser's
// own print, which is also what produces a PDF (the user picks "Save as PDF"; @nitro-xml/node/convert drives
// Chromium's page.pdf()). So the printout is plain print CSS over the same DOM the viewer paints:
//  - docx: the laid-out `.dve-print-page` boxes, one printed page each, at each page's own size (named @page).
//  - pptx: one page per visible slide, cloned from the painted slide at the deck's `sldSz` size.
//  - xlsx: one page per printed sheet page, painted by the engine (`host-print-plan`, `host-print-page`) so frozen panes
//    and the grid's virtualisation cannot cut rows.
// Viewer chrome (ribbon, rulers, caret, selection, squiggles, comment rail, notes, overlays) is not in the
// printed subtree: every sibling on the path from the printed subtree up to <html> is `display:none` in print.
import { hostRead, nitroError } from "./s.js";
import { appendWhole } from "./frame-scope.js";
import { fontsIn } from "./load-fonts.js";

const LIMIT_MS = 120000;
/** How long a print waits for a face still on its way; after that the text prints in the font it is shown in. */
const FONT_MS = 5000;
const frame = () => new Promise((r) => (typeof requestAnimationFrame === "function" ? requestAnimationFrame(r) : setTimeout(r, 0)));
const fmtOf = (el) => el.localName.slice(6);
const px = (v) => `${Math.round(v * 1000) / 1000}px`;

const BASE_CSS = `@media print{
[data-nxp-hide]{display:none!important}
[data-nxp-path]{display:block!important;position:static!important;float:none!important;width:auto!important;height:auto!important;min-height:0!important;max-height:none!important;margin:0!important;padding:0!important;border:0!important;overflow:visible!important;transform:none!important;zoom:1!important;contain:none!important;box-shadow:none!important;background:none!important;inset:auto!important;flex:none!important}
[data-nxp-path],[data-nxp-path] *{print-color-adjust:exact!important;-webkit-print-color-adjust:exact!important}
html,body{margin:0!important;padding:0!important;background:#fff!important;height:auto!important;overflow:visible!important}
::selection{background:transparent!important}
.nxp-surface{display:block!important}
.nxp-page{break-after:page;break-inside:avoid}
.nxp-page:last-child{break-after:auto}
}`;
const SURFACE_CSS = ".nxp-surface{display:none}.nxp-page{position:relative;overflow:hidden;background:#fff;margin:0}";

/** Wait until the document finished loading and painting (the same state `nitro-load` reports), or throw on timeout. */
export async function settle(el) {
  const d = el._d;
  if (!d) throw nitroError("no_document", "nitro-xml print: no document is loaded");
  const end = performance.now() + LIMIT_MS;
  // Pages laid out before a face arrives would print in another font than the one on the screen a moment later.
  await Promise.race([fontsIn(), new Promise((r) => setTimeout(r, FONT_MS))]);
  const late = () => nitroError("print_timeout", `nitro-xml print: the document did not finish laying out within ${LIMIT_MS} ms`);
  for (;;) {
    while (el._raf) {
      if (performance.now() > end) throw late();
      await frame();
    }
    await d.tick();
    await d._refining;
    if (!el._raf && d._t !== false && d._positionReady !== false && !d._measureCount && !d._outlineCount) return;
    if (performance.now() > end) throw late();
    await frame();
  }
}

/** A host op repainted behind the viewer's back: make the next tick take a fresh frame (as wp.js does for commands). */
function repaint(d) {
  d._nxMutGen = (d._nxMutGen | 0) + 1;
  d._nxPainted = 0;
}

function addStyle(root, css, undo) {
  const st = document.createElement("style");
  st.dataset.nxp = "";
  st.textContent = css;
  (root.head || root).append(st);
  undo.push(() => st.remove());
}

/** Keep `target` and the path above it; hide everything beside that path, in the page and in every shadow root. The path is
 * the one it is drawn on: a node shown through a slot (the Office frame's stage) goes up through the slot. */
function isolate(target, undo) {
  const mark = (n, a) => {
    n.setAttribute(a, "");
    undo.push(() => n.removeAttribute(a));
  };
  addStyle(document, BASE_CSS, undo);
  for (let cur = target; cur; ) {
    const parent = cur.parentNode || cur.host;
    if (cur.nodeType === 1) mark(cur, "data-nxp-path");
    if (!parent || parent.nodeType === 9) break;
    if (cur.nodeType !== 11) {
      for (const sib of parent.children) {
        if (sib !== cur && !/^(STYLE|SCRIPT|LINK)$/.test(sib.tagName)) mark(sib, "data-nxp-hide");
      }
    } else {
      addStyle(cur, BASE_CSS, undo);
    }
    cur = cur.assignedSlot || parent;
  }
}

/**
 * `@page` rules for each distinct paper size, and the rule that gives each page its size by name. `pick(node)`
 * is the selector that matches a page of that size: the viewer repaints its pages (a late fit-to-width tick
 * replaces every node), so for painted pages it matches on the inline size, not on an attribute we set.
 */
function pageSizes(pages, undo, shadow, pick) {
  const sizes = new Map();
  for (const [node, w, h] of pages) {
    if (!(w > 0 && h > 0) || !Number.isFinite(w + h)) throw nitroError("print_layout", `nitro-xml print: a page has no size (${w} x ${h})`);
    const name = `nxp-${Math.round(w * 100)}x${Math.round(h * 100)}`;
    const sel = pick ? pick(node) : `[data-nxp-pg="${name}"]`;
    if (!pick) {
      node.setAttribute("data-nxp-pg", name);
      undo.push(() => node.removeAttribute("data-nxp-pg"));
    }
    sizes.set(name, [w, h, sel]);
  }
  const at = [...sizes].map(([n, [w, h]]) => `@page ${n}{size:${px(w)} ${px(h)};margin:0}`).join("");
  const rules = [...sizes].map(([n, [, , sel]]) => `${sel}{page:${n}}`).join("");
  addStyle(document, `@page{margin:0}${at}`, undo);
  addStyle(shadow, `@media print{${rules}}`, undo);
}

/** A detached copy of painted DOM; cloneNode drops canvas pixels, so copy them. */
function snap(node) {
  const clone = node.cloneNode(true);
  const from = node.querySelectorAll("canvas");
  clone.querySelectorAll("canvas").forEach((c, i) => from[i] && c.getContext("2d").drawImage(from[i], 0, 0));
  for (const n of clone.querySelectorAll("[id]")) n.removeAttribute("id");
  return clone;
}

function surfaceOf(sr, undo) {
  const surface = document.createElement("div");
  surface.className = "nxp-surface";
  appendWhole(sr, surface);
  undo.push(() => surface.remove());
  addStyle(sr, SURFACE_CSS, undo);
  return surface;
}

function pageBox(w, h) {
  const p = document.createElement("div");
  p.className = "nxp-page";
  p.style.width = px(w);
  p.style.height = px(h);
  return p;
}

function docx(el, undo) {
  const sr = el.shadowRoot;
  const root = sr.querySelector(".dve-print-pages");
  const boxes = root ? [...root.querySelectorAll(":scope > .dve-print-page")] : [];
  if (!boxes.length) throw nitroError("print_layout", "nitro-xml print: the document has no laid-out pages");
  // `width: 816px` as the browser serialises it, and `width:816px` as a raw attribute would read.
  const pick = (b) => {
    const [w, h] = [b.style.width, b.style.height];
    return [": ", ":"].flatMap((a) => [": ", ":"].map((c) => `.dve-print-page[style*="width${a}${w}"][style*="height${c}${h}"]`)).join(",");
  };
  pageSizes(boxes.map((b) => [b, parseFloat(b.style.width), parseFloat(b.style.height)]), undo, sr, pick);
  addStyle(
    sr,
    "@media print{.dve-print-pages{display:block!important;gap:0!important;zoom:1!important;margin:0!important}.dve-print-page{margin:0!important;box-shadow:none!important;break-after:page;break-inside:avoid}.dve-print-page:last-child{break-after:auto}}",
    undo,
  );
  return { target: root, pages: boxes.length };
}

async function pptx(el, undo, note) {
  const sr = el.shadowRoot;
  const d = el._d;
  const plan = await hostRead(el, "host-print-plan", "");
  const { width, height, active, hidden } = plan;
  if (!(width > 0 && height > 0) || !Array.isArray(hidden)) throw nitroError("print_layout", "nitro-xml print: the engine returned no slide plan");
  const shown = hidden.flatMap((h, i) => (h ? [] : [i]));
  const skipped = hidden.length - shown.length;
  if (skipped) note(`${skipped} hidden slide(s) skipped`);
  if (!shown.length) throw nitroError("print_empty", "nitro-xml print: every slide is hidden");
  const surface = surfaceOf(sr, undo);
  const pages = [];
  try {
    for (const i of shown) {
      await el.shellAction("sheet", String(i));
      await settle(el);
      const slide = sr.querySelector('.dom [aria-roledescription="slide"]');
      if (!slide) throw nitroError("print_layout", `nitro-xml print: slide ${i + 1} did not paint`);
      const copy = snap(slide);
      copy.removeAttribute("aria-label");
      copy.style.cssText += `;position:absolute;left:0;top:0;width:${px(width)};height:${px(height)};transform:none;box-shadow:none`;
      const page = pageBox(width, height);
      page.append(copy);
      surface.append(page);
      pages.push([page, width, height]);
    }
  } finally {
    await el.shellAction("sheet", String(active));
    await settle(el);
  }
  pageSizes(pages, undo, sr);
  return { target: surface, pages: pages.length };
}

async function xlsx(el, undo, note) {
  const sr = el.shadowRoot;
  const d = el._d;
  const plan = await hostRead(el, "host-print-plan", "");
  if (!Array.isArray(plan.pages) || !(plan.pageWidth > 0 && plan.pageHeight > 0)) throw nitroError("print_layout", "nitro-xml print: the engine returned no page plan");
  for (const n of plan.notes || []) note(n);
  const surface = surfaceOf(sr, undo);
  const view = sr.querySelector(".v");
  if (view) view.style.visibility = "hidden";
  const pages = [];
  try {
    for (let i = 0; i < plan.pages.length; i++) {
      const g = plan.pages[i];
      await hostRead(el, "host-print-page", String(i));
      repaint(d);
      await settle(el);
      const grid = sr.querySelector(".dom .xg-root");
      if (!grid) throw nitroError("print_layout", `nitro-xml print: page ${i + 1} did not paint`);
      const copy = snap(grid);
      for (const n of copy.querySelectorAll(".xg-hd-sel,.xg-hd-full")) n.classList.remove("xg-hd-sel", "xg-hd-full");
      copy.style.cssText += `;position:absolute;left:${px(g.x)};top:${px(g.y)};width:${px(g.width)};height:${px(g.height)}`;
      const page = pageBox(plan.pageWidth, plan.pageHeight);
      page.append(copy);
      surface.append(page);
      pages.push([page, plan.pageWidth, plan.pageHeight]);
    }
  } finally {
    await hostRead(el, "host-print-end", "");
    repaint(d);
    await settle(el);
    if (view) view.style.visibility = "";
  }
  pageSizes(pages, undo, sr);
  return { target: surface, pages: pages.length };
}

/** Tear the print state down (idempotent). */
export function release(el) {
  const p = el._nxPrint;
  el._nxPrint = null;
  if (p) for (const u of p.undo.reverse()) u();
}

/** Lay the document out for print and keep it that way until `release`. Resolves with the page count. */
export async function prepare(el) {
  release(el);
  await settle(el);
  const f = fmtOf(el);
  if (f !== "docx" && f !== "pptx" && f !== "xlsx") throw nitroError("print_unsupported", `nitro-xml print: <${el.localName}> has no print layout`);
  const undo = [];
  const notes = [];
  const note = (n) => {
    notes.push(n);
    console.debug("nitro-xml print:", n);
  };
  try {
    const { target, pages } = await (f === "docx" ? docx(el, undo) : f === "pptx" ? pptx(el, undo, note) : xlsx(el, undo, note));
    isolate(target, undo);
    el._nxPrint = { undo, pages };
    el.dispatchEvent(new CustomEvent("nitro-print-ready", { detail: { pages, notes }, bubbles: true, composed: true }));
    return { pages, notes };
  } catch (e) {
    for (const u of undo.reverse()) u();
    throw e;
  }
}

/** Resolves once the document is laid out and the print pages exist; the page can then be printed (`page.pdf()`). */
export async function whenPrintReady(el) {
  return prepare(el);
}

/** Open the browser's print dialog on the print layout; resolves when the dialog closes. */
export function print(el, hint) {
  // One dialog at a time: Ctrl+P reaches both this module's key listener and the editor's shortcut table, and a second
  // `prepare` would tear down the layout the first dialog is showing.
  return (el._nxPrintRun ||= run(el, hint).finally(() => (el._nxPrintRun = null)));
}

async function run(el, hint) {
  await prepare(el);
  const closed = new Promise((r) => addEventListener("afterprint", r, { once: true }));
  let banner = null;
  if (hint) {
    banner = document.createElement("div");
    banner.setAttribute("role", "status");
    banner.textContent = hint;
    banner.style.cssText = "position:absolute;left:50%;transform:translateX(-50%);bottom:16px;z-index:9;padding:8px 14px;border-radius:6px;background:#323130;color:#fff;font:13px/1.35 'Segoe UI',Arial,sans-serif";
    el.shadowRoot.append(banner);
  }
  try {
    window.print();
    await closed;
  } finally {
    banner?.remove();
    release(el);
  }
}

export const exportPdf = (el) => print(el, "In the print dialog, choose “Save as PDF” as the destination.");

/**
 * A print that could not start (nothing to print, a page that did not lay out) is told to the host app (the element's
 * `error` and `nitro-error` events) and to the person (a message box); it never ends as an uncaught rejection.
 */
async function report(el, e) {
  el._emitError(e);
  const { openDialog, cleanMessage } = await import("./xlsx-dialog-kit.js");
  const { dlg, done } = openDialog(el, {
    testid: "print-error",
    title: "Print",
    html: `<p class="err" role="alert" data-testid="print-error-text"></p><div class="foot"><button type="button" class="ok" data-testid="print-error-ok">OK</button></div>`,
  });
  dlg.querySelector("[data-testid=print-error-text]").textContent = cleanMessage(e);
  const ok = dlg.querySelector("[data-testid=print-error-ok]");
  ok.addEventListener("click", () => dlg.close());
  ok.focus();
  await done;
}

/** The built-in `file.print` and `file.export-pdf` commands (ribbon, shortcut, execCommand). */
export async function command(el, id) {
  try {
    await (id === "file.print" ? print(el) : exportPdf(el));
  } catch (e) {
    await report(el, e);
    // The command was refused, not lost: `ok` is false in `nitro-commandexecuted`, and `execCommand` rejects.
    return { pe: { code: (e && e.code) || "print_failed", message: String((e && e.message) || e) } };
  }
  return {};
}

/** Ctrl/Cmd+P prints this layout, in editors as well as read-only viewers (the browser's own print would print the chrome). */
export function attach(el) {
  if (el._nxPrintKey) return;
  el._nxPrintKey = (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || e.key.toLowerCase() !== "p") return;
    e.preventDefault();
    print(el).catch((x) => report(el, x)).catch((x) => el._emitError(x));
  };
  el.addEventListener("keydown", el._nxPrintKey);
}
