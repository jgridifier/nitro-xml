// SPDX-License-Identifier: MIT
// PowerPoint's Table Layout > Split Cells: a small dialog asks for the number of columns and rows, then the engine's
// `tablelayout.split=<columns>x<rows>` splits the merged cell the caret is in (one undo step). It starts from the cells the
// merged cell covers (the engine reports them as `data-pspan="<columns>x<rows>"` in the chrome). A size the engine
// cannot do (it only splits a merged cell back into the cells it covers) is refused there, with its reason, through the
// same error event as any other refusal.

/** The Insert Table dialog's own limit; the engine refuses more. */
const MAX_SIDE = 75;

/**
 * @param {{ root: HTMLElement, el: any, act: (op: string, arg: string) => Promise<unknown>, returnTo?: HTMLElement | null, fail: (e: unknown) => void }} o
 */
export function openSplitDialog(o) {
  o.root.querySelector(".tsd")?.remove();
  const span = /^(\d+)x(\d+)$/.exec(o.el._ch?.querySelector("[data-pspan]")?.dataset.pspan || "");
  const start = span ? { cols: Number(span[1]), rows: Number(span[2]) } : { cols: 2, rows: 1 };
  const box = document.createElement("div");
  box.className = "cfd tsd";
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-modal", "true");
  box.setAttribute("aria-label", "Split Cells");
  box.dataset.testid = "split-dialog";
  box.innerHTML = `<div class="cfd-b">
  <h2>Split Cells</h2>
  <label>Number of columns<input type="number" min="1" max="${MAX_SIDE}" step="1" data-f="cols" data-testid="split-dialog-cols" value="${start.cols}"></label>
  <label>Number of rows<input type="number" min="1" max="${MAX_SIDE}" step="1" data-f="rows" data-testid="split-dialog-rows" value="${start.rows}"></label>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="split-dialog-ok">OK</button><button type="button" data-a="cancel" data-testid="split-dialog-cancel">Cancel</button></div></div>`;
  o.root.append(box);
  const field = (n) => box.querySelector(`[data-f=${n}]`);
  const error = box.querySelector("[data-e]");
  const refocus = () => (o.returnTo && o.returnTo.isConnected ? o.returnTo : o.el._v || o.el).focus({ preventScroll: true });
  const close = () => {
    box.remove();
    refocus();
  };
  const side = (input) => {
    const n = Number(input.value);
    return input.value.trim() !== "" && Number.isInteger(n) && n >= 1 && n <= MAX_SIDE ? n : null;
  };
  const ok = () => {
    const c = side(field("cols"));
    const r = side(field("rows"));
    if (c === null || r === null) {
      error.textContent = `Enter a whole number from 1 to ${MAX_SIDE} for the columns and the rows.`;
      (c === null ? field("cols") : field("rows")).focus();
      return;
    }
    box.remove();
    // The split acts on the cell the caret is in: the slide takes the keys back, as it does after any other ribbon command.
    (o.el._v || o.el).focus({ preventScroll: true });
    o.act("cmd", `tablelayout.split=${c}x${r}`).catch(o.fail);
  };
  box.addEventListener("input", () => (error.textContent = ""));
  box.addEventListener("click", (e) => {
    e.stopPropagation();
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "ok") ok();
    else if (a === "cancel") close();
  });
  // Keys typed here must not reach the slide or the ribbon's own key handling.
  box.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Tab") {
      const all = [...box.querySelectorAll("button,input")];
      const at = all.indexOf(e.target);
      all[e.shiftKey ? (at <= 0 ? all.length - 1 : at - 1) : at === all.length - 1 ? 0 : at + 1].focus();
      e.preventDefault();
    } else if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && e.target.tagName !== "BUTTON") {
      e.preventDefault();
      ok();
    }
  });
  field("cols").focus();
  field("cols").select();
}
