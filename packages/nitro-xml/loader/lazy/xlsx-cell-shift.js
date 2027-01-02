// SPDX-License-Identifier: MIT
// Excel's Insert / Delete dialog (#728), lazy: off the eager budget. Ctrl+Shift+= and Ctrl+- (and the ribbon's
// Insert Cells / Delete Cells) on a cell range ask how to move the neighbouring cells; on whole rows or
// columns they act at once. The engine decides nothing here beyond the answer: this file only asks the question
// and sends `cells.insert-shift-down`, `cells.delete-shift-left`, `cells.insert-rows`, ... back as one command
// (one undo step). A refused shift (cells pushed off the sheet, part of an array or a merged cell) is shown in
// a message box. Insert Chart refusals (`chart_*`: empty selection, no numbers to chart) use the same box.

const STYLE = `
.nx-cs-trap{position:absolute;inset:0;z-index:50;display:flex;align-items:center;justify-content:center;background:var(--scrim,var(--nx-scrim,rgba(0,0,0,.25)))}
.nx-cs-dlg{box-sizing:border-box;min-width:260px;max-width:min(420px,92%);background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)));color:var(--fg,var(--nx-ink,#242424));border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r2,var(--nx-radius-lg,6px));box-shadow:var(--sh4,var(--nx-elev-4,0 8px 24px rgba(0,0,0,.28)));font:var(--t-md,var(--nx-text-md,13px))/1.4 var(--fnt,var(--nx-font-sans,"Segoe UI",system-ui,sans-serif))}
.nx-cs-dlg h2{margin:0;padding:8px 12px;font-size:var(--t-md,var(--nx-text-md,13px));font-weight:600;border-bottom:1px solid var(--bd,var(--nx-border,#e1dfdd))}
.nx-cs-body{display:grid;gap:4px;margin:0;padding:10px 14px;border:0;min-width:0}
.nx-cs-body legend{padding:0 0 4px;color:var(--mut,var(--nx-ink-muted,#605e5c))}
.nx-cs-body label{display:flex;align-items:center;gap:8px;padding:2px 0;cursor:default}
.nx-cs-msg{padding:12px 14px;white-space:pre-wrap;overflow-wrap:anywhere}
.nx-cs-foot{display:flex;justify-content:flex-end;gap:8px;padding:6px 12px 12px}
.nx-cs-foot button{min-width:72px;padding:4px 12px;font:inherit;color:inherit;background:var(--bg,var(--nx-bg,#fff));border:1px solid var(--bds,var(--nx-border-strong,#8a8886));border-radius:var(--r,var(--nx-radius,4px));cursor:pointer;transition:background-color var(--d1,var(--nx-dur-1,80ms)) linear}
.nx-cs-foot button[data-ok]{background:var(--acc,var(--nx-accent,#185abd));border-color:var(--acc,var(--nx-accent,#185abd));color:var(--acf,var(--nx-accent-contrast,#fff))}
.nx-cs-foot button:focus-visible,.nx-cs-body input:focus-visible{outline:2px solid var(--acc,var(--nx-accent,#185abd));outline-offset:1px}
`;

const CHOICES = {
  insert: [
    ["right", "Shift cells right", "cells.insert-shift-right"],
    ["down", "Shift cells down", "cells.insert-shift-down"],
    ["rows", "Entire row", "cells.insert-rows"],
    ["cols", "Entire column", "cells.insert-columns"],
  ],
  delete: [
    ["left", "Shift cells left", "cells.delete-shift-left"],
    ["up", "Shift cells up", "cells.delete-shift-up"],
    ["rows", "Entire row", "cells.delete-rows"],
    ["cols", "Entire column", "cells.delete-columns"],
  ],
};
const TITLE = { insert: "Insert", delete: "Delete", chart: "Insert Chart" };
/** The ribbon's three merge commands; each is refused by the engine (`merge_discards_values`) until the person agrees. */
const MERGE_IDS = /^home\.merge-(center|across|cells)$/;
/** Whole rows (`3:5`), whole columns (`B:C`) or the whole sheet (`1:1048576`): no question to ask. */
const WHOLE_LINES = /^(\d+:\d+|[A-Za-z]+:[A-Za-z]+)$/;

