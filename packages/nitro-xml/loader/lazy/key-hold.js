// SPDX-License-Identifier: MIT
// Keys pressed while a go-to is on its way to the engine (#1482). Excel is on the new cell the moment Enter is pressed; here the
// engine answers some tens of milliseconds later, and a key taken meanwhile would act on the old cell. So those keys wait, in
// order, and are given to the grid once it stands on the new cell. A refused go-to drops them: they were never meant for the old one.

const MODIFIER = /^(Shift|Control|Alt|AltGraph|Meta|CapsLock|NumLock|ScrollLock|Fn|Dead|Process|Unidentified)$/;
/** Keys that move by, or act on, the selection this page holds: they need it, and the grid drawn, where the last key left it. */
const NAVIGATES = /^(Arrow|Page|Home$|End$|Delete$|Backspace$)/;

/** Keys only the browser itself can carry out (composition, clipboard, AltGr characters): they pass, a replayed copy does nothing. */
const native = (e) => e.isComposing || e.keyCode === 229 || MODIFIER.test(e.key)
  || ((e.ctrlKey || e.metaKey) && !e.altKey && /^[cxv]$/i.test(e.key)) || (e.altKey && [...e.key].length === 1);

/**
 * Starts holding the keys aimed at the elements `mine` accepts. Call the result once: `release(true)` when the go-to landed
 * (the keys then go to `target()`, one by one, `settle()` awaited before any that needs the grid as it stands),
 * `release(false)` when it was refused. Keys pressed while the held ones are given out queue behind them.
 */
export function holdKeys({ mine, target, settle, win = window }) {
  const held = [];
  let given = null;
  let typed = false;
  const take = (e) => {
    if (e === given || native(e) || !mine(e.composedPath()[0])) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    // Enter still down from the entry itself is not a second Enter.
    if (e.key !== "Enter" || !e.repeat) held.push(e);
  };
  win.addEventListener("keydown", take, { capture: true });
  return async (landed) => {
    try {
      let stale = true; // the grid has yet to be drawn as the go-to, or the text given since, left it
      while (landed && held.length) {
        const moves = NAVIGATES.test(held[0].key) || held[0].ctrlKey || held[0].metaKey;
        if (moves && stale) await settle();
        const { key, code, location, repeat, ctrlKey, shiftKey, altKey, metaKey } = held.shift();
        given = new win.KeyboardEvent("keydown", { key, code, location, repeat, ctrlKey, shiftKey, altKey, metaKey, bubbles: true, cancelable: true, composed: true });
        target().dispatchEvent(given);
        // Moves in a row follow from one another; once a cell was typed into, each waits to see whether its editor is still open.
        stale = !moves || typed;
        typed ||= !moves;
      }
    } finally {
      win.removeEventListener("keydown", take, { capture: true });
    }
  };
}
