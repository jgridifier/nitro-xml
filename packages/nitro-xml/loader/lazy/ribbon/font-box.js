// SPDX-License-Identifier: MIT
// PowerPoint's font name and size boxes: an editable input beside a list button (the list is the frame's
// normal dropdown). Enter applies what was typed, Escape puts the selection's value back. The value shown is
// the one the engine reports for the selected shapes (`data-pfont` / `data-psize` on the chrome); it is blank
// for no text or a mixed selection, and a typed value the engine refuses changes nothing.

const COMMANDS = { font: "home.font-name", size: "home.font-size" };

/**
 * @param {{ root: HTMLElement, act: (op: string, arg?: string) => Promise<unknown>, ch: () => Element | null,
 *   refocus: () => void, fail: (e: unknown) => void, sync: () => void,
 *   onApplied?: (box: string, value: string) => void }} o  `onApplied`: the engine took a value from the box or its list.
 */
export function attachFontBoxes(o) {
  const inputs = () => [...o.root.querySelectorAll("input.fbi")];
  const stateOf = (box) => {
    const el = o.ch() && o.ch().querySelector("[data-pfont]");
    return el ? (box === "font" ? el.dataset.pfont : el.dataset.psize) || "" : "";
  };
  const typing = (input) => o.root.getRootNode().activeElement === input;
  const revert = (input) => {
    if (!input.dataset.pending) input.value = stateOf(input.dataset.box);
  };
  // `sendAs`: what the engine stores in place of the shown value (a Theme Fonts pick shows the face and sends
  // `+mj-lt` / `+mn-lt`, #1245).
  const apply = (input, sendAs) => {
    const raw = input.value.trim();
    if (!raw) return revert(input);
    // Keep what was typed on screen until the engine has answered; a refusal puts the old value back.
    input.dataset.pending = "1";
    Promise.resolve(o.act("cmd", `${COMMANDS[input.dataset.box]}=${sendAs || raw}`)).then(
      () => {
        delete input.dataset.pending;
        o.onApplied && o.onApplied(input.dataset.box, raw);
        o.sync();
      },
      (e) => {
        delete input.dataset.pending;
        revert(input);
        o.fail(e);
      },
    );
    o.refocus();
  };
  o.root.addEventListener("keydown", (e) => {
    const input = e.target;
    if (!input.classList || !input.classList.contains("fbi")) return;
    if (e.key === "Enter") {
      e.preventDefault();
      apply(input);
    } else if (e.key === "Escape" && input.getAttribute("aria-expanded") !== "true") {
      e.preventDefault();
      revert(input);
      o.refocus();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      input.nextElementSibling.click();
    }
  });
  o.root.addEventListener("focusin", (e) => e.target.classList?.contains("fbi") && e.target.select());
  o.root.addEventListener("focusout", (e) => e.target.classList?.contains("fbi") && !e.target.disabled && revert(e.target));
  // The list button owns the open state; the combobox mirrors it.
  const mirror = () => {
    for (const input of inputs()) {
      const open = input.nextElementSibling.getAttribute("aria-expanded");
      if (input.getAttribute("aria-expanded") !== open) input.setAttribute("aria-expanded", open);
    }
  };
  const watcher = new MutationObserver(mirror);
  watcher.observe(o.root, { subtree: true, attributes: true, attributeFilter: ["aria-expanded"] });
  return {
    /** Show the selection's values (not while the user is typing in the box). */
    sync() {
      for (const input of inputs()) if (!typing(input)) revert(input);
    },
    /** Put the selection's value back in a box (Escape in a list that is open over the box). */
    revert,
    /** Apply a value picked from a list as if it had been typed and entered; `sendAs` is stored in its place. */
    apply(input, value, sendAs) {
      input.value = value;
      apply(input, sendAs);
    },
    destroy: () => watcher.disconnect(),
  };
}
