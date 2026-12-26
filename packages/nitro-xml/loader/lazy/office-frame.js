// SPDX-License-Identifier: MIT
// `mode="full"`: the element draws the Office frame (title bar, File, tabbed ribbon, panes, status bar) around its own
// document, with no call from the host. Loaded by shell-bind.js for every shell element; the ribbon itself (ribbon/index.js)
// is fetched only for one that wants the frame.
//
// The frame goes inside the element, not around it: the host's layout, its framework and its CSS keep the one node they
// know, the frame can never be larger than that node's box, and the page's CSS cannot reach the ribbon.
//
//   <nitro-xlsx>            the host's element, untouched
//     #shadow-root          the document's nodes, styles and ::part names, as in every mode
//       .nx-frame           fills the element
//         #shadow-root      the frame (`.ox`); its stage shows the document through a <slot>
//         .chrome .v .msg   the document's own nodes, moved here while the frame is up
//
// No frame: any other `mode` (none counts as other: the plain toolbar stays for elements that never asked for full),
// `toolbar="plain"`, and an element that already sits in a frame the host mounted (`mountOffice`).
import { isFixed, markSurface, routeNodes, unrouteNodes } from "./frame-scope.js";

const HOST_CSS = ":host{position:relative}.nx-frame{position:absolute;inset:0;min-width:0;min-height:0}";
const FRAME_CSS = `:host{display:block}*{box-sizing:border-box}
.nx-surf{position:relative;display:flex;flex-direction:column;min-width:0;min-height:0}
@container ox (max-width:820px){.tb .srch,.tb .doc i{display:none}.sb input[type=range]{width:70px}.pane{width:132px}}`;

const css = (text, name) => {
  const st = document.createElement("style");
  st.textContent = text;
  if (name) st.dataset[name] = "";
  return st;
};
const styleOf = (n) => n.localName === "style";

/** Whether the element should be drawing its own frame now. */
export const wantsFrame = (el) =>
  el.isConnected && el.getAttribute("mode") === "full" && el.getAttribute("toolbar") !== "plain" && !el.closest(".ox");

/** Move `nodes` without losing what a move resets: the scroll position and the focus of the document. */
function carry(el, sr, move) {
  const at = el._r ? [el._r.scrollTop, el._r.scrollLeft] : null;
  const had = sr.activeElement;
  move();
  if (at) [el._r.scrollTop, el._r.scrollLeft] = at;
  // Only a document that had the focus gets it back: drawing the frame never takes it (#567).
  if (had && had.isConnected && sr.activeElement !== had) had.focus({ preventScroll: true });
}

