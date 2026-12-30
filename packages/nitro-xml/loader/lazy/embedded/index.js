// SPDX-License-Identifier: MIT
// Embedded-mode toolbar (PowerPoint-Home look). Loaded by dynamic import() only when
// mode="embedded"; excluded from the first-load budget with the rest of loader/lazy/.
// Calls only the existing host.shellAction(op, arg); enabled/pressed state is mirrored
// from the (hidden) Rust chrome, which stays the single source of truth.
import { ICONS } from "../ribbon/icons.js";
import { MANIFEST } from "./manifest.js";
import { cmdReader, hasRibbon } from "../cmd-state.js";
import { CSS } from "./style.js";

const svg = (i) => `<svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">${ICONS[i] || ""}</svg>`;
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => "&#" + c.charCodeAt(0) + ";");

/**
 * Apply the host's `mode` attribute: mount the embedded toolbar, mount the view bar (lazy/view/), or remove
 * whichever is active. Whatever is mounted registers itself as `host._emb` with a `k` (its mode) and `destroy()`.
 */
export async function setMode(host, mode) {
  if (typeof mode === "boolean") mode = mode ? "embedded" : "full";
  // Another mode puts its own bar on the element: the Office frame of `mode="full"` comes down first.
  if (mode !== "full" && host._officeFrame) host._officeFrame.destroy();
  let cur = host._emb;
  if (cur && cur.k !== mode) cur.destroy();
  if (mode === "view") return import("../view/index.js").then((m) => m.setView(host)).catch((e) => host._emitError(e));
  cur = host._emb;
  const on = mode === "embedded";
  if (!on) return;
  if (cur) return;
  const spec = MANIFEST[host.localName.replace("nitro-", "")];
  if (!spec || !host._ch) return;
  host._emb = build(host, spec);
  // Sync any ribbon.hide / ribbon.add set before mount.
  if (host._ribbonCfg || host._ext) host._emb.syncRibbon(host);
}

/** Called by ribbon setter to sync hide/add on the live embedded toolbar, or on the Office frame of `mode="full"`. */
export function syncEmbeddedRibbon(host) {
  if (host._emb) host._emb.syncRibbon(host);
  if (host._officeFrame) host._officeFrame.syncCommands();
}

/** Back-compat alias for syncEmbeddedRibbon. */
export function addEmbeddedHostBtns(host) {
  syncEmbeddedRibbon(host);
}

