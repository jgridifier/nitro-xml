// SPDX-License-Identifier: MIT
// Extension API v1, DOM half (lazy): the ribbon controls, the dropdown, the side pane and the docx context menu.
// The registry, validation and events are in ext.js.
import { nitroError } from "./s.js";
import { openMenu } from "./ctxmenu.js";
import { state, context, ctxItems, customState } from "./ext.js";
import { viewOffset } from "./frame-scope.js";

const bad = (m, code = "bad_extension") => nitroError(code, "nitro-xml extension API: " + m);

const STYLE = `
:host{position:relative}
.xp{position:absolute;right:0;bottom:0;z-index:20;box-sizing:border-box;display:flex;flex-direction:column;min-height:0;overflow:hidden;background:var(--nx-surface-2,var(--tabs,#f3f2f1));color:var(--fg,var(--nx-ink,inherit));border-left:1px solid var(--bd,var(--nx-border,#e1dfdd));font:13px/1.4 system-ui,sans-serif}
.xp[hidden]{display:none}
.xp-head{display:flex;align-items:baseline;gap:8px;padding:10px 12px;border-bottom:1px solid var(--bd,var(--nx-border,#e1dfdd))}
.xp-head strong{flex:1}
.xp-x{all:unset;cursor:pointer;padding:0 6px;font-size:16px;line-height:1;border-radius:var(--rs,var(--nx-radius-sm,2px))}
.xp-x:hover,.xp-x:focus-visible{background:color-mix(in srgb,currentcolor 20%,transparent)}
.xp-body{flex:1;min-height:0;overflow:auto;padding:8px 12px}
.xp-body:focus{outline:none}
[data-ext] svg{width:16px;height:16px;flex:none}
`;

/** Width beside the document for the open pane; a sheet's scrollbar keeps its own room next to it (`xlsx-scrollbars.js`). */
function room(el, width) {
  el._nxPaneRoom = width;
  if (el._nxFitRoom) el._nxFitRoom();
  else if (el._v) el._v.style.marginRight = width ? `${width}px` : "";
}

const DROP = new Set(["script", "foreignobject", "iframe", "object", "embed", "style", "animate", "set", "audio", "video"]);

