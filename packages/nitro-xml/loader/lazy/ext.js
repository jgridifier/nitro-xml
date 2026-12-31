// SPDX-License-Identifier: MIT
// Extension API v1 (lazy; off the first-load budget): custom ribbon commands, context-menu items, side panes,
// command execution / state and the selection and command events. The element's methods are one-line stubs that
// import this file; it is also attached when a document opens (ha.js) so the events and shortcuts work even
// when nothing was registered. Every invalid registration throws a NitroError (code `bad_extension`,
// `duplicate_id`, `shortcut_conflict`, ...); nothing is ignored silently. UI work lives in ext-ui.js.
import { cmdSelector } from "./cmd-state.js";
import { COMMANDS, SHORTCUTS } from "./command-ids.js";
import { nitroError } from "./s.js";

export const API_VERSION = 1;

// The element's single eager stub list also covers the highlight methods; they stay in their own chunk.
const hl = (n) => (el, ...a) => import("./host-highlights.js").then((m) => m[n](el, ...a));
export const setHighlights = hl("setHighlights");
export const addHighlights = hl("addHighlights");
export const removeHighlight = hl("removeHighlight");
export const clearHighlights = hl("clearHighlights");
export const revealHighlight = hl("revealHighlight");
// Print / PDF export (print.js); named here because the element's single eager stub list routes by method name.
const pr = (n) => (el) => import("./print.js").then((m) => m[n](el));
export const print = pr("print");
export const exportPdf = pr("exportPdf");
export const whenPrintReady = pr("whenPrintReady");
const FORMATS = ["xlsx", "docx", "pptx"];
const AREAS = { cell: "xlsx", row: "xlsx", col: "xlsx", shape: "pptx", slide: "pptx", text: "docx" };
const ID = /^[a-z][a-z0-9-]*(\.[a-z0-9][a-z0-9-]*)+$/;
const PREFIXES = new Set(Object.keys(COMMANDS).map((k) => k.split(".")[0]));
const MODS = ["Alt", "Mod", "Shift"];

const bad = (m, code = "bad_extension") => nitroError(code, "nitro-xml extension API: " + m);
const fmtOf = (el) => el.localName.slice(6);
const isFn = (f) => typeof f === "function";

export function state(el) {
  return (
    el._ext ||
    (el._ext = {
      cmds: new Map(),
      items: new Map(),
      panes: new Map(),
      hide: new Set(),
      dis: new Set(),
      sel: null,
      open: null,
      adds() {
        return [...this.cmds.values()].filter((c) => !c.off).map((c) => c.entry);
      },
      ctx: (area, extra) => ctxItems(el, area, extra),
    })
  );
}

/** Context handed to every callback. `selection` is the last `nitro-selectionchange` detail, read fresh when asked. */
export function context(el, extra) {
  return { element: el, format: fmtOf(el), readonly: el._readonly !== false, selection: snapshot(el), ...extra };
}

function need(o, k, what, max = 80) {
  const v = o[k];
  if (typeof v !== "string" || !v.trim() || v.length > max) throw bad(`${what}: "${k}" must be a non-empty string of at most ${max} characters`);
  return v;
}
function opt(o, k, what, max) {
  return o[k] === undefined ? undefined : need(o, k, what, max);
}
function def(d, what) {
  if (!d || typeof d !== "object" || Array.isArray(d)) throw bad(`${what}: expected an object`);
  return d;
}
function fns(o, what, ...names) {
  for (const n of names) if (o[n] !== undefined && !isFn(o[n])) throw bad(`${what}: "${n}" must be a function`);
}
function formats(el, o, what) {
  const f = o.formats;
  if (f === undefined) return undefined;
  if (!Array.isArray(f) || !f.length || f.some((x) => !FORMATS.includes(x))) throw bad(`${what}: "formats" must be a non-empty array of ${FORMATS.join(", ")}`);
  return f;
}
const applies = (el, d) => !d.formats || d.formats.includes(fmtOf(el));

