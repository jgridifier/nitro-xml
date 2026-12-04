// SPDX-License-Identifier: MIT
// docx "Contents" drawer for mode="view": Title and Heading 1-3 from the engine's `nav-headings` read, a click
// scrolls to the heading, and the section you are in is marked as you scroll. A 240px side panel that pushes
// the page (which re-fits to the narrower pane), or an overlay sheet on a phone (< 560px wide).

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => "&#" + c.charCodeAt(0) + ";");
const PHONE = 560;

/**
 * @param host  the docx shell element
 * @param io    { toggle: the bar's toggle button, mount(el), report(e) }
 */
export function createOutline(host, io) {
  const nav = document.createElement("nav");
  nav.className = "vw-ol";
  nav.id = "vw-ol";
  nav.setAttribute("part", "view-outline");
  nav.setAttribute("aria-label", "Contents");
  io.mount(nav);
  let heads = [];
  let cur = "";
  let raf = 0;
  let seq = 0;
  let pin = ""; // the heading just jumped to, kept current while it sits where the jump put it
  const GAP = 24;

  const open = () => host.hasAttribute("data-vw-ol");
  const block = (id) => host._r && host._r.querySelector(`[data-bid="${CSS.escape(id)}"]`);

  function setOpen(on) {
    host.toggleAttribute("data-vw-ol", on);
    io.toggle.setAttribute("aria-pressed", String(on));
    io.toggle.setAttribute("aria-expanded", String(on));
    layout();
    if (on) {
      mark();
      const a = nav.querySelector("[aria-current=location]");
      a && a.scrollIntoView({ block: "nearest" });
    }
  }
  /** Side panel when there is room, overlay sheet on a phone. */
  function layout() {
    host.toggleAttribute("data-vw-sheet", host.clientWidth < PHONE);
  }

  function render() {
    io.toggle.hidden = !heads.length;
    if (!heads.length && open()) setOpen(false);
    nav.innerHTML = heads
      .map((h) => `<button type="button" class="vw-oi" data-l="${h.level}" data-id="${esc(h.id)}">${esc(h.text.trim() || "Untitled")}</button>`)
      .join("");
    cur = "";
    mark();
  }

  /** Mark the last heading at or above a line near the top of the pane. */
  function mark() {
    raf = 0;
    if (!heads.length || !host._r) return;
    const line = host._r.getBoundingClientRect().top + Math.min(host._r.clientHeight / 3, 96);
    let at = "";
    const pb = pin && block(pin);
    if (pb && Math.abs(pb.getBoundingClientRect().top - host._r.getBoundingClientRect().top - GAP) < 6) at = pin;
    else {
      pin = "";
      for (const h of heads) {
        const b = block(h.id);
        if (b && b.getBoundingClientRect().top <= line) at = h.id;
      }
    }
    if (at === cur) return;
    cur = at;
    for (const b of nav.children) {
      if (b.dataset.id === at) b.setAttribute("aria-current", "location");
      else b.removeAttribute("aria-current");
    }
    const a = nav.querySelector("[aria-current=location]");
    open() && a && a.scrollIntoView({ block: "nearest" });
  }
  const schedule = () => raf || (raf = requestAnimationFrame(mark));

  function jump(id) {
    const b = block(id);
    if (!b) return;
    const r = host._r;
    r.scrollBy({ top: b.getBoundingClientRect().top - r.getBoundingClientRect().top - GAP, behavior: "instant" });
    pin = id;
    mark();
    if (host.hasAttribute("data-vw-sheet")) setOpen(false);
  }

  /** Read the headings (this also completes a document whose body is still opening). */
  async function load() {
    const my = ++seq;
    const d = host.document;
    if (!d) return;
    try {
      d._events.flushNow();
      const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op: "nav-headings", arg: "" }));
      if (my !== seq) return;
      heads = (JSON.parse(msg.result).headings || []).filter((h) => h.level >= 0 && h.level <= 3);
      render();
    } catch (e) {
      io.report(e);
    }
  }

  nav.addEventListener("click", (e) => {
    const b = e.target.closest(".vw-oi");
    b && jump(b.dataset.id);
  });
  host._r && host._r.addEventListener("scroll", schedule, { passive: true });
  // A redraw (zoom, re-fit, late layout) moves the headings: re-mark.
  const mo = new MutationObserver(schedule);
  host._r && mo.observe(host._r, { childList: true });

  return {
    load,
    layout,
    toggle: () => setOpen(!open()),
    close: () => open() && (setOpen(false), true),
    get isOpen() {
      return open();
    },
    reset() {
      seq++;
      heads = [];
      render();
      setOpen(false);
    },
    destroy() {
      seq++;
      mo.disconnect();
      host._r && host._r.removeEventListener("scroll", schedule);
      host.removeAttribute("data-vw-ol");
      host.removeAttribute("data-vw-sheet");
      nav.remove();
    },
  };
}
