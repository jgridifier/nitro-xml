// SPDX-License-Identifier: MIT
/** Selector of a command's control in the chrome. An id can carry its argument, quotes included (`design.colors={"scheme":"Red"}`). */
export const cmdSelector = (id) => `[data-a="cmd"][data-g="${id.replace(/["\\]/g, "\\$&")}"]`;

/**
 * Command state (`has`, `dis`, `on`, `pr`) for engine command ids, as the Office frame, the embedded toolbar and the
 * context menus read it from the engine's chrome. While a JS frame owns the chrome, the engine sends one hidden
 * `.nx-cs` element listing `id:flags` (1 enabled, 2 pressed, 4 has aria-pressed) instead of the ribbon's markup; a
 * bare element renders the ribbon, whose controls are read directly.
 * @param {Element|null} ch the element's `.chrome`
 * @returns {(id: string) => { has: boolean, dis: boolean, on: boolean, pr: boolean }}
 */
export function cmdReader(ch) {
  const cs = ch && ch.querySelector(".nx-cs");
  if (!cs) {
    return (id) => {
      const c = ch && ch.querySelector(cmdSelector(id));
      const p = c ? c.getAttribute("aria-pressed") : null;
      return { has: !!c, dis: !!c && c.disabled, on: p === "true", pr: p !== null };
    };
  }
  const raw = cs.dataset.cs;
  if (cs._raw !== raw) {
    cs._raw = raw;
    cs._map = new Map(raw ? raw.split(" ").map((e) => [e.slice(0, e.lastIndexOf(":")), +e.slice(e.lastIndexOf(":") + 1)]) : []);
  }
  const map = cs._map;
  return (id) => {
    const f = map.get(id);
    return { has: f !== undefined, dis: f !== undefined && !(f & 1), on: !!(f & 2), pr: !!(f & 4) };
  };
}

/** Whether the engine's chrome carries an editor ribbon at all (rendered, or reduced to its state strip). */
export const hasRibbon = (ch) => !!(ch && ch.querySelector(".rb, .nx-cs"));

/**
 * Whether the command-state source is populated: the state strip lists entries, or the ribbon renders command
 * controls (bare, Word, PowerPoint). An empty chrome container, before the first chrome patch, is not ready.
 */
export const ready = (ch) => {
  if (!ch) return false;
  const cs = ch.querySelector(".nx-cs");
  return cs ? !!cs.dataset.cs : !!ch.querySelector('[data-a="cmd"]');
};