/** `Mod+Shift+K` -> canonical form; throws for anything that is not a modifier chord or an F-key. */
function chord(s, what) {
  const m = typeof s === "string" && /^((?:Mod|Alt|Shift)\+)*([A-Za-z0-9]|F(?:[1-9]|1[0-2]))$/.exec(s);
  if (!m) throw bad(`${what}: shortcut "${s}" must look like "Mod+Shift+K" (Mod, Alt, Shift, then one letter, digit or F1-F12)`);
  const parts = s.split("+");
  const key = parts.pop().toUpperCase();
  const mods = MODS.filter((x) => parts.includes(x));
  if (new Set(parts).size !== parts.length) throw bad(`${what}: shortcut "${s}" repeats a modifier`);
  if (!mods.includes("Mod") && !mods.includes("Alt") && !/^F/.test(key)) throw bad(`${what}: shortcut "${s}" needs Mod or Alt (or be an F-key) so it cannot swallow typing`);
  return [...mods, key].join("+");
}
const builtinChords = () => {
  const m = new Map();
  for (const [k, [cmd, f]] of Object.entries(SHORTCUTS)) {
    const p = k.endsWith("++") ? [...k.slice(0, -2).split("+"), "+"] : k.split("+");
    const key = p.pop().toUpperCase();
    m.set([...MODS.filter((x) => p.includes(x)), key].join("+") + "|" + f, cmd);
  }
  return m;
};

async function ui() {
  return import("./ext-ui.js");
}

function taken(el, id, what) {
  const s = state(el);
  if (!ID.test(id)) throw bad(`${what}: id "${id}" must be namespaced like "acme.send-review" (lowercase letters, digits, dashes and at least one dot)`);
  if (COMMANDS[id] || PREFIXES.has(id.split(".")[0])) throw bad(`${what}: id "${id}" uses a built-in namespace ("${id.split(".")[0]}."); pick your own prefix such as "acme."`, "duplicate_id");
  if (s.cmds.has(id) || s.items.has(id) || s.panes.has(id)) throw bad(`${what}: id "${id}" is already registered`, "duplicate_id");
}

function handle(el, id, map, extra) {
  return {
    id,
    dispose() {
      const s = state(el);
      const d = map(s).get(id);
      if (!d) return;
      map(s).delete(id);
      d.dispose && d.dispose();
      sync(el);
    },
    ...extra,
  };
}

export async function registerCommand(el, d) {
  const w = "registerCommand";
  def(d, w);
  const id = need(d, "id", w, 80);
  taken(el, id, w);
  const label = need(d, "label", w);
  const tooltip = opt(d, "tooltip", w, 200);
  fns(d, w, "onClick", "enabled", "pressed");
  const menu = d.menu;
  if (menu !== undefined) {
    if (!Array.isArray(menu) || !menu.length || menu.length > 30) throw bad(`${w}: "menu" must be an array of 1 to 30 items`);
    if (isFn(d.onClick)) throw bad(`${w}: give either "onClick" or "menu", not both`);
    const seen = new Set();
    menu.forEach((m, i) => {
      def(m, `${w} menu[${i}]`);
      need(m, "id", `${w} menu[${i}]`, 80);
      need(m, "label", `${w} menu[${i}]`);
      if (seen.has(m.id)) throw bad(`${w}: menu id "${m.id}" is used twice`, "duplicate_id");
      seen.add(m.id);
      if (!isFn(m.onClick)) throw bad(`${w} menu[${i}]: "onClick" must be a function`);
      fns(m, `${w} menu[${i}]`, "enabled");
    });
  } else if (!isFn(d.onClick)) throw bad(`${w}: "onClick" must be a function (or give a "menu")`);
  if (d.editing !== undefined && typeof d.editing !== "boolean") throw bad(`${w}: "editing" must be a boolean`);
  const tab = opt(d, "tab", w, 40);
  if (tab !== undefined && tab !== "home") throw bad(`${w}: tab "${tab}" does not exist; the element's ribbon has one tab, "home"`, "bad_tab");
  const group = opt(d, "group", w, 40);
  const fm = formats(el, d, w);
  let sc;
  if (d.shortcut !== undefined) {
    sc = chord(d.shortcut, w);
    const f = fmtOf(el)[0];
    const hit = [...builtinChords()].find(([k]) => k.startsWith(sc + "|") && k.split("|")[1].includes(f));
    if (hit) throw bad(`${w}: shortcut "${d.shortcut}" is already the built-in "${hit[1]}"`, "shortcut_conflict");
    for (const c of state(el).cmds.values()) if (c.sc === sc) throw bad(`${w}: shortcut "${d.shortcut}" is already used by "${c.id}"`, "shortcut_conflict");
  }
  const U = await ui();
  const iconNode = d.icon === undefined ? null : U.svgFrom(d.icon, w);
  const c = {
    id, label, tooltip, menu, tab, group, sc, formats: fm, shortcut: d.shortcut,
    editing: d.editing !== false, onClick: d.onClick, enabled: d.enabled, pressed: d.pressed, iconNode, off: !applies(el, { formats: fm }),
  };
  c.entry = { id, label, editing: c.editing, tooltip, tab, group, iconNode, menu: !!menu, shortcut: d.shortcut, ext: true };
  state(el).cmds.set(id, c);
  sync(el);
  return handle(el, id, (s) => s.cmds);
}