/** An inline SVG string to a detached, inert `<svg>`: no scripts, no handlers, no external references. */
export function svgFrom(s, what) {
  const doc = typeof s === "string" && /^\s*<svg[\s>]/i.test(s) ? new DOMParser().parseFromString(s, "image/svg+xml") : null;
  const root = doc && doc.documentElement;
  if (!root || root.localName !== "svg" || doc.querySelector("parsererror")) throw bad(`${what}: "icon" must be an SVG string such as '<svg viewBox="0 0 24 24"><path d="M5 12h14"/></svg>'`, "bad_icon");
  for (const n of [...root.querySelectorAll("*")]) if (DROP.has(n.localName.toLowerCase())) n.remove();
  for (const n of [root, ...root.querySelectorAll("*")]) {
    for (const a of [...n.attributes]) {
      const v = a.value.trim();
      if (/^on/i.test(a.name) || (/href$/i.test(a.name) && !v.startsWith("#")) || /url\(\s*['"]?(?!#)/i.test(v)) n.removeAttribute(a.name);
    }
  }
  const out = document.importNode(root, true);
  out.setAttribute("aria-hidden", "true");
  out.setAttribute("focusable", "false");
  if (!out.getAttribute("viewBox")) out.setAttribute("viewBox", "0 0 24 24");
  return out;
}

function style(root) {
  if (!root.querySelector("style[data-ext]")) {
    const st = document.createElement("style");
    st.dataset.ext = "1";
    st.textContent = STYLE;
    root.appendChild(st);
  }
}

/** Build one host control for the element's own chrome. Clicks reach `shellAction("cmd", id)` through `data-a`/`data-g`. */
export function button(e, small) {
  const b = document.createElement("button");
  b.type = "button";
  if (small) b.className = "ribbon-small ribbon-labelled";
  b.dataset.ext = e.id;
  b.dataset.a = "cmd";
  b.dataset.g = e.id;
  b.dataset.testid = "ribbon-command-" + e.id;
  b.setAttribute("aria-label", e.label);
  b.title = e.tooltip || e.label;
  if (e.shortcut) b.title += ` (${e.shortcut})`;
  if (e.menu) b.setAttribute("aria-haspopup", "menu");
  if (e.iconNode) b.appendChild(e.iconNode.cloneNode(true));
  const t = document.createElement("span");
  t.textContent = e.label;
  b.appendChild(t);
  return b;
}

const same = (a, b) => a.length === b.length && a.every((x, i) => x === b[i]);

/** Put the host commands into the element's chrome (idempotent: re-run after every chrome swap). */
export function inject(el) {
  const ch = el._ch;
  const s = el._ext;
  if (!ch || !s) return;
  if (!s.mo) {
    // The shell also patches the chrome in place (formula bar, state), which can drop host controls without a top-level swap.
    // Re-check once per frame; `inject` and `paint` only touch the DOM when something is missing or stale.
    let queued = false;
    s.mo = new MutationObserver(() => {
      if (queued) return;
      queued = true;
      requestAnimationFrame(() => {
        queued = false;
        if (el.isConnected) inject(el);
      });
    });
    s.mo.observe(ch, { childList: true, subtree: true });
  }
  const list = s.adds();
  const have = [...ch.querySelectorAll("[data-ext]")].map((b) => b.dataset.ext);
  const homePanel = ch.querySelector('.ribbon-panel[data-ribbon-tab="home"]');
  const want = list.map((e) => e.id);
  if (same(have, want) && have.every((id) => !homePanel || homePanel.contains(ch.querySelector(`[data-ext="${id}"]`)))) return;
  for (const g of ch.querySelectorAll("[data-ext-grp]")) g.remove();
  for (const b of ch.querySelectorAll("[data-ext]")) b.remove();
  if (!list.length) return;
  style(el.shadowRoot);
  if (homePanel) {
    for (const e of list) {
      const label = e.group || "Actions";
      let g = [...homePanel.querySelectorAll(".ribbon-group")].find((x) => (x.dataset.label || "").toLowerCase() === label.toLowerCase());
      if (!g) {
        g = document.createElement("div");
        g.className = "ribbon-group";
        g.dataset.label = label;
        g.dataset.caption = label;
        g.dataset.extGrp = "";
        g.setAttribute("role", "group");
        g.setAttribute("aria-label", label);
        homePanel.appendChild(g);
      }
      g.appendChild(button(e, true));
    }
  } else {
    const bar = ch.querySelector(".xve-ribbon") || ch;
    for (const e of list) bar.appendChild(button(e, false));
  }
  paint(el);
}

/** Enabled / pressed state of every host control, and the hidden / disabled built-ins. */
export function paint(el) {
  const s = el._ext;
  const ch = el._ch;
  if (!s) return;
  const roots = [ch, el.shadowRoot, el._officeFrame && el._officeFrame.root].filter(Boolean);
  for (const c of s.cmds.values()) {
    const st = customState(el, c);
    for (const root of roots) {
      for (const b of root.querySelectorAll(`[data-ext="${c.id}"],[data-hcmd="${c.id}"]`)) {
        b.disabled = !st.enabled;
        if (c.pressed) b.setAttribute("aria-pressed", String(st.pressed));
      }
    }
  }
  if (!ch) return;
  for (const id of s.hide) for (const b of ch.querySelectorAll(`[data-g="${id}"]`)) b.closest(".ribbon-split,.ribbon-split-large") ? b.closest(".ribbon-split,.ribbon-split-large").remove() : b.remove();
  for (const id of s.dis) {
    for (const b of ch.querySelectorAll(`[data-g="${id}"]`)) {
      b.disabled = true;
      b.setAttribute("aria-disabled", "true");
    }
  }
}

/** The dropdown of a `menu` command, under its button. */
export async function openCommandMenu(el, c) {
  const b = (el._ch && el._ch.querySelector(`[data-ext="${c.id}"]`)) || [el._officeFrame && el._officeFrame.root, el.shadowRoot].map((r) => r && r.querySelector(`[data-hcmd="${c.id}"]`)).find(Boolean);
  const r = b ? b.getBoundingClientRect() : el.getBoundingClientRect();
  const ctx = context(el);
  const wrap = (f) => (f ? !!f(ctx) : true);
  openMenu({
    root: el.shadowRoot,
    x: r.left,
    y: b ? r.bottom : r.top,
    label: c.label,
    items: c.menu.map((m) => ({ id: m.id, label: m.label, disabled: !wrap(m.enabled), run: () => m.onClick(ctx) })),
    fallback: () => (el._v || el).focus({ preventScroll: true }),
    onError: (e) => el._emitError(e),
  });
}

/** Without the full ribbon docx has no right-click menu of its own (ribbon/word-menu.js): show one only when a host item applies, so the browser menu stays otherwise. */
export function menus(el) {
  if (el.localName !== "nitro-docx" || el._xcm) return;
  el._xcm = 1;
  el.addEventListener("contextmenu", (e) => {
    if (e.defaultPrevented || el._nxWordMenu || el.getAttribute("contextmenu") === "browser" || !el.document || !el._v || !e.composedPath().includes(el._v)) return;
    const items = ctxItems(el, "text");
    if (!items.length) return;
    e.preventDefault();
    openMenu({
      root: el.shadowRoot,
      x: e.clientX,
      y: e.clientY,
      label: "Document",
      items,
      fallback: () => el._v.focus({ preventScroll: true }),
      onError: (err) => el._emitError(err),
    });
  });
}

const emit = (el, id, open) => el.dispatchEvent(new CustomEvent("nitro-pane", { detail: { id, open }, bubbles: true, composed: true }));

export async function showPane(el, p) {
  const s = state(el);
  if (s.open) await hidePane(el, s.panes.get(s.open));
  const sr = el.shadowRoot;
  style(sr);
  const a = document.createElement("aside");
  a.className = "xp";
  a.setAttribute("part", "pane");
  a.setAttribute("aria-label", p.title);
  a.dataset.pane = p.id;
  a.dataset.testid = "pane-" + p.id;
  a.style.width = p.width + "px";
  a.innerHTML = '<div class="xp-head"><strong></strong><button type="button" class="xp-x"></button></div><div class="xp-body" tabindex="-1"></div>';
  a.querySelector("strong").textContent = p.title;
  const x = a.querySelector(".xp-x");
  x.textContent = "×";
  x.setAttribute("aria-label", `Close ${p.title} pane`);
  x.addEventListener("click", () => hidePane(el, p));
  a.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      hidePane(el, p);
    }
  });
  const fit = () => {
    a.style.top = viewOffset(el).top + "px";
  };
  sr.appendChild(a);
  room(el, p.width);
  fit();
  const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(fit);
  ro && ro.observe(el);
  s.open = p.id;
  s.close = null;
  try {
    const out = await p.render(a.querySelector(".xp-body"), context(el));
    if (typeof out === "function") s.close = out;
  } catch (e) {
    ro && ro.disconnect();
    a.remove();
    room(el, 0);
    s.open = null;
    throw Object.assign(e instanceof Error ? e : new Error(String(e)), { code: (e && e.code) || "extension_callback" });
  }
  s.ro = ro;
  emit(el, p.id, true);
}

export async function hidePane(el, p) {
  const s = state(el);
  if (!p || s.open !== p.id) return;
  s.open = null;
  const sr = el.shadowRoot;
  const a = sr && sr.querySelector(`.xp[data-pane="${p.id}"]`);
  s.ro && s.ro.disconnect();
  try {
    s.close && s.close();
    p.onClose && p.onClose(context(el));
  } catch (e) {
    el._emitError(Object.assign(e instanceof Error ? e : new Error(String(e)), { code: "extension_callback" }));
  }
  s.close = null;
  const had = a && a.contains(sr.activeElement);
  a && a.remove();
  room(el, 0);
  if (had && el._v) el._v.focus({ preventScroll: true });
  emit(el, p.id, false);
}
