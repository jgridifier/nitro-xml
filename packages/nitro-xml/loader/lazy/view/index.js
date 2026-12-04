// SPDX-License-Identifier: MIT
// mode="view": one calm bar (file name, position and navigation, zoom, find, overflow) for hosts that only
// need people to read a document. Loaded by dynamic import() when mode="view"; never part of the eager budget.
// Everything it does goes through the existing host.shellAction(op, arg); no Rust, no editing UI. The Rust
// chrome stays mounted but hidden (see `:host([mode=view]) .chrome` in element.js), so state still flows
// through it: sheet/slide tabs are read from the hidden `.t` strip and the zoom readout from `.z`.
import { svg } from "./icons.js";
import { EventKind } from "../../events.js";
import { ensureStyle } from "./style.js";

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => "&#" + c.charCodeAt(0) + ";");
const LETTER = [816, 1056]; // docx page box (CSS px) assumed until the first paint reports the real one
const ACTIONS = {
  download: ["download", "Download"],
  print: ["print", "Print"],
  edit: ["edit", "Open in editor"],
};

/** Mount (on=true) or remove (on=false) the view bar on a shell host element. */
export function setView(host, on) {
  const cur = host._vw;
  if (!on) return cur && cur.destroy();
  if (cur || !host._ch || !host.shadowRoot) return;
  host._vw = build(host);
}

/** `view-actions` -> the overflow items this build can run. Print has no path in the loader yet, so it is omitted. */
export function parseActions(v) {
  const want = (v == null ? "download,print" : v).split(",").map((s) => s.trim().toLowerCase());
  return want.filter((a, i) => a !== "print" && ACTIONS[a] && want.indexOf(a) === i);
}

