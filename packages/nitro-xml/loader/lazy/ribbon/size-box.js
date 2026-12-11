// SPDX-License-Identifier: MIT
// Shape Format > Size: the Height, Width and Rotation boxes. A box shows what the engine reports for the selected
// shapes (`data-pfh`, `data-pfw`, `data-pfr` on the chrome): the value when they all agree, blank when they differ.
// Enter or leaving the box applies what was typed (the engine reads units: `2 in`, `5 cm`, `3"`, `72 pt`), Escape
// puts the selection's value back, the spinner buttons and ArrowUp / ArrowDown step by 0.1 in (1 degree for the
// rotation). A value the engine refuses changes nothing and is reported on the element (`nitro-error`).

/** Inches a spinner press or an arrow key moves a height or width by. */
const STEP_IN = 0.1;

const SHOWN = {
  height: { read: (d) => d.pfh, show: (v) => `${v}"`, command: "format.height" },
  width: { read: (d) => d.pfw, show: (v) => `${v}"`, command: "format.width" },
  rotation: { read: (d) => d.pfr, show: (v) => `${v}°`, command: "format.rotation" },
};

/**
 * @param {{ root: HTMLElement, act: (op: string, arg?: string) => Promise<unknown>, ch: () => Element | null,
 *   refocus: () => void, fail: (e: unknown) => void, sync: () => void }} o
 */
export function attachSizeBoxes(o) {
  const inputs = () => [...o.root.querySelectorAll("input.szi")];
  const raw = (input) => {
    const s = o.ch() && o.ch().querySelector("[data-pformat]");
    return s ? SHOWN[input.dataset.sz].read(s.dataset) || "" : "";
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
    send(input, `${SHOWN[input.dataset.sz].command}=${text}`);
  };
  const step = (input, dir) => {
    if (input.disabled || input.dataset.pending) return;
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
        if (!typing(input)) revert(input);
        for (const b of o.root.querySelectorAll(`button.szb[data-sz="${input.dataset.sz}"]`)) b.disabled = input.disabled;
      }
    },
    destroy() {},
  };
}