function build(host, spec) {
  const root = host.shadowRoot;
  const chrome = host._ch;
  const style = document.createElement("style");
  style.textContent = CSS;
  const bar = document.createElement("div");
  bar.className = "nx";
  bar.setAttribute("role", "toolbar");
  bar.setAttribute("aria-label", spec.label);
  bar.setAttribute("part", "embedded-toolbar");
  bar.dataset.fmt = host.localName.slice(6);
  const btns = [];
  const reads = [];
  let html = "";
  spec.groups.forEach((g, gi) => {
    html += `<div class="nx-g" role="group" aria-label="${esc(g.id)}" part="embedded-group" data-g="${gi}"><div class="nx-row">`;
    for (const it of g.items) {
      if (it.r) html += `<span class="nx-r" data-r="${it.r}" role="status"></span>`;
      else {
        const tg = it.p ? ' aria-pressed="false"' : it.pick ? ' aria-haspopup="menu" aria-expanded="false"' : "";
        html += `<button type="button" class="nx-b" part="embedded-button" tabindex="-1" aria-label="${esc((it.t || it.l).replace(/ \(.*/, ""))}" title="${esc(it.t || it.l)}" data-i="${btns.length}"${tg}>${svg(it.i)}<span class="nx-l" aria-hidden="true">${esc(it.l)}</span></button>`;
        btns.push(it);
      }
    }
    html += `</div><span class="nx-cap" aria-hidden="true">${esc(g.id)}</span></div>`;
  });
  html += `<div class="nx-more" hidden><button type="button" class="nx-b nx-mb" part="embedded-button" tabindex="-1" aria-label="More" title="More" aria-haspopup="true" aria-expanded="false">${svg("more")}<span class="nx-l" aria-hidden="true">More</span></button><div class="nx-pop" role="group" aria-label="More tools" hidden></div></div>`;
  bar.innerHTML = html;
  root.insertBefore(style, chrome);
  root.insertBefore(bar, chrome);
  host.setAttribute("data-nx", bar.dataset.fmt);

  const els = [...bar.querySelectorAll(".nx-b:not(.nx-mb)")];
  const groups = [...bar.querySelectorAll(".nx-g")];
  const viewGrp = groups[groups.length - 1] || null;
  let hostGrp = null;
  const more = bar.querySelector(".nx-more");
  const mb = bar.querySelector(".nx-mb");
  const pop = bar.querySelector(".nx-pop");
  const q = (s) => chrome.querySelector(s);

  const tabs = () => [...chrome.querySelectorAll(".t button")];
  // The engine renders no ribbon under this toolbar: it sends the command state `cmdReader` reads (the first
  // `ui` call below tells it), so a chrome change costs this toolbar one pass over its own buttons.
  host._frameChrome || (host._d && host.shellAction("ui", "f").catch((e) => host._emitError(e)));

  function sync(forceLayout) {
    const rd = cmdReader(chrome);
    const tb = tabs();
    const at = tb.findIndex((b) => b.getAttribute("aria-current") === "true");
    const dlg = host.shadowRoot && host.shadowRoot.querySelector(".nx-fr");
    const findOpen = (!!q(".f") && !q(".f").hidden) || (!!dlg && !dlg.hidden);
    const hide = host._rbHide && host._rbHide();
    btns.forEach((it, k) => {
      const el = els[k];
      let on = true;
      let dis = false;
      let pressed = null;
      let toggles = !!it.p;
      if (it.c) {
        const m = it.u ? { has: hasRibbon(chrome), dis: false, on: false, pr: false } : rd(it.c);
        on = m.has && !(hide && hide.has(it.c));
        dis = !m.has || m.dis;
        pressed = String(m.on);
        toggles ||= m.pr; // the engine says which commands are on/off ones, such as Bold or a style
      } else if (it.v) {
        // Shell Copy only while the editor's home.copy is absent (read-only chrome).
        on = !rd("home.copy").has;
      } else if (it.n) {
        on = tb.length > 1; // a single page/slide has nothing to step through
        const to = at + it.n;
        dis = at < 0 || to < 0 || to >= tb.length;
      } else if (it.x) pressed = String(findOpen);
      el.hidden = !on;
      el.disabled = dis;
      if (toggles || el.hasAttribute("aria-pressed")) el.setAttribute("aria-pressed", pressed === "true" ? "true" : "false");
    });
    if (hostGrp) {
      for (const b of hostGrp.querySelectorAll("[data-hcmd]")) {
        b.disabled = host._readonly !== false && b.dataset.editing !== "0";
      }
      if (host._ext && host._ext.cmds.size) import("../ext.js").then((m) => m.refresh(host));
      hostGrp.hidden = !hostGrp.querySelector(".nx-b:not([hidden])");
    }
    for (const r of bar.querySelectorAll(".nx-r")) {
      r.textContent =
        r.dataset.r === "zoom"
          ? (q(".z") || {}).textContent || ""
          : tb.length > 1 ? `${at + 1} / ${tb.length}` : "";
      r.hidden = !r.textContent;
    }
    for (const g of groups) g.hidden = !g.querySelector(".nx-b:not([hidden]), .nx-r:not([hidden])");
    fit(forceLayout);
    rove();
  }

  // ---- responsive: labels, then groups into the overflow menu ----
  const over = () => bar.scrollWidth > bar.clientWidth + 1;
  let sig = "";
  function layout() {
    pop.hidden = true;
    mb.setAttribute("aria-expanded", "false");
    more.hidden = true;
    const all = hostGrp ? [...groups, hostGrp] : groups;
    for (const g of all) bar.insertBefore(g, more);
    if (!bar.clientWidth) return;
    for (const s of ["wide", "compact"]) {
      bar.dataset.size = s;
      if (!over()) return;
    }
    more.hidden = false;
    // Spill built-in middle groups first (right-to-left), keeping File (first), View,
    // and host-added Actions visible in the toolbar as long as possible.
    const live = all.filter((g) => !g.hidden);
    const middle = live.filter((g) => g !== live[0] && g !== viewGrp && g !== hostGrp).reverse();
    const tail = [
      ...(viewGrp && !viewGrp.hidden ? [viewGrp] : []),
      ...(hostGrp && !hostGrp.hidden ? [hostGrp] : []),
    ];
    const order = [...middle, ...tail];
    const moved = new Set();
    for (const g of order) {
      if (!over() || g === live[0]) break;
      moved.add(g);
      pop.append(g);
    }
    pop.append(...live.filter((g) => moved.has(g)));
  }
  function fit(force) {
    const hCount = hostGrp ? hostGrp.querySelectorAll("[data-hcmd]").length : 0;
    const s = [
      bar.clientWidth,
      ...groups.map((g) => +g.hidden),
      hCount,
      ...[...bar.querySelectorAll(".nx-r")].map((r) => r.textContent),
    ].join();
    if (!force && s === sig) return;
    sig = s;
    const a = root.activeElement;
    layout();
    // Only restore focus if layout() moved the element out of the toolbar, losing focus.
    if (a && a !== root.activeElement && a.isConnected && a.offsetParent) a.focus();
  }

  // ---- roving tabindex ----
  const items = () => [...bar.querySelectorAll(".nx-b")].filter((b) => !b.hidden && !b.disabled && b.offsetParent !== null);
  let cur = null;
  function rove(to) {
    const list = items();
    cur = to || (list.includes(cur) ? cur : list[0]);
    for (const b of bar.querySelectorAll(".nx-b")) b.tabIndex = b === cur ? 0 : -1;
  }
  bar.addEventListener("focusin", (e) => e.target.classList.contains("nx-b") && rove(e.target));
  function closePop(focus) {
    if (pop.hidden) return;
    pop.hidden = true;
    mb.setAttribute("aria-expanded", "false");
    focus && mb.focus();
  }
  bar.addEventListener("keydown", (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === "Escape") {
      if (!pop.hidden) {
        e.stopPropagation();
        closePop(true);
      }
      return;
    }
    // Keep arrows/Enter/Space out of the document's page-nav and editor key handlers.
    e.stopPropagation();
    const list = items();
    const i = list.indexOf(root.activeElement);
    const go = { ArrowRight: i + 1, ArrowDown: i + 1, ArrowLeft: i - 1, ArrowUp: i - 1, Home: 0, End: list.length - 1 }[e.key];
    if (go === undefined || i < 0) return;
    e.preventDefault();
    const t = list[(go + list.length) % list.length];
    rove(t);
    t.focus();
  });
  bar.addEventListener("keyup", (e) => e.stopPropagation());

  // Mouse presses must not steal focus from the document surface.
  bar.addEventListener("pointerdown", (e) => e.target.closest(".nx-b") && e.preventDefault());
  let colors = null;
  bar.addEventListener("click", (e) => {
    const b = e.target.closest(".nx-b");
    if (!b || b.disabled) return;
    if (b === mb) {
      const open = pop.hidden;
      pop.hidden = !open;
      mb.setAttribute("aria-expanded", String(open));
      mb.focus();
      return;
    }
    if (b.dataset.hcmd) {
      if (!pop.hidden) closePop(false);
      host.shellAction("cmd", b.dataset.hcmd).catch((e) => host._emitError(e));
      return;
    }
    const it = btns[b.dataset.i];
    if (!it) return;
    if (it.pick) {
      // The More menu stays open behind the colours of a button that is in it, so the colours have a place to hang from.
      colors ||= import("./colors.js").then((m) => m.attachColors(host, bar, () => (closePop(false), sync())));
      return void colors.then((c) => c.press(b, { sp: "arrow", pick: it.pick })).catch((err) => ((colors = null), host._emitError(err)));
    }
    if (!pop.hidden) closePop(false);
    (it.c ? host.shellAction("cmd", it.c) : host.shellAction(it.x && b.getAttribute("aria-pressed") === "true" ? it.x : it.o, it.a || "")).catch((e) => host._emitError(e));
  });
  const outside = (e) => !e.composedPath().some((n) => n === more || (n.classList && n.classList.contains("cpm"))) && closePop(false);
  document.addEventListener("pointerdown", outside);

  function applyHostBtns(addList) {
    if (!addList || !addList.length) {
      if (hostGrp) {
        hostGrp.remove();
        hostGrp = null;
      }
      return;
    }
    if (!hostGrp) {
      hostGrp = document.createElement("div");
      hostGrp.className = "nx-g";
      hostGrp.setAttribute("role", "group");
      hostGrp.setAttribute("aria-label", "Actions");
      hostGrp.dataset.hostGrp = "";
      hostGrp.innerHTML = `<div class="nx-row"></div><span class="nx-cap" aria-hidden="true">Actions</span>`;
      bar.insertBefore(hostGrp, more);
    }
    const row = hostGrp.querySelector(".nx-row");
    row.replaceChildren();
    const seen = new Set();
    for (const cmd of addList) {
      const id = String(cmd.id);
      if (seen.has(id)) continue;
      seen.add(id);
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "nx-b";
      btn.setAttribute("part", "embedded-button");
      btn.tabIndex = -1;
      btn.setAttribute("aria-label", String(cmd.label));
      btn.setAttribute("title", String(cmd.tooltip || cmd.label));
      btn.dataset.hcmd = id;
      btn.dataset.editing = cmd.editing === false ? "0" : "1";
      if (cmd.iconNode) btn.appendChild(cmd.iconNode.cloneNode(true));
      else if (cmd.icon) {
        const svgEl = document.createElementNS("http://www.w3.org/2000/svg", "svg");
        svgEl.setAttribute("viewBox", "0 0 24 24");
        svgEl.setAttribute("aria-hidden", "true");
        const p = document.createElementNS("http://www.w3.org/2000/svg", "path");
        p.setAttribute("d", String(cmd.icon));
        svgEl.appendChild(p);
        btn.appendChild(svgEl);
      }
      const span = document.createElement("span");
      span.className = "nx-l";
      span.setAttribute("aria-hidden", "true");
      span.textContent = String(cmd.label);
      btn.appendChild(span);
      if (host._readonly !== false && cmd.editing !== false) btn.disabled = true;
      row.appendChild(btn);
    }
    hostGrp.hidden = !hostGrp.querySelector(".nx-b:not([hidden])");
  }

  // The Rust chrome is re-rendered with innerHTML on a ribbon, tab, find or overlay change: re-sync after each swap.
  const onChrome = () => sync();
  host.addEventListener("nx-find-dialog", onChrome);
  host.addEventListener("nx-chrome", onChrome);
  const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => fit());
  ro && ro.observe(bar);
  sync();

  return {
    k: "embedded",
    destroy() {
      host.removeEventListener("nx-find-dialog", onChrome);
      host.removeEventListener("nx-chrome", onChrome);
      host._frameChrome || (host._d && host.shellAction("ui", "b").catch((e) => host._emitError(e)));
      ro && ro.disconnect();
      document.removeEventListener("pointerdown", outside);
      colors && colors.then((c) => c.destroy(), () => {}); // a failed load was reported where it was pressed
      bar.remove();
      style.remove();
      host.removeAttribute("data-nx");
      host._emb = null;
    },
    syncRibbon() {
      applyHostBtns(host._rbAdds ? host._rbAdds() : null);
      sync(true);
    },
    addHostBtns(addList) {
      applyHostBtns(addList);
      sync(true);
    },
  };
}