export async function registerContextItem(el, d) {
  const w = "registerContextItem";
  def(d, w);
  const id = need(d, "id", w, 80);
  taken(el, id, w);
  const label = need(d, "label", w);
  if (!isFn(d.onClick)) throw bad(`${w}: "onClick" must be a function`);
  fns(d, w, "when", "enabled");
  const fm = formats(el, d, w);
  let area;
  if (d.area !== undefined) {
    area = Array.isArray(d.area) ? d.area : [d.area];
    const unknown = area.filter((a) => !AREAS[a]);
    if (!area.length || unknown.length) throw bad(`${w}: "area" must be one or more of ${Object.keys(AREAS).join(", ")}`);
    if (fm && !area.some((a) => fm.includes(AREAS[a]))) throw bad(`${w}: "area" ${area.join(", ")} never occurs in formats ${fm.join(", ")}`);
  }
  const item = { id, label, formats: fm, area, when: d.when, enabled: d.enabled, onClick: d.onClick, shortcut: undefined };
  state(el).items.set(id, item);
  (await import("./ext-ui.js")).menus(el);
  return handle(el, id, (s) => s.items);
}

export async function registerPane(el, d) {
  const w = "registerPane";
  def(d, w);
  const id = need(d, "id", w, 80);
  taken(el, id, w);
  const title = need(d, "title", w, 60);
  if (!isFn(d.render)) throw bad(`${w}: "render" must be a function (container, context) => void | (() => void)`);
  fns(d, w, "onClose");
  if (d.width !== undefined && !(Number.isInteger(d.width) && d.width >= 200 && d.width <= 640)) throw bad(`${w}: "width" must be an integer from 200 to 640 (CSS px)`);
  const fm = formats(el, d, w);
  const pane = { id, title, render: d.render, onClose: d.onClose, width: d.width || 300, formats: fm };
  const s = state(el);
  s.panes.set(id, pane);
  pane.dispose = () => s.open === id && closePane(el, id);
  return handle(el, id, (x) => x.panes, {
    open: () => openPane(el, id),
    close: () => closePane(el, id),
    toggle: () => (state(el).open === id ? closePane(el, id) : openPane(el, id)),
  });
}

function pane(el, id, w) {
  if (typeof id !== "string") throw bad(`${w}: pane id must be a string`);
  const p = state(el).panes.get(id);
  if (!p) throw bad(`${w}: no pane "${id}" is registered (registered: ${[...state(el).panes.keys()].join(", ") || "none"})`, "unknown_pane");
  if (!applies(el, p)) throw bad(`${w}: pane "${id}" is not available on <${el.localName}>`, "unsupported");
  return p;
}
export async function openPane(el, id) {
  const p = pane(el, id, "openPane");
  if (state(el).open === id) return;
  await (await ui()).showPane(el, p);
}
export async function closePane(el, id) {
  const p = id === undefined ? state(el).panes.get(state(el).open) : pane(el, id, "closePane");
  if (!p || state(el).open !== p.id) return;
  await (await ui()).hidePane(el, p);
}

/** Replace the hidden / disabled built-in command sets. Unknown ids throw. */
export async function configureCommands(el, cfg) {
  def(cfg, "configureCommands");
  const f = fmtOf(el)[0];
  const sets = {};
  for (const k of ["hide", "disable"]) {
    const v = cfg[k] === undefined ? [] : cfg[k];
    if (!Array.isArray(v)) throw bad(`configureCommands: "${k}" must be an array of command ids`);
    for (const id of v) {
      const c = COMMANDS[id];
      if (!c || !c[2].includes(f)) throw bad(`configureCommands: "${id}" is not a built-in command of <${el.localName}>${near(id, f)}`, "unknown_command");
    }
    sets[k] = new Set(v);
  }
  const s = state(el);
  s.hide = sets.hide;
  s.dis = sets.disable;
  sync(el);
}

