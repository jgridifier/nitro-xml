// SPDX-License-Identifier: MIT
// PowerPoint's Insert > Table (#1211): a grid of 10 columns by 8 rows. Moving over it highlights a block of cells, its label
// reads "C x R Table" (columns first, as in Office: "move the cursor over the grid until you highlight the number of columns
// and rows you want", Microsoft Support, "Insert a table" in PowerPoint), and a click inserts that table. From the keyboard
// the arrows grow and shrink the block, Enter inserts and Esc closes. Below the grid, "Insert Table..." opens a small
// dialog for any size up to the engine's limit. The insert is the engine's own `insert.table` edit, given `rows` and `cols`:
// one undoable step, and the new table is selected.
import { applyChromePatch } from "../chrome-patch.js";

const GRID_COLS = 10;
const GRID_ROWS = 8;
/** The Insert Table dialog's own limit (the engine refuses more). */
const MAX_SIDE = 75;
/** The dialog starts at PowerPoint's own default size: 5 columns, 2 rows. */
const DEFAULT_DIALOG = { cols: 5, rows: 2 };

/**
 * @param {{ root: HTMLElement, el: any, touched: () => void, fail: (e: unknown) => void, insert?: (rows: number, cols: number) => Promise<unknown> }} o
 *   `insert`: runs the insert where it is a ribbon command (Word)
 */
