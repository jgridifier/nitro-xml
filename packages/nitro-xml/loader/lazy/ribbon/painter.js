// SPDX-License-Identifier: MIT
// Format Painter mode for the ribbon button (#589). The Rust editor holds the copied formatting;
// this keeps only the brush state: armed once, or sticky after a double-click, until the
// selection finishes (once), Esc, or the button is pressed again.
const COPY = "home.format-painter";
const PASTE = "home.format-paste";

/**
 * @param {{ el: any, act: (op: string, arg?: string) => Promise<any>, sync: () => void }} o
 */
export function createPainter({ el, act, sync }) {
  /** @type {'off'|'once'|'sticky'} */
  let mode = "off";

  const view = () => el._v || el;
  function set(next) {
    mode = next;
    if (next === "off") el.removeAttribute("data-painter");
    else el.setAttribute("data-painter", next);
    sync();
  }
  function cancel() {
    if (mode === "off") return;
    set("off");
    view().focus();
  }

  async function paint() {
    if (mode === "off") return;
    // Let the selection the pointer just made reach the editor before it is painted.
    if (el._d && el._d.tick) await el._d.tick();
    try {
      await act("cmd", PASTE);
    } catch (e) {
      set("off");
      throw e;
    }
    if (mode === "once") set("off");
  }

  el.addEventListener("pointerup", (e) => e.button === 0 && void paint().catch((err) => el._emitError(err)), true);
  document.addEventListener(
    "keydown",
    (e) => {
      if (mode === "off" || e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      cancel();
    },
    true,
  );

  let arming = null;
  let stickyWanted = false;
  return {
    get armed() {
      return mode !== "off";
    },
    /** Button press: arm (copy), double-click to stick, or press again to cancel. */
    press(detail) {
      if (arming) {
        // The double-click's second press lands while the first press is still copying.
        if (detail >= 2) stickyWanted = true;
        return arming;
      }
      if (mode !== "off") {
        if (detail >= 2) return set("sticky");
        return cancel();
      }
      stickyWanted = false;
      arming = (async () => {
        try {
          await act("cmd", COPY);
        } catch (e) {
          el._emitError(e);
          return;
        } finally {
          arming = null;
        }
        set(stickyWanted ? "sticky" : "once");
      })();
      return arming;
    },
  };
}