function near(id, f) {
  const d = (a, b) => {
    let p = Array.from({ length: b.length + 1 }, (_, i) => i);
    for (let i = 1; i <= a.length; i++) {
      const q = [i];
      for (let j = 1; j <= b.length; j++) q[j] = Math.min(p[j] + 1, q[j - 1] + 1, p[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
      p = q;
    }
    return p[b.length];
  };
  const hits = Object.keys(COMMANDS).filter((k) => COMMANDS[k][2].includes(f) && d(String(id), k) <= 3).slice(0, 5);
  return hits.length ? `; did you mean ${hits.join(", ")}?` : "; see docs/COMMANDS.md";
}

function builtin(el, id, w) {
  const c = typeof id === "string" && COMMANDS[id];
  if (!c || !c[2].includes(fmtOf(el)[0])) throw bad(`${w}: unknown command "${id}" for <${el.localName}>${typeof id === "string" ? near(id, fmtOf(el)[0]) : ""}`, "unknown_command");
  return c;
}

const control = (el, id) => el._ch && el._ch.querySelector(cmdSelector(id));

export async function executeCommand(el, id, args) {
  if (!el.document) throw bad("executeCommand: no document is loaded", "no_document");
  const s = state(el);
  const custom = s.cmds.get(id);
  if (custom) {
    if (custom.off) throw bad(`executeCommand: "${id}" is not available on <${el.localName}>`, "unsupported");
    if (custom.menu) throw bad(`executeCommand: "${id}" is a menu; run one of its items through the menu`, "bad_argument");
    if (custom.editing && el._readonly !== false) throw bad(`executeCommand: "${id}" edits, and the element is read-only`, "readonly");
    s.args = args;
    const r = await el.shellAction("cmd", id);
    return { id, ok: !(r && (r.cancelled || r.pe)) };
  }
  const c = builtin(el, id, "executeCommand");
  if (args !== undefined) throw bad(`executeCommand: built-in commands take no arguments (the engine's command tables declare none); got ${JSON.stringify(args)} for "${id}"`, "bad_argument");
  if (s.dis.has(id)) throw bad(`executeCommand: "${id}" is disabled by configureCommands`, "disabled");
  if (c[1] && el._readonly !== false) throw bad(`executeCommand: "${id}" edits, and the element is read-only`, "readonly");
  // Keys, clipboard and pointer events arm and re-check the edit tracker; an API call has none of them, so it does both
  // itself, and the change shows up as `nitro-change` / `nitro-edit` like a typed one.
  if (c[1]) (await import("./dh.js")).armEdit(el);
  const r = await el.shellAction("cmd", id);
  if (c[1]) (await import("./ribbon/dirty.js")).markEdited(el);
  if (r && r.pe) throw nitroError(r.pe.code || "refused", r.pe.message);
  return { id, ok: !(r && r.cancelled) };
}

export async function queryCommandState(el, id) {
  const s = state(el);
  const custom = s.cmds.get(id);
  if (custom) return customState(el, custom);
  const c = builtin(el, id, "queryCommandState");
  const b = control(el, id);
  const ro = c[1] && el._readonly !== false;
  const on = !!b && !ro && !s.dis.has(id) && !b.disabled && b.getAttribute("aria-disabled") !== "true";
  return {
    id,
    available: !!b && !s.hide.has(id),
    enabled: on,
    pressed: !!b && b.getAttribute("aria-pressed") === "true",
    value: b && "value" in b ? b.value : null,
  };
}

function guarded(el, fn, ctx, fallback) {
  try {
    return fn(ctx);
  } catch (e) {
    el._emitError(Object.assign(new Error(`nitro-xml extension callback threw: ${e && e.message}`), { code: "extension_callback", cause: e }));
    return fallback;
  }
}
export function customState(el, c) {
  const ctx = context(el);
  const ro = c.editing && ctx.readonly;
  return {
    id: c.id,
    available: !c.off,
    enabled: !c.off && !ro && !!el.document && (c.enabled ? !!guarded(el, c.enabled, ctx, false) : true),
    pressed: c.pressed ? !!guarded(el, c.pressed, ctx, false) : false,
    value: null,
  };
}

/** A click, shortcut or `executeCommand` on a host command reached the shell: run its handler. Errors become `error` events. */
export async function run(el, id) {
  const c = state(el).cmds.get(id);
  if (!c) return null;
  const a = state(el).args;
  state(el).args = undefined;
  const ctx = context(el, a === undefined ? {} : { args: a });
  try {
    if (c.menu) await (await ui()).openCommandMenu(el, c);
    else await c.onClick(ctx);
    return {};
  } catch (e) {
    el._emitError(Object.assign(e instanceof Error ? e : new Error(String(e)), { code: (e && e.code) || "extension_callback" }));
    return { pe: { code: "extension_callback", message: String(e && e.message) } };
  }
}

/** Context-menu rows for the area being opened (called by ctxmenu.js `openMenu`). */
export function ctxItems(el, area, extra) {
  const out = [];
  const ctx = context(el, { area, ...extra });
  for (const it of state(el).items.values()) {
    if (!applies(el, it) || (it.area && !it.area.includes(area))) continue;
    if (it.when && !guarded(el, it.when, ctx, false)) continue;
    out.push({ id: it.id, label: it.label, disabled: it.enabled ? !guarded(el, it.enabled, ctx, false) : false, run: () => it.onClick(ctx) });
  }
  return out;
}

/** Coarse selection snapshot, read from state the shell already holds (no worker round trip, never dirties). */
export function snapshot(el) {
  const f = fmtOf(el);
  const sr = el.shadowRoot;
  if (!sr || !el.document) return null;
  if (f === "xlsx") {
    const refs = el._nxGridSel && el._nxGridSel.getRangeRefs ? el._nxGridSel.getRangeRefs() : [];
    const sheet = (el.document._position && el.document._position.sheet) || 0;
    return { format: f, collapsed: refs.length === 1 && !refs[0].includes(":"), text: "", range: refs[0] || null, ranges: refs, sheetIndex: sheet };
  }
  if (f === "docx") {
    const s = el._nxSel;
    const bar = sr.querySelector(".nxc");
    return { format: f, collapsed: !s, text: s ? s.text : "", caret: bar ? [Math.round(bar.offsetLeft), Math.round(bar.offsetTop)] : null };
  }
  const shapes = sr.querySelectorAll(".pptx-sel").length;
  const t = el._nxPptxSel;
  return { format: f, collapsed: !(t && t.text), text: (t && t.text) || "", shapeCount: shapes };
}

function selectionWatcher(el) {
  const s = state(el);
  let last = JSON.stringify(snapshot(el));
  let t = 0;
  const check = () => {
    t = 0;
    const snap = snapshot(el);
    const sig = JSON.stringify(snap);
    if (!snap || sig === last) return;
    last = sig;
    s.sel = snap;
    el.dispatchEvent(new CustomEvent("nitro-selectionchange", { detail: snap, bubbles: true, composed: true }));
    refresh(el);
  };
  // A trailing debounce: typing keeps resetting it, so nothing runs mid-burst.
  const poke = () => {
    clearTimeout(t);
    t = setTimeout(check, 120);
  };
  const ac = new AbortController();
  for (const ev of ["pointerup", "keyup", "nitro-edit"]) el.addEventListener(ev, poke, { signal: ac.signal });
  return () => {
    clearTimeout(t);
    ac.abort();
  };
}

function shortcuts(el) {
  const mac = /mac|iphone|ipad|ipod/i.test((navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "");
  const ac = new AbortController();
  el.addEventListener(
    "keydown",
    (e) => {
      const cmds = [...state(el).cmds.values()].filter((c) => c.sc && !c.off);
      if (!cmds.length) return;
      const mod = mac ? e.metaKey : e.ctrlKey;
      if (mac ? e.ctrlKey : e.metaKey) return;
      const key = /^F\d+$/.test(e.key) ? e.key.toUpperCase() : (/^Key([A-Z])$/.test(e.code) ? e.code[3] : /^Digit(\d)$/.test(e.code) ? e.code[5] : e.key).toUpperCase();
      const got = [e.altKey && "Alt", mod && "Mod", e.shiftKey && "Shift", key].filter(Boolean).join("+");
      const c = cmds.find((x) => x.sc === got);
      if (!c) return;
      e.preventDefault();
      e.stopPropagation();
      if (customState(el, c).enabled) el.shellAction("cmd", c.id).catch((err) => el._emitError(err));
    },
    { capture: true, signal: ac.signal },
  );
  return () => ac.abort();
}

let pending = new WeakSet();
/** Push the ribbon state (enabled / pressed callbacks) into the controls, once per frame. */
export function refresh(el) {
  if (pending.has(el) || !el._ext) return;
  pending.add(el);
  requestAnimationFrame(() => {
    pending.delete(el);
    if (el.isConnected) ui().then((u) => u.paint(el)).catch((e) => el._emitError(e));
  });
}
/** Registration, hide or disable changed: re-render the host controls everywhere. */
export function sync(el) {
  if (el._ribbonSync) el._ribbonSync();
  if (el._emb || el._officeFrame) import("./embedded/index.js").then((m) => m.syncEmbeddedRibbon(el)).catch((e) => el._emitError(e));
  refresh(el);
}

export async function attach(el) {
  const s = state(el);
  s.off && s.off();
  const a = selectionWatcher(el);
  const b = shortcuts(el);
  const c = new AbortController();
  for (const ev of ["nitro-change", "nitro-mode", "nitro-commandexecuted"]) el.addEventListener(ev, () => refresh(el), { signal: c.signal });
  s.off = () => {
    a();
    b();
    c.abort();
    s.off = null;
  };
  s.sel = snapshot(el);
  if (s.cmds.size || s.hide.size || s.dis.size) sync(el);
}
