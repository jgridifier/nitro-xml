// SPDX-License-Identifier: MIT
/**
 * Typing in headers and footers on the page: a double-click in the top or bottom margin opens what is there, the text behind
 * is dimmed, and a double-click in the text, Escape or Close Header and Footer goes back to it, as in Word.
 *
 * The engine holds which one is open and paints it with block ids the caret knows (`docx-story`); this draws the line
 * between header and text and its name, and says where the caret may go.
 */

const STYLE =
  ".nxst{position:absolute;z-index:4;display:none;pointer-events:none;border-top:1px dashed var(--nx-canvas-select,#0f6cbd)}" +
  ".nxst b{position:absolute;left:12px;padding:1px 8px;font:12px/16px var(--nx-font,'Segoe UI',system-ui,sans-serif);color:var(--nx-canvas-select,#0f6cbd);background:var(--nx-canvas-handle-fill,#fff);border:1px solid var(--nx-canvas-select,#0f6cbd)}" +
  ".nxst[data-part=header] b{top:0;border-top:0;border-radius:0 0 3px 3px}.nxst[data-part=footer] b{bottom:1px;border-bottom:0;border-radius:3px 3px 0 0}" +
  ".dom[data-story] .dve-print-page>:not(.dve-print-chrome){opacity:.45}" +
  "@media print{.nxst{display:none!important}.dom[data-story] .dve-print-page>*{opacity:1!important}}";

/** The name Word gives the header or footer of a page. */
export function storyName(s) {
  const part = s.part === "footer" ? "Footer" : "Header";
  const kind = s.slot === "first" ? "First Page " : s.slot === "even" ? "Even Page " : s.oddEven ? "Odd Page " : "";
  return kind + part + (s.sections > 1 ? ` - Section ${s.section}` : "");
}

/**
 * @param {any} el the nitro-docx element
 * @param {{ v: HTMLElement, dom: HTMLElement, caretTo: (k: any) => void, caretAt: (x: number, y: number) => void, signal: AbortSignal }} o
 */
export function attachStory(el, o) {
  const { v, dom } = o;
  const st = document.createElement("style");
  st.textContent = STYLE;
  el.shadowRoot.appendChild(st);
  const line = document.createElement("div");
  line.className = "nxst";
  line.dataset.testid = "docx-story-edge";
  const name = document.createElement("b");
  line.appendChild(name);
  v.appendChild(line);
  o.signal.addEventListener("abort", () => (line.remove(), st.remove()));

  /** What is open, as the engine reports it on the chrome (`data-wstory`), or null. */
  let now = null;
  const fail = (e) => el._emitError && el._emitError(e);
  const pages = () => dom.querySelectorAll(".dve-print-page");
  const read = () => {
    const mark = el._ch && el._ch.querySelector("[data-wstory]");
    const state = mark ? JSON.parse(mark.dataset.wstory) : {};
    if (state.part) state.oddEven = mark.dataset.whodd === "1";
    return state.part ? state : null;
  };

  const place = () => {
    const page = now && pages()[now.page];
    const r = page && page.getBoundingClientRect();
    if (!r || !r.height) return void (line.style.display = "none");
    const b = v.getBoundingClientRect();
    const d = dom.getBoundingClientRect();
    const y = r.top + r.height * now.edge;
    if (y < d.top || y > d.bottom) return void (line.style.display = "none");
    line.style.cssText = `display:block;left:${r.left - b.left}px;top:${y - b.top}px;width:${r.width}px`;
  };

  /** Follow the engine: after a command, an undo or a page setup another header can be open, or none. */
  const sync = () => {
    const was = now && now.part;
    now = el.readonly ? null : read();
    dom.toggleAttribute("data-story", !!now);
    if (now) {
      line.dataset.part = now.part;
      name.textContent = storyName(now);
    }
    place();
    const part = (now && now.part) || "";
    if ((was || "") !== part) el.dispatchEvent(new CustomEvent("nitro-story-context", { detail: { part } }));
  };

  /** The page under a point and how far down it is, in CSS pixels at 100%. */
  const point = (x, y) => {
    const all = pages();
    for (let i = 0; i < all.length; i++) {
      const r = all[i].getBoundingClientRect();
      if (y < r.top || y > r.bottom) continue;
      if (x < r.left || x > r.right) return null;
      const zoom = r.width / (parseFloat(all[i].style.width) || r.width);
      return { page: i, y: (y - r.top) / zoom, down: (y - r.top) / r.height };
    }
    return null;
  };

  /** Open what `arg` names (`docx-story`). Whether something is open now. */
  const open = async (arg) => {
    const r = await el.shellAction("docx-story", arg);
    return !!(r && r.k) && !!now;
  };
  const close = () => el.shellAction("docx-story", "").catch(fail);

  // The engine's state comes with the chrome, after a key as after a command.
  const chrome = new MutationObserver(sync);
  if (el._ch) chrome.observe(el._ch, { childList: true, subtree: true, attributes: true, attributeFilter: ["data-wstory", "data-whodd"] });
  o.signal.addEventListener("abort", () => chrome.disconnect());

  // Ahead of the page's own keys.
  el.shadowRoot.addEventListener(
    "keydown",
    (e) => {
      if (!now || e.key !== "Escape" || el._nxPicked || e.isComposing || !e.composedPath().includes(v)) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      void close();
    },
    { capture: true, signal: o.signal },
  );
  dom.addEventListener("scroll", place, { passive: true, signal: o.signal });

  return {
    sync,
    place,
    /** The reply of a `docx-story` action: the caret goes where the engine put it. */
    answered(r) {
      sync();
      if (r && r.k) o.caretTo(r.k);
    },
    /** The painted story, where the caret stays while one is open; null when none is. */
    root() {
      const page = now && pages()[now.page];
      return (page && page.querySelector(".dve-story-on")) || null;
    },
    isOpen: () => !!now,
    /**
     * A press on the page (`presses`: 1 or 2). True when it is not the caret's: it opens a header, moves to another, closes
     * the one that is open, or is in the text behind it.
     */
    press(e, presses) {
      const at = point(e.clientX, e.clientY);
      if (!now) {
        // Over a line of the text, a double-click picks a word.
        if (!at || presses !== 2 || overText(e)) return false;
      } else if (at && at.page === now.page && (now.part === "header" ? at.down <= now.edge : at.down >= now.edge)) return false;
      e.preventDefault();
      if (!at) return !!now;
      const { clientX: x, clientY: y } = e;
      void open(`at:${at.page}:${at.y.toFixed(1)}`)
        .then((opened) => {
          if (opened) return o.caretAt(x, y);
          if (presses !== 2) return undefined;
          if (now) return close().then(() => o.caretAt(x, y));
          return o.caretAt(x, y);
        })
        .catch(fail);
      return true;
    },
  };
}

const overText = (e) =>
  e.composedPath().some((n) => n.classList && n.classList.contains("dve-print-line") && n.closest("[data-bid]"));