/** One element's frame, from the moment it is wanted until it is taken down. */
function createFrame(el) {
  const sr = el.shadowRoot;
  const life = new AbortController();
  const { signal } = life;
  let ui = null;
  let box = null;
  let hostStyle = null;
  let inner = null;
  let office = null;

  const name = () => el.getAttribute("file-name") ?? (el._d && el._d._name) ?? "";
  const editable = () => el._readonly === false;

  const openFile = (file) => {
    if (el.dirty && !confirm("You have unsaved changes. Discard them?")) return;
    // loadFile has reported a failure through the element's error path; _emitError drops the second report.
    el.loadFile(file).catch((e) => el._emitError(e));
  };

  /** Draw the frame (again) for the element's current read-only state. The document stays open and where it is. */
  function draw() {
    if (ui) ui.destroy();
    const surface = document.createElement("div");
    surface.className = "nx-surf";
    surface.append(document.createElement("slot"));
    markSurface(surface, box);
    ui = office.mountOffice({
      container: inner,
      el,
      surface,
      format: el.localName.slice(6),
      mode: "full",
      theme: el.theme || null,
      edit: editable(),
      hosted: true,
      onFile: openFile,
      allow: (id) => el.dispatchEvent(new CustomEvent("nitro-command", { cancelable: true, bubbles: true, composed: true, detail: { id, format: el.localName.slice(6) } })),
    });
    inner.append(css(FRAME_CSS));
    frame.root = ui.root;
    frame.surface = surface;
    // Until a document shows, the status bar and the sheet tabs have nothing to say.
    ui.root.toggleAttribute("data-nofile", true);
    if (el._d && !el._openingPosition) frame.opened();
  }

  function mount() {
    box = document.createElement("div");
    box.className = "nx-frame";
    inner = box.attachShadow({ mode: "open" });
    hostStyle = css(HOST_CSS, "nxFrame");
    carry(el, sr, () => {
      const own = [...sr.childNodes].filter((n) => !styleOf(n) && !isFixed(n));
      sr.append(hostStyle, box);
      box.append(...own);
      routeNodes(sr, box);
      draw();
    });
  }

  const frame = {
    root: null,
    surface: null,
    /** Settles once the frame is up, or has failed (reported) and the plain toolbar is back. */
    ready: null,

    /** The document on screen is a new one: its name, its slides in the rail, a clean state. */
    async opened() {
      const d = el._d;
      const now = ui;
      if (!d || !now) return;
      now.ready();
      now.doc(name(), editable() ? "" : "Read-only");
      now.hostButtons();
      if (el.localName !== "nitro-pptx") return;
      try {
        const bytes = el.dirty ? await d.save() : await d._ensureOriginalBytes();
        if (el._d === d && ui === now && !signal.aborted) now.opened(bytes, d._name);
      } catch (e) {
        // A document replaced while its bytes were on the way is not a failure; the new one asks for its own.
        if (el._d === d && !signal.aborted) el._emitError(e);
      }
    },
    /** `el.ribbon` or a registered command changed. */
    syncCommands() {
      if (ui) ui.hostButtons();
    },
    setTheme(theme) {
      if (frame.root) import("./theme.js").then((m) => frame.root && m.applyTheme(frame.root, theme || null)).catch((e) => el._emitError(e));
    },
    destroy() {
      if (signal.aborted) return;
      life.abort();
      if (el._officeFrame === frame) el._officeFrame = null;
      if (ui) ui.destroy();
      el._frameChrome = false;
      ui = frame.root = frame.surface = null;
      if (!box) return;
      unrouteNodes(sr);
      carry(el, sr, () => {
        sr.append(...box.childNodes);
        box.remove();
        hostStyle.remove();
      });
    },
  };

  const on = (type, fn) => el.addEventListener(type, fn, { signal });
  on("nitro-loadstart", () => ui && ui.root.toggleAttribute("data-nofile", true));
  on("nitro-ready", () => void frame.opened());
  // A live read-only change has finished: the ribbon of an editor is not the ribbon of a viewer.
  on("nitro-mode", () => ui && draw());
  const attrs = new MutationObserver((recs) => {
    if (!ui) return;
    // With a document open, `nitro-mode` says when the change is done.
    if (!el._d && recs.some((r) => r.attributeName === "readonly")) draw();
    if (recs.some((r) => r.attributeName === "file-name")) ui.root.querySelector("[data-doc]").textContent = name() || office.APP_INFO[el.localName.slice(6)].name;
  });
  attrs.observe(el, { attributes: true, attributeFilter: ["readonly", "file-name"] });
  signal.addEventListener("abort", () => attrs.disconnect());

  // The engine renders no ribbon of its own from here on (`_ao` reads this when the document opens).
  el._frameChrome = true;
  frame.ready = import("./ribbon/index.js").then(
    (m) => {
      if (signal.aborted) return;
      office = m;
      mount();
    },
  ).catch((e) => {
    if (signal.aborted) return;
    // The document opens all the same, with the plain toolbar.
    frame.destroy();
    if (el._d) el.shellAction("ui", "b").catch((x) => el._emitError(x));
    el._emitError(e);
  });
  return frame;
}

/** Bring the frame in line with the element's attributes and place. Settles when a frame that is wanted is up. */
export function syncFrame(el) {
  if (!wantsFrame(el)) return void (el._officeFrame && el._officeFrame.destroy());
  el._officeFrame ||= createFrame(el);
  return el._officeFrame.ready;
}

const watched = new WeakSet();
/** Called on every connect (shell-bind.js): draw the frame if it is wanted, and follow `mode` and `toolbar` from now on. */
export function watchFrame(el) {
  if (!watched.has(el) && typeof MutationObserver !== "undefined") {
    watched.add(el);
    new MutationObserver(() => void syncFrame(el)).observe(el, { attributes: true, attributeFilter: ["mode", "toolbar"] });
  }
  return syncFrame(el);
}