export function attachTablePicker(o) {
  const pop = document.createElement("div");
  // `dm` keeps keys and presses in it away from the document; `tpm` is this picker.
  pop.className = "dm tpm";
  pop.setAttribute("role", "dialog");
  pop.setAttribute("aria-label", "Insert Table");
  pop.hidden = true;
  pop.dataset.testid = "table-picker";
  const label = document.createElement("div");
  label.className = "tpm-l";
  label.dataset.testid = "table-picker-label";
  label.setAttribute("aria-live", "polite");
  const grid = document.createElement("div");
  grid.className = "tpm-g";
  grid.tabIndex = 0;
  grid.setAttribute("role", "grid");
  grid.setAttribute("aria-label", "Table size, columns by rows");
  grid.dataset.testid = "table-picker-grid";
  for (let r = 1; r <= GRID_ROWS; r++) {
    for (let c = 1; c <= GRID_COLS; c++) {
      const cell = document.createElement("div");
      cell.className = "tpm-c";
      cell.dataset.r = String(r);
      cell.dataset.c = String(c);
      cell.dataset.testid = `table-picker-cell-${c}x${r}`;
      grid.append(cell);
    }
  }
  const more = document.createElement("button");
  more.type = "button";
  more.className = "tpm-i";
  more.setAttribute("role", "menuitem");
  more.dataset.testid = "table-picker-dialog";
  more.textContent = "Insert Table...";
  pop.append(label, grid, more);
  o.root.append(pop);

  let opener = null;
  let cols = 0;
  let rows = 0;
  const text = () => (cols && rows ? `${cols} x ${rows} Table` : "Insert Table");
  const show = (c, r) => {
    cols = c;
    rows = r;
    for (const cell of grid.children) {
      const on = Number(cell.dataset.c) <= cols && Number(cell.dataset.r) <= rows;
      if (on) cell.dataset.on = "1";
      else delete cell.dataset.on;
    }
    label.textContent = text();
  };

  const refocus = () => (o.el._v || o.el).focus({ preventScroll: true });
  /** One undoable `insert.table` edit of the given size; the new table becomes the selection. */
  async function insertTable(r, c) {
    if (o.insert) return void (await o.insert(r, c));
    const d = o.el._d;
    if (!d) throw Object.assign(new Error("no slide to insert a table on"), { name: "NitroError", code: "no_slide" });
    d._events && d._events.flushNow && d._events.flushNow();
    const patch = await d.applyEdit(JSON.stringify({ command: "insert.table", rows: r, cols: c }));
    patch && o.el._ch && applyChromePatch(o.el._ch, JSON.parse(patch));
    o.el._tick();
    o.touched();
    if (o.el._nxPptxInserted) await o.el._nxPptxInserted("table");
  }

  function close(focus) {
    if (!opener) return;
    const b = opener;
    opener = null;
    pop.hidden = true;
    b.setAttribute("aria-expanded", "false");
    focus && refocus();
  }
  function open(btn, byKeyboard) {
    if (opener === btn) return close(true);
    close(false);
    opener = btn;
    show(byKeyboard ? 1 : 0, byKeyboard ? 1 : 0);
    const r = btn.getBoundingClientRect();
    const b = o.root.getBoundingClientRect();
    pop.hidden = false;
    pop.style.left = Math.max(0, Math.min(r.left - b.left, b.width - pop.offsetWidth)) + "px";
    pop.style.top = r.bottom - b.top + "px";
    btn.setAttribute("aria-expanded", "true");
    grid.focus(); // however it was opened: Esc closes it, the arrows pick a size
  }

  /** The grid cell under a pointer event, as `[cols, rows]`, or null. */
  const cellAt = (e) => {
    const cell = e.target.closest && e.target.closest(".tpm-c");
    return cell && [Number(cell.dataset.c), Number(cell.dataset.r)];
  };
  grid.addEventListener("pointermove", (e) => {
    const at = cellAt(e);
    if (at && (at[0] !== cols || at[1] !== rows)) show(at[0], at[1]);
  });
  const insertChosen = () => {
    const [c, r] = [cols, rows];
    if (!c || !r) return;
    close(false);
    refocus();
    insertTable(r, c).catch(o.fail);
  };
  pop.addEventListener("click", (e) => {
    // The root's own menu handling must not also act on a press in this menu.
    e.stopPropagation();
    if (e.target.closest(".tpm-i")) {
      close(false);
      return openDialog();
    }
    const at = cellAt(e);
    if (!at) return;
    show(at[0], at[1]);
    insertChosen();
  });
  pop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      return close(true);
    }
    // Tab walks grid -> "Insert Table..." and leaves the picker from either end.
    if (e.key === "Tab" && (e.target === more ? !e.shiftKey : e.shiftKey)) return close(false);
    if (e.target === more) return; // Enter and Space press the button
    if (e.target !== grid) return;
    const step = { ArrowRight: [1, 0], ArrowLeft: [-1, 0], ArrowDown: [0, 1], ArrowUp: [0, -1] }[e.key];
    if (step) {
      e.preventDefault();
      show(Math.max(1, Math.min(GRID_COLS, cols + step[0])), Math.max(1, Math.min(GRID_ROWS, rows + step[1])));
    } else if (e.key === "Enter") {
      e.preventDefault();
      insertChosen();
    }
  });
  const onPointer = (e) => opener && !e.composedPath().some((n) => n === pop || n === opener) && close(false);
  document.addEventListener("pointerdown", onPointer);

  /** The "Insert Table..." dialog: columns and rows, each a whole number from 1 to the limit. */
  function openDialog() {
    o.root.querySelector(".tbd")?.remove();
    const box = document.createElement("div");
    box.className = "cfd tbd";
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-modal", "true");
    box.setAttribute("aria-label", "Insert Table");
    box.dataset.testid = "table-dialog";
    box.innerHTML = `<div class="cfd-b">
  <h2>Insert Table</h2>
  <label>Number of columns<input type="number" min="1" max="${MAX_SIDE}" step="1" data-f="cols" data-testid="table-dialog-cols" value="${DEFAULT_DIALOG.cols}"></label>
  <label>Number of rows<input type="number" min="1" max="${MAX_SIDE}" step="1" data-f="rows" data-testid="table-dialog-rows" value="${DEFAULT_DIALOG.rows}"></label>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="table-dialog-ok">OK</button><button type="button" data-a="cancel" data-testid="table-dialog-cancel">Cancel</button></div></div>`;
    o.root.append(box);
    const field = (n) => box.querySelector(`[data-f=${n}]`);
    const error = box.querySelector("[data-e]");
    const close2 = () => {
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
      refocus();
      insertTable(r, c).catch(o.fail);
    };
    box.addEventListener("input", () => (error.textContent = ""));
    box.addEventListener("click", (e) => {
      e.stopPropagation();
      const a = e.target.closest?.("[data-a]")?.dataset.a;
      if (a === "ok") ok();
      else if (a === "cancel") close2();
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
        close2();
      } else if (e.key === "Enter" && e.target.tagName !== "BUTTON") {
        e.preventDefault();
        ok();
      }
    });
    field("cols").focus();
    field("cols").select();
  }

  return {
    /** A press on the Table button (`it.tbl`); a keyboard press (Enter, Space) starts at one cell. */
    press: (btn, byKeyboard) => open(btn, byKeyboard),
    close: () => close(false),
    destroy() {
      document.removeEventListener("pointerdown", onPointer);
      o.root.querySelector(".tbd")?.remove();
      pop.remove();
    },
  };
}
