// SPDX-License-Identifier: MIT
// Multi-select on the pptx slide rail, as in PowerPoint: Ctrl+click toggles a slide, Shift+click selects the range from the
// anchor, Shift+Up / Shift+Down extend it from the keyboard, a plain click or a plain arrow goes back to one slide. The main view
// always shows the slide that was last clicked (the caller still runs the `sheet` action for it); the selected set is marked on
// the thumbnails (`data-picked`, `aria-selected`). Delete, Duplicate and Hide Slide, and a drag, act on the whole set through the
// engine's multi-slide commands (`home.delete-slides`, ...), each one undo step; `run` does that and says which slides to show after.
// A set only means something while the deck keeps the slide count it was made for: any other edit (undo, redo, a new slide) drops it.

/** The single-slide command ids that act on the whole set while more than one slide is selected. */
const MULTI = {
  "home.delete-slide": "home.delete-slides",
  "insert.duplicate-slide": "insert.duplicate-slides",
  "home.hide-slide": "home.hide-slides",
  "home.cut-slide": "home.cut-slides",
  "home.copy-slide": "home.copy-slides",
};

/**
 * @param {{ pl: HTMLElement,
 *   run: (command: string, slides: number[], extra: object, show: number, picked: number[]|null) => Promise<void> }} o
 *   `run` applies the engine command, shows slide `show`, and then selects `picked` (null: just the shown slide).
 */
export function attachThumbSelect({ pl, run }) {
  let picked = new Set(); // slide indexes; fewer than two means "just the current slide"
  let anchorSlide = null; // where a Shift range starts
  let endSlide = null; // the moving end of a Shift+arrow range
  let slideCount = 0; // the deck size the set was made for

  const buttons = () => [...pl.children].filter((b) => b.dataset && b.dataset.g !== undefined);
  const currentSlide = () => buttons().findIndex((b) => b.getAttribute("aria-current") === "true");
  const span = (a, b) => {
    const out = new Set();
    for (let i = Math.min(a, b); i <= Math.max(a, b); i++) out.add(i);
    return out;
  };
  const forget = () => {
    picked = new Set();
    endSlide = null;
  };
  const remember = (set) => {
    picked = set;
    slideCount = buttons().length;
  };

  /** Mark the selected thumbnails; a set made for another deck size is dropped first. Call after every rebuild of the rail. */
  function paint() {
    const all = buttons();
    if (picked.size && (all.length !== slideCount || [...picked].some((i) => i >= all.length))) forget();
    all.forEach((b, i) => {
      const on = picked.size > 1 && picked.has(i);
      b.toggleAttribute("data-picked", on);
      if (on) b.setAttribute("aria-selected", "true");
    });
  }

  return {
    paint,
    /** The selected slides, ascending, when there is more than one; otherwise empty (the command acts on the current slide). */
    indices() {
      paint();
      return picked.size > 1 ? [...picked].sort((a, b) => a - b) : [];
    },
    /** Forget the set (undo, redo, a click elsewhere). */
    clear() {
      forget();
      paint();
    },
    /** A click on thumbnail `button`: update the set (the caller shows the slide). */
    click(e, button) {
      const all = buttons();
      const at = all.indexOf(button);
      if (at < 0) return;
      const now = currentSlide();
      if (e.shiftKey) {
        const from = anchorSlide ?? (now >= 0 ? now : at);
        anchorSlide = from;
        endSlide = at;
        remember(span(from, at));
      } else if (e.ctrlKey || e.metaKey) {
        const next = new Set(picked.size ? picked : now >= 0 ? [now] : []);
        if (next.has(at)) next.delete(at);
        else next.add(at);
        anchorSlide = at;
        endSlide = at;
        remember(next);
      } else {
        anchorSlide = at;
        forget();
      }
      paint();
    },
    /** Shift+Up / Shift+Down from slide `now`: extend the range one slide; the slide to show next (null at an end). */
    extend(step) {
      const all = buttons();
      const now = currentSlide();
      const from = anchorSlide ?? now;
      const end = Math.max(0, Math.min(all.length - 1, (endSlide ?? now) + step));
      if (from < 0 || (endSlide ?? now) + step !== end) return null;
      anchorSlide = from;
      endSlide = end;
      remember(span(from, end));
      paint();
      return end;
    },
    /** A plain arrow, Home or End moves to one slide: the set ends. */
    collapse(to) {
      anchorSlide = to;
      forget();
      paint();
    },
    /** True when `button` is part of a set of more than one slide. */
    has(button) {
      return picked.size > 1 && picked.has(buttons().indexOf(button));
    },
    /** Select exactly these slides (after a drag, a duplicate or a move). */
    set(list) {
      anchorSlide = list[0];
      endSlide = list[list.length - 1];
      remember(new Set(list));
      paint();
    },
    /**
     * A single-slide command on the rail while a set is selected: runs the whole-set command and resolves, or returns
     * null when the id is not one of those or no set is selected (the caller runs the single-slide command).
     */
    command(id) {
      const slides = this.indices();
      const multi = MULTI[id];
      if (!multi || !slides.length) return null;
      const first = slides[0];
      if (id === "home.delete-slide" || id === "home.cut-slide") return run(multi, slides, {}, Math.min(first, buttons().length - slides.length - 1), null);
      if (id === "home.copy-slide") return run(multi, slides, {}, currentSlide(), slides);
      if (id === "insert.duplicate-slide") {
        const copies = slides.map((s, j) => s + j + 1);
        return run(multi, slides, {}, copies[0], copies);
      }
      return run(multi, slides, {}, currentSlide(), slides);
    },
  };
}