export function attach(el) {
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v || el._nxCellShift) return;
  el._nxCellShift = 1;
  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);
  const last = { insert: 0, delete: 0 };
  const editing = () => !!sr.querySelector(".xg-edit, .xfb-editing");
  const refocus = () => (el._nxpTa || v).focus({ preventScroll: true });

  /**
   * A modal over the grid: `build(body)` fills it, buttons are `[label, value, isDefault]`; resolves to the pressed value (null on Escape).
   * `handoff`: an answer (not Cancel) leaves focus unplaced, because the caller still has a command to run that may end in
   * a message box; the caller then focuses the grid itself once that is settled, so the grid never takes focus in between.
   */
  const modal = (title, build, buttons, role, handoff = false) =>
    new Promise((resolve) => {
      const trap = document.createElement("div");
      trap.className = "nx-cs-trap";
      // An overlay widget: the grid's selection handler must not capture the pointer from a press on it.
      trap.dataset.nxUi = "";
      trap.setAttribute("role", "presentation");
      const dlg = document.createElement("div");
      dlg.className = "nx-cs-dlg";
      dlg.setAttribute("role", role);
      dlg.setAttribute("aria-modal", "true");
      dlg.setAttribute("aria-labelledby", "nx-cs-t");
      dlg.dataset.testid = "cells-shift-dialog";
      const h = document.createElement("h2");
      h.id = "nx-cs-t";
      h.textContent = title;
      const body = build(dlg);
      const foot = document.createElement("div");
      foot.className = "nx-cs-foot";
      const done = (value) => {
        trap.remove();
        if (!handoff || value == null) refocus();
        resolve(value);
      };
      const bs = buttons.map(([label, value, isDefault]) => {
        const b = document.createElement("button");
        b.type = "button";
        b.textContent = label;
        b.dataset.testid = "cells-shift-" + label.toLowerCase();
        if (isDefault) b.dataset.ok = "";
        b.addEventListener("click", () => done(typeof value === "function" ? value() : value));
        foot.appendChild(b);
        return b;
      });
      dlg.append(h, body, foot);
      trap.appendChild(dlg);
      // The grid captures the pointer on pointerdown (selection drag), which would redirect these clicks.
      for (const t of ["pointerdown", "pointerup", "mousedown", "mouseup", "click"]) trap.addEventListener(t, (e) => e.stopPropagation());
      trap.addEventListener("keydown", (e) => {
        e.stopPropagation();
        if (e.key === "Escape") {
          e.preventDefault();
          done(null);
        } else if (e.key === "Enter" && e.target.tagName !== "BUTTON") {
          e.preventDefault();
          bs[0].click();
        } else if (e.key === "Tab" && !dlg.dataset.freeTab) {
          const tabs = [...dlg.querySelectorAll("input:checked, button")];
          const at = tabs.indexOf(sr.activeElement);
          e.preventDefault();
          tabs[(at + (e.shiftKey ? tabs.length - 1 : 1)) % tabs.length].focus();
        }
      });
      const first = () => dlg.querySelector("[data-autofocus], input:checked") || bs[0];
      // A modal keeps focus while it is open: whatever pulls it out to the grid (the input proxy's focus hand-off when the
      // viewer is focused, a browser's focus fix-up after the previous dialog was removed) is undone. Deferred by a microtask
      // because Firefox ignores focus() called from inside a blur dispatch; a closed dialog (trap detached) is left alone.
      trap.addEventListener("focusout", (e) => {
        if (e.relatedTarget && trap.contains(e.relatedTarget)) return;
        queueMicrotask(() => {
          if (trap.isConnected && !dlg.contains(sr.activeElement)) first().focus({ preventScroll: true });
        });
      });
      v.appendChild(trap);
      // Focus lands only on a laid-out element: a dialog inside a hidden viewer (the error screen, a repaint) has no box and
      // focus() on it is a no-op. Place focus now when it has one; otherwise wait frame by frame on that state (not on time),
      // and when the dialog never gets a box say so through the viewer's error event instead of leaving the keyboard on <body>.
      const laidOut = () => {
        const r = dlg.getBoundingClientRect();
        return r.width > 0 && r.height > 0;
      };
      const place = (left) => {
        if (!trap.isConnected || dlg.contains(sr.activeElement)) return;
        if (laidOut()) first().focus({ preventScroll: true });
        if (dlg.contains(sr.activeElement)) return;
        if (left > 0) requestAnimationFrame(() => place(left - 1));
        else el._emitError(new Error("The message box could not take focus: it has no layout box"));
      };
      place(120);
    });

  el._nxModal = modal; // the right-click menu's Row Height / Column Width prompts reuse it (xlsx-ctxmenu.js)

  /** The Insert / Delete question; resolves to the command id to run, or null when cancelled. */
  const ask = (kind) => {
    const choices = CHOICES[kind];
    return modal(
      TITLE[kind],
      () => {
        const set = document.createElement("fieldset");
        set.className = "nx-cs-body";
        const lg = document.createElement("legend");
        lg.textContent = kind === "insert" ? "Insert" : "Delete";
        set.appendChild(lg);
        choices.forEach(([key, label], i) => {
          const l = document.createElement("label");
          const r = document.createElement("input");
          r.type = "radio";
          r.name = "nx-cs";
          r.value = key;
          r.checked = i === last[kind];
          r.dataset.testid = "cells-shift-" + key;
          l.append(r, document.createTextNode(label));
          set.appendChild(l);
        });
        return set;
      },
      [
        ["OK", () => {
          const i = Math.max(0, choices.findIndex(([k]) => k === sr.querySelector(".nx-cs-dlg input:checked")?.value));
          last[kind] = i;
          return choices[i][2];
        }, true],
        ["Cancel", null],
      ],
      "dialog",
      true,
    );
  };

  /** A refusal from the engine, in a message box (never dropped). */
  const alertBox = (kind, message) =>
    modal(
      TITLE[kind],
      () => {
        const m = document.createElement("div");
        m.className = "nx-cs-msg";
        m.textContent = message;
        return m;
      },
      [["OK", true, true]],
      "alertdialog",
    );

  /** Excel's merge warning: OK (the default, Enter) goes on, Cancel or Escape changes nothing. Resolves to true on OK. */
  const confirmMerge = async () =>
    !!(await modal(
      "Merge Cells",
      () => {
        const m = document.createElement("div");
        m.className = "nx-cs-msg";
        m.textContent = "Merging cells only keeps the upper-left value and discards other values.";
        return m;
      },
      [["OK", true, true], ["Cancel", null]],
      "alertdialog",
    ));

  const inner = el.shellAction.bind(el);
  el.shellAction = async (op, arg = "") => {
    if (op === "cmd" && /^insert\.chart-/.test(arg)) {
      try {
        return await inner(op, arg);
      } catch (e) {
        if (!(e && typeof e.code === "string" && e.code.startsWith("chart_"))) throw e;
        // The host hears it as an `error` event; the person sees why nothing was inserted.
        el._emitError(e);
        void alertBox("chart", e.message);
        return { ui: null };
      }
    }
    // The engine decides whether a merge would discard values; the answer is sent back as `<id>:confirm`.
    if (op === "cmd" && MERGE_IDS.test(arg)) {
      try {
        return await inner(op, arg);
      } catch (e) {
        if (!e || e.code !== "merge_discards_values") throw e;
        if (!(await confirmMerge())) return { ui: null };
        return inner(op, arg + ":confirm");
      }
    }
    // Ctrl+1 / More Number Formats / Format Cells: the dialog is its own lazy chunk (xlsx-format-cells.js).
    // Ctrl+Shift+F and Ctrl+Shift+P (`format.cells-font`) open it on the Font tab.
    // Orientation > Format Cell Alignment (`home.alignment-settings`) opens it on the Alignment tab.
    const tab = op === "cmd" ? { "format.cells": 0, "home.alignment-settings": 1, "format.cells-font": 2 }[arg] : undefined;
    if (tab !== undefined && !editing()) {
      const { formatCells } = await import("./xlsx-format-cells.js");
      const fontNames = (await import("./font-names.js")).fontNamesFor(el);
      await formatCells({ inner, modal, refocus, confirmMerge, tab, fontNames });
      return { ui: null };
    }
    const m = op === "cmd" && /^cells\.(insert|delete)(?:-rows|-columns)?$/.exec(arg);
    if (!m || editing()) return inner(op, arg);
    const kind = m[1];
    let id = arg;
    let asked = false; // the dialog closed without giving focus back: this call owes the grid its focus
    if (arg === "cells.insert" || arg === "cells.delete") {
      const sel = ((await inner("ui")) || {}).ui?.selection || "";
      // A multiple selection or whole lines go straight through: the engine acts, or the grid says it cannot.
      if (!sel.includes(",") && !WHOLE_LINES.test(sel)) {
        id = await ask(kind);
        if (!id) return { ui: null };
        asked = true;
      }
    }
    try {
      const res = await inner(op, id);
      if (asked) refocus();
      return res;
    } catch (e) {
      if (e && e.code === "cells_failed") {
        // The message box takes focus straight from the closed dialog and gives it to the grid when OK is pressed.
        await alertBox(kind, e.message.replace(/^rolled back `[^`]*`: /, ""));
        return { ui: null };
      }
      if (asked) refocus();
      throw e;
    }
  };
}
