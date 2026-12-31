// SPDX-License-Identifier: MIT
// Shape Format > Size: the Height, Width and Rotation boxes. A box shows what the engine reports for the selected
// shapes (`data-pfh`, `data-pfw`, `data-pfr` on the chrome): the value when they all agree, blank when they differ.
// Enter or leaving the box applies what was typed (the engine reads units: `2 in`, `5 cm`, `3"`, `72 pt`), Escape
// puts the selection's value back, the spinner buttons and ArrowUp / ArrowDown step by 0.1 in (1 degree for the
// rotation). A value the engine refuses changes nothing and is reported on the element (`nitro-error`).

/** Inches a spinner press or an arrow key moves a height or width by. */
const STEP_IN = 0.1;

/** Word's Layout > Paragraph boxes: `key` of `home.paragraph=<key>:<points>`; indents are typed in inches, spacing in points. */
const paragraphBox = (key, state, inches) => ({
  word: (d) => (d[state] === "" ? "" : String(Math.round((Number(d[state]) / (inches ? 72 : 1)) * 100) / 100)),
  show: (v) => (inches ? `${v}"` : `${v} pt`),
  step: inches ? 0.1 : 6,
  id: (text) => {
    const [, n, unit] = /^\s*(-?[\d.]+)\s*("|in|cm|mm|pt)?\s*$/.exec(text) || [];
    const per = { '"': 72, in: 72, cm: 72 / 2.54, mm: 72 / 25.4, pt: 1 }[unit || (inches ? "in" : "pt")];
    return `home.paragraph=${key}:${n === undefined ? text : Math.round(Number(n) * per * 20) / 20}`;
  },
});

/** A typed length in inches: `0.5`, `0.5"`, `1.2 cm`. Anything else is left for the engine to refuse. */
const inches = (text) => {
  const [, n, unit] = /^\s*([\d.]+)\s*("|in|cm|mm|pt)?\s*$/.exec(text) || [];
  return n === undefined ? text : Math.round((Number(n) / { '"': 1, in: 1, cm: 2.54, mm: 25.4, pt: 72 }[unit || "in"]) * 1000) / 1000;
};

/** Header & Footer > Position: how far the header or footer stands from the edge of the page. */
const edgeBox = (part, state) => ({
  from: `[data-${state}]`,
  word: (d) => d[state],
  show: (v) => `${v}"`,
  step: 0.1,
  id: (text) => `headerfooter.${part}-distance=${inches(text)}`,
});

const SHOWN = {
  indl: paragraphBox("indent", "ppi", true),
  indr: paragraphBox("right", "ppr", true),
  spb: paragraphBox("before", "ppb", false),
  spa: paragraphBox("after", "ppa", false),
  hdrtop: edgeBox("header", "whtop"),
  ftrbot: edgeBox("footer", "whbot"),
  height: { read: (d) => d.pfh, show: (v) => `${v}"`, command: "format.height" },
  width: { read: (d) => d.pfw, show: (v) => `${v}"`, command: "format.width" },
  // Table Layout > Cell Size (#1427): the picked cell's row height and column width.
  cellh: { read: (d) => d.ptch, show: (v) => `${v}"`, command: "tablelayout.height" },
  cellw: { read: (d) => d.ptcw, show: (v) => `${v}"`, command: "tablelayout.width" },
  rotation: { read: (d) => d.pfr, show: (v) => `${v}°`, command: "format.rotation" },
  // Excel's Table Design > Table Name: text, so no steps.
  tname: { grid: (t) => t.name, show: (v) => v, command: "table.name" },
  // Excel's Page Layout > Scale: the active sheet's print scale, from the setup on its tab (`data-pl`); off while Width or Height fit the page.
  scale: { page: (s) => s.s, show: (v) => `${v}%`, command: "page.scale", sep: ":", min: 10, max: 400, step: 5, off: (s) => s.fw > 0 || s.fh > 0 || s.s == null },
};

/**
 * @param {{ root: HTMLElement, act: (op: string, arg?: string) => Promise<unknown>, ch: () => Element | null,
 *   table: () => Record<string, unknown> | null, refocus: () => void, fail: (e: unknown) => void, sync: () => void }} o
 */
export function attachSizeBoxes(o) {
  const inputs = () => [...o.root.querySelectorAll("input.szi")];
  /** The sheet's print setup (`data-pl` on the active sheet tab); null before the chrome has one. */
  const pageState = () => {
    const text = o.ch()?.querySelector('.t button[aria-current="true"]')?.dataset.pl;
    return text ? JSON.parse(text) : null;
  };
  const raw = (input) => {
    const box = SHOWN[input.dataset.sz];
    if (box.grid) {
      const t = o.table();
      return t ? box.grid(t) : "";
    }
    if (box.page) {
      const s = pageState();
      return s && box.page(s) != null ? String(box.page(s)) : "";
    }
    if (box.word) {
      const p = o.ch()?.querySelector(box.from || "[data-ppb]");
      return p ? box.word(p.dataset) : "";
    }
    // (In Word a table's cell and a picture in it each report their own sizes.)
    for (const s of o.ch()?.querySelectorAll("[data-pformat]") || []) if (box.read(s.dataset)) return box.read(s.dataset);
    return "";
  };
  /** What the box shows for the selection now. */
  const shown = (input) => {
    const v = raw(input);
    return v ? SHOWN[input.dataset.sz].show(v) : "";
  };
  const typing = (input) => o.root.getRootNode().activeElement === input;
  const revert = (input) => {
    if (!input.dataset.pending) input.value = shown(input);
  };
  /** Send one command; the box keeps what was typed until the engine has answered, and a refusal puts the old value back. */
  const send = (input, id) => {
    input.dataset.pending = "1";
    Promise.resolve(o.act("cmd", id)).then(
      () => {
        delete input.dataset.pending;
        // A step lands while the box has focus: show the new value, not the one that was typed over.
        revert(input);
        o.sync();
      },
      (e) => {
        delete input.dataset.pending;
        revert(input);
        o.fail(e);
      },
    );
  };
  const apply = (input) => {
    const text = input.value.trim();
    // Nothing typed, or the value already shown: nothing to ask of the engine.
    if (!text || text === shown(input)) return revert(input);
    const box = SHOWN[input.dataset.sz];
    send(input, box.id ? box.id(text) : `${box.command}${box.sep ?? "="}${text}`);
  };
  const step = (input, dir) => {
    if (input.disabled || input.dataset.pending) return;
    const box = SHOWN[input.dataset.sz];
    if (box.grid) return;
    if (box.word) return send(input, box.id(String(Math.max(0, Math.round(((Number(raw(input)) || 0) + dir * box.step) * 100) / 100))));
    if (box.page) {
      // A step stops at the ends of the range the engine accepts, rather than asking for a value it would refuse.
      const now = Number(raw(input));
      const next = now + dir * box.step;
      if (!raw(input) || !Number.isFinite(now) || next < box.min || next > box.max) return;
      return send(input, `${box.command}${box.sep}${next}`);
    }
    if (input.dataset.sz === "rotation") {
      // A turn needs a starting angle: with the shapes at different angles the box is blank and there is none.
      const now = Number(raw(input));
      if (!raw(input) || !Number.isFinite(now)) return;
      return send(input, `format.rotation=${(((now + dir) % 360) + 360) % 360}`);
    }
    send(input, `format.${input.dataset.sz}-step=${dir * STEP_IN}`);
  };
  o.root.addEventListener("keydown", (e) => {
    const input = e.target;
    if (!input.classList || !input.classList.contains("szi")) return;
    if (e.key === "Enter") {
      e.preventDefault();
      apply(input);
      o.refocus();
    } else if (e.key === "Escape") {
      e.preventDefault();
      revert(input);
      o.refocus();
    } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      e.preventDefault();
      step(input, e.key === "ArrowUp" ? 1 : -1);
    }
  });
  o.root.addEventListener("focusin", (e) => e.target.classList?.contains("szi") && e.target.select());
  o.root.addEventListener("focusout", (e) => {
    const input = e.target;
    if (!input.classList?.contains("szi") || input.disabled || input.dataset.pending) return;
    apply(input);
  });
  o.root.addEventListener("click", (e) => {
    const b = e.target.closest && e.target.closest("button.szb");
    if (!b || b.disabled) return;
    const input = o.root.querySelector(`input.szi[data-sz="${b.dataset.sz}"]`);
    if (input) step(input, Number(b.dataset.dir));
  });
  return {
    /** Show the selection's values (not while the user is typing in the box), and follow each box's enabled state. */
    sync() {
      for (const input of inputs()) {
        const box = SHOWN[input.dataset.sz];
        if (box.off) {
          const s = pageState();
          input.disabled = !s || box.off(s);
        }
        if (!typing(input)) revert(input);
        for (const b of o.root.querySelectorAll(`button.szb[data-sz="${input.dataset.sz}"]`)) b.disabled = input.disabled;
      }
    },
    destroy() {},
  };
}