function build(host) {
  const fmt = host.localName.slice(6);
  const root = host.shadowRoot;
  const chrome = host._ch;
  ensureStyle(root);
  host.setAttribute("data-nx-view", fmt);

  const bar = document.createElement("div");
  bar.className = "vw";
  bar.setAttribute("part", "view-bar");
  bar.setAttribute("role", "group");
  bar.setAttribute("aria-label", "Document controls");
  const btn = (a, label, icon, cls = "", extra = "") =>
    `<button type="button" class="vw-b ${cls}" data-a="${a}" aria-label="${label}" title="${label}"${extra}>${icon}</button>`;
  const centre =
    fmt === "pptx"
      ? `${btn("prev", "Previous slide", svg("prev"))}<span class="vw-pos" data-pos></span>${btn("next", "Next slide", svg("next"))}`
      : fmt === "xlsx"
        ? `<div class="vw-seg" role="tablist" aria-label="Sheets"></div><select class="vw-sel" aria-label="Sheet" hidden></select>`
        : `<span class="vw-pos" data-pos></span>`;
  bar.innerHTML =
    `<div class="vw-l">${fmt === "docx" ? btn("outline", "Contents", svg("list") + '<span class="vw-ot">Contents</span>', "vw-ob", ' hidden aria-pressed="false" aria-expanded="false" aria-controls="vw-ol"') : ""}<span class="vw-name" tabindex="0" hidden></span>${fmt === "pptx" ? btn("rail", "Show slide thumbnails", svg("slides"), "vw-rb", ' aria-pressed="false" aria-expanded="false"') : ""}</div>` +
    `<div class="vw-c">${centre}</div>` +
    `<div class="vw-r"><span class="vw-zoom">${btn("zoom-out", "Zoom out", svg("zoomOut"))}<button type="button" class="vw-b vw-fit" data-a="fit" aria-label="Fit" title="Fit">Fit</button>${btn("zoom-in", "Zoom in", svg("zoomIn"))}</span>` +
    `<span class="vw-find"><span class="vw-qw" hidden><input class="vw-q" type="text" role="searchbox" placeholder="Find" aria-label="Find in document" autocomplete="off" spellcheck="false"><span class="vw-fs" role="status" aria-live="polite"></span></span><span class="vw-fn" hidden>${btn("find-prev", "Previous match", svg("chevUp"), "", " disabled")}${btn("find-next", "Next match", svg("chevDown"), "", " disabled")}</span>${btn("find", "Find", svg("find"), "vw-fb", ' aria-expanded="false"')}</span>` +
    `<div class="vw-more"><button type="button" class="vw-b vw-mb" aria-haspopup="menu" aria-expanded="false" aria-label="More actions" title="More actions">${svg("more")}</button><div class="vw-menu" role="menu" aria-label="More actions"></div></div></div>`;
  root.insertBefore(bar, chrome);

  const $ = (s) => bar.querySelector(s);
  const nameEl = $(".vw-name");
  const pos = $("[data-pos]");
  const fitBtn = $(".vw-fit");
  const findBtn = $(".vw-fb");
  const qw = $(".vw-qw");
  const fn = $(".vw-fn");
  const ob = $(".vw-ob");
  const q = $(".vw-q");
  const fs = $(".vw-fs");
  const moreBtn = $(".vw-mb");
  const menu = $(".vw-menu");
  const seg = $(".vw-seg");
  const sel = $(".vw-sel");
  const rb = $(".vw-rb");
  const qc = (s) => chrome.querySelector(s);
  const doc = () => host._d;
  const sa = (op, arg) => host.shellAction(op, arg).catch((e) => host._emitError(e));
  const lab = (el, s) => (el.title = s) && el.setAttribute("aria-label", s);

  // ---- tabs (sheets / slides / pages) mirrored from the hidden Rust chrome ----
  const tabs = () => [...chrome.querySelectorAll(".t button")].map((b) => ({ name: b.textContent, cur: b.getAttribute("aria-current") === "true", g: b.dataset.g }));
  const go = (g) => sa("sheet", String(g));

  // ---- file name, overflow items (attributes may change at any time) ----
  // No `file-name` attribute: the name the document was opened from (src URL's last segment, or the File's name).
  let opened = null; // null until a load starts; then the decoded name ("" when the load had none)
  const dec = (n) => {
    try {
      return decodeURIComponent(n);
    } catch {
      return n; // a stray "%" in a real file name: show it as written
    }
  };
  function autoName() {
    if (opened !== null) return opened;
    const src = host.getAttribute("src");
    return src ? dec(src.split("#")[0].split("?")[0].split("/").pop()) : "";
  }
  /** The name the bar shows and Download uses: the attribute wins; `file-name=""` hides it. */
  const shownName = () => {
    const a = host.getAttribute("file-name");
    return a == null ? autoName() : a;
  };
  function attrs() {
    const n = shownName();
    nameEl.hidden = !n;
    nameEl.textContent = n || "";
    nameEl.title = n || "";
    const acts = parseActions(host.getAttribute("view-actions"));
    menu.innerHTML =
      `<button type="button" role="menuitem" tabindex="-1" class="vw-mz" data-a="zoom-in">${svg("zoomIn")}Zoom in</button>` +
      `<button type="button" role="menuitem" tabindex="-1" class="vw-mz" data-a="zoom-out">${svg("zoomOut")}Zoom out</button>` +
      `<button type="button" role="menuitem" tabindex="-1" class="vw-mz" data-a="fit">Fit</button>` +
      (acts.length ? `<div class="vw-sep vw-mz" role="separator"></div>` : "") +
      acts.map((a) => `<button type="button" role="menuitem" tabindex="-1" data-a="${ACTIONS[a][0]}">${svg(a === "edit" ? "edit" : "download")}${esc(ACTIONS[a][1])}</button>`).join("");
    closeMenu(false);
    sync();
  }

  // ---- docx: page counter from the scroll position; fit-width / fit-page zoom ----
  let pageBox = LETTER;
  let fitMode = "width"; // width | page | manual
  let applied = 0;
  let fitted = false; // the open-time fit ran (or the host pinned a zoom): later zoom changes we did not make are the user's
  const pages = () => [...(host._r ? host._r.querySelectorAll(".dve-print-page") : [])];
  function fitZoom(kind) {
    const dom = host._r;
    const gutter = host._v.clientWidth < 520 ? 12 : 24;
    const cw = Math.min(dom.clientWidth, dom.offsetWidth - 15);
    let z = (cw - 2 * gutter) / pageBox[0];
    if (kind === "page") z = Math.min(z, (host._v.clientHeight - 2 * gutter) / pageBox[1]);
    // Never above 100%: a pane wider than the page just centres it on the desk.
    return Math.max(10, Math.min(100, Math.floor(z * 100)));
  }
  const setZoom = (z) => {
    applied = z;
    return sa("zoom-set", String(z));
  };
  function readPageBox() {
    const p = pages()[0];
    if (!p) return false;
    const b = [parseFloat(p.style.width), parseFloat(p.style.height)];
    if (!(b[0] > 0 && b[1] > 0) || (b[0] === pageBox[0] && b[1] === pageBox[1])) return false;
    pageBox = b;
    return true;
  }
  let raf = 0;
  function updatePage() {
    raf = 0;
    if (fmt !== "docx") return;
    const list = pages();
    const total = Math.max(list.length, tabs().length);
    if (!list.length || total < 2) {
      pos.textContent = "";
      return;
    }
    const top = host._r.getBoundingClientRect().top;
    const line = top + host._r.clientHeight / 3;
    let at = 0;
    list.forEach((p, i) => p.getBoundingClientRect().top <= line && (at = i));
    pos.textContent = `Page ${at + 1} of ${total}`;
  }
  const schedulePage = () => raf || (raf = requestAnimationFrame(updatePage));

  // ---- sync with the Rust chrome ----
  let lastTabs = "";
  function sync() {
    const t = tabs();
    const at = t.findIndex((x) => x.cur);
    if (fmt === "pptx") {
      pos.textContent = t.length > 1 ? `${at + 1} / ${t.length}` : "";
      for (const b of bar.querySelectorAll('[data-a="prev"],[data-a="next"]')) b.hidden = t.length < 2;
      $('[data-a="prev"]').disabled = at <= 0;
      $('[data-a="next"]').disabled = at < 0 || at >= t.length - 1;
      if (rail) for (const b of rail.children) +b.dataset.g === at ? b.setAttribute("aria-current", "true") : b.removeAttribute("aria-current");
    } else if (fmt === "xlsx") {
      const key = JSON.stringify(t);
      if (key !== lastTabs) {
        lastTabs = key;
        seg.innerHTML = t.map((x) => `<button type="button" role="tab" tabindex="${x.cur ? 0 : -1}" aria-selected="${x.cur}" data-g="${esc(x.g)}">${esc(x.name)}</button>`).join("");
        sel.innerHTML = t.map((x) => `<option value="${esc(x.g)}"${x.cur ? " selected" : ""}>${esc(x.name)}</option>`).join("");
        fitTabs();
        schedFoot();
      }
    } else schedulePage();
    const z = parseInt((qc(".z") || {}).textContent, 10);
    if (fmt === "docx") {
      if (fitted && z && z !== applied && fitMode !== "manual") fitMode = "manual";
      lab(fitBtn, fitMode === "width" ? "Fit page" : "Fit width");
    } else lab(fitBtn, "Fit");
    const live = !!doc();
    bar.toggleAttribute("data-err", !live && host._stk === "error");
    for (const b of menu.querySelectorAll('[data-a="download"]')) b.disabled = !live;
  }
  // xlsx: a segmented control while the tabs fit beside the right-hand controls, a native select otherwise.
  function fitTabs() {
    if (fmt !== "xlsx") return;
    seg.hidden = seg.children.length < 2;
    sel.hidden = true;
    if (seg.hidden) return;
    const r = bar.querySelector(".vw-r");
    const room = bar.clientWidth - 2 * r.offsetWidth - 32;
    if (seg.scrollWidth > room) {
      seg.hidden = true;
      sel.hidden = false;
    }
  }

  // ---- zoom / fit ----
  function fit() {
    if (fmt === "docx") {
      fitMode = fitMode === "width" ? "page" : "width";
      return setZoom(fitZoom(fitMode));
    }
    return sa("zoom-set", "100");
  }
  let resizeRaf = 0;
  function onResize() {
    fitTabs();
    outline && outline.layout();
    if (fmt !== "docx" || fitMode === "manual" || !doc() || resizeRaf) return;
    resizeRaf = requestAnimationFrame(() => {
      resizeRaf = 0;
      const z = fitZoom(fitMode);
      if (z !== applied) setZoom(z);
    });
  }
  // Runs inside the element's open, before the first paint, so the page opens already fitted (no shift).
  host._vo = async () => {
    pageBox = LETTER;
    fitted = true;
    // The chrome is hidden, so nothing resizes the surface after the open: tell the engine its real size now.
    const dpr = window.devicePixelRatio || 1;
    const [w, h] = [host._v.clientWidth, host._v.clientHeight];
    host._c.width = Math.max(1, (w * dpr) | 0);
    host._c.height = Math.max(1, (h * dpr) | 0);
    doc().pushEvent({ kind: EventKind.Resize, time_ms: performance.now(), width: w, height: h, dpr });
    if (fmt === "docx") {
      fitMode = host.hasAttribute("zoom") ? "manual" : "width";
      if (fitMode === "width") await setZoom(fitZoom("width"));
    } else if (fmt === "pptx" && host._v.clientWidth < 520) await sa("slide-margin", "12");
  };
  const onReady = () => {
    bar.removeAttribute("data-err");
    if (fmt === "docx") {
      // The real page box (A4, Legal, ...) is only known once pages exist: refit if it differs from Letter.
      const moved = readPageBox();
      if (!fitted) {
        // This chunk landed after the open: fit now (one shift) rather than not at all.
        fitted = true;
        fitMode = host.hasAttribute("zoom") ? "manual" : "width";
        if (fitMode === "width") setZoom(fitZoom("width"));
      } else if (moved && fitMode !== "manual") setZoom(fitZoom(fitMode));
    }
    sync();
  };

  // ---- docx: Contents drawer (lib in ./outline.js) ----
  let outline = null;
  let dead = false;
  if (fmt === "docx") {
    import("./outline.js")
      .then(({ createOutline }) => {
        if (dead) return;
        outline = createOutline(host, { toggle: ob, mount: (el) => root.insertBefore(el, chrome), report: (e) => host._emitError(e) });
        outline.layout();
        doc() && outline.load();
      })
      .catch((e) => host._emitError(e));
  }

  // ---- find (lib in ./find.js, loaded on first use) ----
  let finder = null;
  let findP = null;
  let debounce = 0;
  const finding = () => !qw.hidden;
  const getFinder = () =>
    (findP ||= import("./find.js").then(({ createFind }) => {
      finder = createFind(host, fmt, {
        sa,
        tabs,
        go,
        changed(text, n) {
          fs.textContent = text;
          for (const b of fn.children) b.disabled = !n;
          qw.toggleAttribute("data-none", !n && !!text);
        },
        selected: () => touch(),
      });
      return finder;
    }));
  function openFind() {
    qw.hidden = false;
    fn.hidden = false;
    bar.setAttribute("data-find", "");
    findBtn.setAttribute("aria-expanded", "true");
    lab(findBtn, "Close find");
    sa("find-open");
    q.focus();
    q.select();
    q.value && runFind(q.value);
  }
  function closeFind(focus) {
    clearTimeout(debounce);
    debounce = 0;
    qw.hidden = true;
    fn.hidden = true;
    bar.removeAttribute("data-find");
    findBtn.setAttribute("aria-expanded", "false");
    lab(findBtn, "Find");
    q.value = "";
    fs.textContent = "";
    finder && finder.clear();
    sa("find-close");
    focus && findBtn.focus();
  }
  const runFind = (v) => getFinder().then((f) => f.run(v)).catch((e) => host._emitError(e));
  const stepFind = (d) => getFinder().then((f) => f.step(d)).catch((e) => host._emitError(e));
  q.addEventListener("input", () => {
    clearTimeout(debounce);
    debounce = setTimeout(() => {
      debounce = 0;
      runFind(q.value);
    }, 120);
  });

  // ---- overflow menu ----
  const items = () => [...menu.querySelectorAll('[role=menuitem]')].filter((b) => !b.disabled && b.offsetParent !== null);
  function openMenu() {
    menu.setAttribute("data-open", "");
    moreBtn.setAttribute("aria-expanded", "true");
    const first = items()[0];
    first && first.focus();
  }
  function closeMenu(focus) {
    menu.removeAttribute("data-open");
    moreBtn.setAttribute("aria-expanded", "false");
    focus && moreBtn.focus();
  }
  async function download() {
    try {
      if (!doc()) return;
      const name = shownName() || autoName() || undefined;
      // A read-only view has no edit session to save: hand back the bytes the file was opened from.
      if (host.readonly) await host._downloadBytes(await doc()._ensureOriginalBytes(), name);
      else await host.download(name);
    } catch (e) {
      host._emitError(e);
    }
  }
  const run = {
    "zoom-in": () => (fitMode = "manual", sa("zoom-in")),
    "zoom-out": () => (fitMode = "manual", sa("zoom-out")),
    fit,
    prev: () => step(-1),
    next: () => step(1),
    download,
    // Open in editor: the host decides what that means. Nothing else happens here.
    edit: () => host.dispatchEvent(new CustomEvent("nitro-request-edit", { bubbles: true, composed: true })),
    rail: () => toggleRail(),
    find: () => (qw.hidden ? openFind() : closeFind(true)),
    "find-prev": () => stepFind(-1),
    "find-next": () => stepFind(1),
    outline: () => outline && outline.toggle(),
  };
  function step(d) {
    const t = tabs();
    const at = t.findIndex((x) => x.cur);
    const to = t[at + d];
    return to && go(to.g);
  }

  bar.addEventListener("click", (e) => {
    const b = e.target.closest("[data-a]");
    if (b && !b.disabled && b.dataset.a in run) {
      if (b.closest(".vw-menu")) closeMenu(true);
      run[b.dataset.a]();
      return;
    }
    if (e.target.closest(".vw-mb")) return menu.hasAttribute("data-open") ? closeMenu(false) : openMenu();
    const tab = e.target.closest(".vw-seg [role=tab]");
    if (tab) go(tab.dataset.g);
  });
  sel && sel.addEventListener("change", () => go(sel.value));
  bar.addEventListener("keydown", (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    // Keep keys typed in the bar out of the document's own handlers (arrows page-navigate, Escape closes find).
    e.stopPropagation();
    if (e.target === q) {
      if (e.key === "Enter") {
        e.preventDefault();
        // Typed and Enter inside the debounce: search now, showing the first match, rather than stepping past it.
        if (debounce) {
          clearTimeout(debounce);
          debounce = 0;
          runFind(q.value);
        } else stepFind(e.shiftKey ? -1 : 1);
      } else if (e.key === "Escape") closeFind(true);
      return;
    }
    if (e.key === "Escape") {
      if (menu.hasAttribute("data-open")) return closeMenu(true);
      if (finding()) return closeFind(true);
      if (outline && outline.close()) return ob.focus();
    }
    if (menu.contains(e.target)) {
      const list = items();
      const i = list.indexOf(root.activeElement);
      const to = { ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: list.length - 1 }[e.key];
      if (to !== undefined) {
        e.preventDefault();
        list[(to + list.length) % list.length].focus();
      } else if (e.key === "Tab") closeMenu(false);
      return;
    }
    if (e.target === moreBtn && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      e.preventDefault();
      openMenu();
    }
    const tab = e.target.closest && e.target.closest(".vw-seg [role=tab]");
    if (tab && (e.key === "ArrowRight" || e.key === "ArrowLeft")) {
      const all = [...seg.children];
      const to = all[(all.indexOf(tab) + (e.key === "ArrowRight" ? 1 : -1) + all.length) % all.length];
      e.preventDefault();
      go(to.dataset.g).then(() => {
        const c = seg.querySelector("[aria-selected=true]");
        c && c.focus();
      });
    }
  });
  bar.addEventListener("keyup", (e) => e.stopPropagation());
  const outside = (e) => {
    const p = e.composedPath();
    if (!p.includes(menu) && !p.includes(moreBtn)) closeMenu(false);
  };
  document.addEventListener("pointerdown", outside);

  // ---- pptx: Home / End, horizontal swipe, thumbnail rail ----
  const keys = (e) => {
    if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey || (e.key !== "Home" && e.key !== "End")) return;
    const t = tabs();
    if (!t.length) return;
    e.preventDefault();
    go(t[e.key === "Home" ? 0 : t.length - 1].g);
  };
  let sx = 0;
  let sy = 0;
  const down = (e) => {
    if (e.pointerType === "touch") [sx, sy] = [e.clientX, e.clientY];
  };
  const up = (e) => {
    if (e.pointerType !== "touch" || !sx) return;
    const dx = e.clientX - sx;
    const dy = e.clientY - sy;
    sx = 0;
    // Only at fit (the desk is not scrollable then), and only a clear horizontal swipe.
    if (Math.abs(dx) > 50 && Math.abs(dx) > 1.5 * Math.abs(dy) && parseInt((qc(".z") || {}).textContent, 10) === 100) step(dx < 0 ? 1 : -1);
  };
  let rail = null;
  let thumbs = null;
  let io = null;
  async function toggleRail() {
    const open = !rail || !rail.hasAttribute("data-open");
    if (open && !rail) await buildRail();
    if (!rail) return;
    rail.toggleAttribute("data-open", open);
    rb.setAttribute("aria-pressed", String(open));
    rb.setAttribute("aria-expanded", String(open));
    lab(rb, open ? "Hide slide thumbnails" : "Show slide thumbnails");
    sync();
    const cur = rail.querySelector("[aria-current=true]");
    open && cur && cur.scrollIntoView({ block: "nearest" });
  }
  async function buildRail() {
    const t = tabs();
    rail = document.createElement("nav");
    rail.className = "vw-rail";
    rail.setAttribute("aria-label", "Slides");
    rail.id = "vw-rail";
    rb.setAttribute("aria-controls", "vw-rail");
    rail.innerHTML = t.map((x, i) => `<button type="button" data-g="${esc(x.g)}" aria-label="Slide ${i + 1}"><span aria-hidden="true">${i + 1}</span><span class="vw-thb"></span></button>`).join("");
    rail.addEventListener("click", (e) => {
      const b = e.target.closest("button");
      b && go(b.dataset.g);
    });
    root.insertBefore(rail, chrome);
    // Real thumbnails come from a hidden second viewer on the same bytes (the demo rail's renderer), one slide at a time.
    try {
      const { createThumbs } = await import("../ribbon/thumbs.js");
      thumbs = createThumbs();
      thumbs.start(await doc()._ensureOriginalBytes(), shownName() || "deck.pptx");
      io = new IntersectionObserver(
        (hits) => {
          for (const h of hits) {
            if (!h.isIntersecting) continue;
            io.unobserve(h.target);
            const box = h.target.querySelector(".vw-thb");
            thumbs.render(h.target.dataset.g).then((r) => box.isConnected && r && thumbs.mount(box, r));
          }
        },
        { root: rail, rootMargin: "160px 0px" },
      );
      for (const b of rail.children) io.observe(b);
    } catch (e) {
      host._emitError(e);
    }
  }
  function dropRail() {
    io && io.disconnect();
    thumbs && thumbs.stop();
    rail && rail.remove();
    io = thumbs = rail = null;
    if (rb) {
      rb.setAttribute("aria-pressed", "false");
      rb.setAttribute("aria-expanded", "false");
    }
  }

  // ---- xlsx: selected cell footer ----
  let foot = null;
  let touched = false;
  let footTimer = 0;
  let footKey = "";
  function schedFoot() {
    if (fmt !== "xlsx" || !touched) return;
    clearTimeout(footTimer);
    footTimer = setTimeout(updateFoot, 60);
  }
  async function updateFoot() {
    const d = doc();
    if (!d) return;
    try {
      const ref = ((await d.shellAction("ui")).ui || {}).selection || "";
      const sheet = (tabs().find((x) => x.cur) || { g: 0 }).g | 0;
      const key = `${sheet}\0${ref}`;
      if (key === footKey) return;
      footKey = key;
      if (!ref) {
        foot.hidden = true;
        return;
      }
      let text = "";
      if (!ref.includes(":")) {
        const msg = await d._request("cell-text", () => d._worker.postMessage({ type: "cell-text", sheet, range: ref }));
        text = (msg && msg.result) || "";
      }
      if (key !== footKey) return;
      foot.textContent = text ? `${ref} · ${text}` : ref;
      foot.hidden = false;
    } catch (e) {
      host._emitError(e);
    }
  }
  const touch = () => {
    touched = true;
    schedFoot();
  };
  if (fmt === "xlsx") {
    foot = document.createElement("div");
    foot.className = "vw-foot";
    foot.setAttribute("part", "view-footer");
    foot.setAttribute("role", "status");
    foot.hidden = true;
    root.append(foot);
    host._v.addEventListener("pointerup", touch);
    host._v.addEventListener("keyup", touch);
  }
  if (fmt === "pptx") {
    host.addEventListener("keydown", keys);
    host._v.addEventListener("pointerdown", down);
    host._v.addEventListener("pointerup", up);
  }
  if (fmt === "docx") host._r.addEventListener("scroll", schedulePage, { passive: true });

  const mo = new MutationObserver(sync);
  mo.observe(chrome, { childList: true });
  // docx: the pages are (re)built after every layout pass; recount them.
  const po = fmt === "docx" ? new MutationObserver(schedulePage) : null;
  po && po.observe(host._r, { childList: true, subtree: true });
  const ao = new MutationObserver(attrs);
  ao.observe(host, { attributes: true, attributeFilter: ["file-name", "view-actions"] });
  const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(onResize);
  ro && ro.observe(bar);
  ro && ro.observe(host._v);
  const lo = (e) => {
    opened = dec(((e && e.detail && e.detail.name) || "").toString());
    attrs();
    finding() && closeFind(false);
    outline && outline.reset();
    fitted = false;
    dropRail();
    footKey = "";
    foot && (foot.hidden = true);
    touched = false;
  };
  host.addEventListener("nitro-ready", onReady);
  host.addEventListener("nitro-loadstart", lo);
  const loaded = () => outline && outline.load();
  host.addEventListener("nitro-load", loaded);
  host.addEventListener("nitro-error", sync);
  attrs();
  doc() && onReady();

  return {
    destroy() {
      mo.disconnect();
      po && po.disconnect();
      ao.disconnect();
      ro && ro.disconnect();
      document.removeEventListener("pointerdown", outside);
      host.removeEventListener("nitro-ready", onReady);
      host.removeEventListener("nitro-loadstart", lo);
      host.removeEventListener("nitro-load", loaded);
      dead = true;
      outline && outline.destroy();
      clearTimeout(debounce);
      finder && finder.clear();
      host.removeEventListener("nitro-error", sync);
      host.removeEventListener("keydown", keys);
      host._v.removeEventListener("pointerdown", down);
      host._v.removeEventListener("pointerup", up);
      host._v.removeEventListener("pointerup", touch);
      host._v.removeEventListener("keyup", touch);
      host._r && host._r.removeEventListener("scroll", schedulePage);
      dropRail();
      foot && foot.remove();
      bar.remove();
      root.querySelector("style[data-nx-view]")?.remove();
      host.removeAttribute("data-nx-view");
      host._vo = null;
      host._vw = null;
    },
  };
}
