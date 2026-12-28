// SPDX-License-Identifier: MIT
// Excel's Name Box and Go To (#1060), lazy: off the eager budget. The engine owns every rule (`host-names` lists the
// names a person can pick, `host-goto` and `host-name-box` say where a name, A1 reference, range or `Sheet!ref`
// leads and move the selection there, and a new valid name is written by the `defineName` edit command, one undo
// step). This file draws the pieces: the Name Box's editable text and ▾ list, the Go To dialog (F5 / Ctrl+G), the
// message box for a refused entry, and the host API (`el.names`, `el.goTo`, the `nitro-goto` event).
import { hostAction } from "./autofilter.js";
import { applyChromePatch } from "./chrome-patch.js";
import { holdKeys } from "./key-hold.js";
import { cleanMessage, edited, focusGrid, openDialog, runEdit } from "./xlsx-dialog-kit.js";

const STYLE = `
.nx-nl{position:absolute;z-index:20;box-sizing:border-box;min-width:220px;max-width:min(420px,92%);max-height:240px;overflow:auto;margin:0;padding:2px 0;background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)));color:var(--fg,var(--nx-ink,#242424));border:1px solid var(--bd,var(--nx-border,#8a8886));box-shadow:var(--sh4,var(--nx-elev-4,0 4px 12px rgba(0,0,0,.25)));font:var(--t-md,var(--nx-text-md,13px))/1.35 var(--fnt,var(--nx-font-sans,"Segoe UI",system-ui,sans-serif))}
.nx-nl [role=option]{display:grid;grid-template-columns:minmax(0,auto) minmax(0,1fr);gap:2px 14px;padding:3px 10px;cursor:default;outline:0}
.nx-nl [role=option]:hover,.nx-nl [role=option]:focus{background:var(--sel,var(--nx-sel,color-mix(in srgb,var(--nx-accent,#107c41) 14%,transparent)))}
.nx-nl .n{font-weight:600;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.nx-nl .r{color:var(--mut,var(--nx-ink-muted,#605e5c));overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.nx-nl .s{grid-column:1/-1;color:var(--mut,var(--nx-ink-muted,#605e5c));font-size:11px}
.nx-nl .empty{padding:6px 10px;color:var(--mut,var(--nx-ink-muted,#605e5c))}
.xg-gt{width:min(420px,calc(100vw - 24px))}
.xg-gt .gl{display:grid;gap:2px;max-height:200px;overflow:auto;margin:4px 0 10px;padding:2px 0;border:1px solid var(--bd,var(--nx-border,#c8c6c4));outline:0}
.xg-gt .gl [role=option]{display:flex;gap:12px;justify-content:space-between;padding:2px 8px;cursor:default}
.xg-gt .gl [role=option][aria-selected=true]{background:var(--sel,var(--nx-sel,color-mix(in srgb,var(--nx-accent,#107c41) 14%,transparent)))}
.xg-gt .gl .r{color:var(--mut,var(--nx-ink-muted,#605e5c));overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.xg-gt .gl .empty{padding:4px 8px;color:var(--mut,var(--nx-ink-muted,#605e5c))}
`;

const coded = (code, message) => Object.assign(new Error(message), { code });
const quoteSheet = (s) => "'" + s.replace(/'/g, "''") + "'";

/** `{name, ref, scope}` of every visible defined name (hidden and built-in names are left out by the engine). */
export async function names(el) {
  if (!el.document) throw coded("no_document", "no document");
  const r = await hostAction(el, "host-names");
  return r.names.map(({ name, ref, scope }) => ({ name, ref, scope }));
}

/** The references gone to this session, most recent first, absolute with their sheet (`Sheet2!$A$1:$B$4`); never saved. */
export async function recentGoTo(el) {
  if (!el.document) throw coded("no_document", "no document");
  return (await hostAction(el, "host-names")).recent;
}

/**
 * Go to a defined name, A1 reference, range or `Sheet!ref`: switch sheet, select, scroll. A target that leads
 * nowhere rejects (`reference_invalid`) and leaves the selection where it was. Fires `nitro-goto`.
 */
export async function goTo(el, target) {
  if (!el.document) throw coded("no_document", "no document");
  if (typeof target !== "string" || !target.trim()) throw coded("bad_argument", "goTo needs a name or reference as a non-empty string");
  return navigate(el, "host-goto", target.trim(), target.trim(), "api");
}

/** Run a navigating engine op, bring the overlay and chrome along, and tell the host. Rejects with the engine's refusal. */
async function navigate(el, op, arg, asked, source) {
  const grid = el._nxGridSel;
  // One link of the input chain: whatever is clicked or typed from now on reaches the engine after the go-to, and acts on its target.
  const run = async () => {
    const res = await hostAction(el, op, arg);
    if (res.action !== "goto") throw coded("goto_failed", "the engine did not move the selection");
    if ((res.h != null || res.hf != null) && el._ch) applyChromePatch(el._ch, res);
    if (grid) await grid.afterGoto(res);
    return res;
  };
  return announce(el, asked, await (grid ? grid.chain(run) : run()), source);
}

/** Tell the host where the selection went (`nitro-goto`); returns the detail. */
function announce(el, asked, res, source) {
  const detail = { target: asked, ref: res.ref, sheet: res.sheet, sheetName: res.sheetName, source };
  el.dispatchEvent(new CustomEvent("nitro-goto", { detail, bubbles: true, composed: true }));
  return detail;
}

/** A message box for a refused entry; resolves when it closes (focus then returns to the grid). */
export async function alertBox(el, title, message) {
  const { dlg, done } = openDialog(el, {
    testid: "name-box-alert",
    title,
    html: `<p class="err" role="alert" data-testid="name-box-alert-text"></p><div class="foot"><button type="button" class="ok" data-testid="name-box-alert-ok">OK</button></div>`,
  });
  dlg.querySelector(".err").textContent = message;
  dlg.querySelector("button").addEventListener("click", () => dlg.close());
  await done;
}

export function attach(el) {
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v || el._nxNames) return;
  el._nxNames = 1;
  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);
  const editing = () => !!sr.querySelector(".xg-edit, .xfb-editing");
  const box = () => el._ch && el._ch.querySelector(".xfb-name");
  const restore = () => el._nxGridSel && el._nxGridSel.nameBox();
  // The Name Box is an <input>: it takes focus on a press in every engine and select() needs no Selection API.
  const selectAll = (nb) => {
    if (sr.activeElement === nb) nb.select();
  };

  // Until the engine has taken a go-to, the keys pressed after it wait for its target (key-hold.js).
  let going = false;
  const holdForGrid = (dlg) => {
    const onGrid = (n) => n === v || n === el._nxpTa;
    const release = holdKeys({
      mine: (n) => onGrid(n) || (!!dlg && dlg.contains(n)),
      target: () => (el._readonly === false && el._nxpTa) || v,
      settle: async () => el._nxGridSel && (await el._nxGridSel.drawn()),
    });
    going = true;
    return (landed) => {
      going = false;
      return release(landed).catch((error) => el._emitError(error));
    };
  };

  // ---- The Name Box: type a name, a reference or a new name, then Enter ----

  async function commit(nb) {
    const text = nb.value.trim();
    if (!text) {
      restore();
      focusGrid(el);
      return;
    }
    // The sheet has the focus from here on, as in Excel; the box keeps showing the entry until the go-to is through.
    const release = holdForGrid();
    focusGrid(el);
    try {
      const grid = el._nxGridSel;
      // The whole entry is one link of the input chain: a click or key made after Enter reaches the engine after the go-to
      // (or the new name) and so acts on its target, never on the cell that was selected before.
      const run = async () => {
        const res = await hostAction(el, "host-name-box", text);
        if (res.action === "goto") {
          if ((res.h != null || res.hf != null) && el._ch) applyChromePatch(el._ch, res);
          if (grid) await grid.afterGoto(res);
        } else if (res.action === "define") {
          if (grid && grid.getRangeRefs().length > 1) throw coded("multi_selection", "That command cannot be used on multiple selections.");
          await runEdit(el, { command: "defineName", name: res.name, formula: res.formula });
          edited(el);
          grid && grid.toast(`Defined name ${res.name}`);
        }
        return res;
      };
      const res = await (grid ? grid.chain(run) : run());
      if (res.action === "goto") announce(el, text, res, "name-box");
    } catch (e) {
      // Excel's refusal: a message, and the selection stays where it was.
      void release(false);
      restore();
      await alertBox(el, "Name Box", cleanMessage(e));
      return;
    }
    restore();
    await release(true);
  }

  const inBox = (e) => (e.target && e.target.closest ? e.target.closest(".xfb-name") : null);
  el._ch.addEventListener(
    "keydown",
    (e) => {
      const nb = inBox(e);
      if (!nb) return;
      // The Name Box owns its keys: Ctrl+Z, Escape and the hotkey table are for the sheet, not for this text.
      e.stopPropagation();
      if (e.key === "Enter") {
        e.preventDefault();
        void commit(nb);
      } else if (e.key === "Escape") {
        e.preventDefault();
        restore();
        focusGrid(el);
      }
    },
    true,
  );
  el._ch.addEventListener("focusin", (e) => {
    const nb = inBox(e);
    if (nb) selectAll(nb);
  });
  // A press into the box focuses it and Excel selects the whole entry. Safari's release of that focusing press collapses
  // the selection made on focus, so the release re-selects (and keeps the caret from landing). A press into a box that
  // already has focus is the person placing the caret and is left alone.
  let wasFocused = false;
  el._ch.addEventListener("pointerdown", (e) => {
    const nb = inBox(e);
    wasFocused = !!nb && sr.activeElement === nb;
  }, true);
  el._ch.addEventListener("mouseup", (e) => {
    const nb = inBox(e);
    if (!nb || wasFocused || sr.activeElement !== nb) return;
    wasFocused = true;
    e.preventDefault();
    nb.select();
  }, true);
  el._ch.addEventListener("focusout", (e) => {
    if (inBox(e) && !going) restore();
  });

  // ---- The ▾ list ----

  let list = null;
  const closeList = () => {
    if (!list) return;
    list.remove();
    list = null;
    document.removeEventListener("pointerdown", outside, true);
  };
  const outside = (e) => {
    if (list && !e.composedPath().includes(list)) closeList();
  };

  async function openList() {
    if (list) return closeList();
    if (editing()) return;
    const raw = (await hostAction(el, "host-names")).names;
    const pop = document.createElement("div");
    pop.className = "nx-nl";
    pop.dataset.nxUi = "";
    pop.dataset.testid = "name-box-list";
    pop.setAttribute("role", "listbox");
    pop.setAttribute("aria-label", "Defined names");
    if (!raw.length) {
      const none = document.createElement("div");
      none.className = "empty";
      none.textContent = "No defined names";
      pop.appendChild(none);
    }
    raw.forEach((n) => {
      const row = document.createElement("div");
      row.setAttribute("role", "option");
      row.tabIndex = -1;
      row.dataset.testid = "name-box-option";
      row.dataset.name = n.name;
      const nm = document.createElement("span");
      nm.className = "n";
      nm.textContent = n.name;
      const rf = document.createElement("span");
      rf.className = "r";
      rf.textContent = n.ref;
      row.append(nm, rf);
      if (n.sheet != null) {
        const sc = document.createElement("span");
        sc.className = "s";
        sc.textContent = n.scope;
        row.appendChild(sc);
      }
      const pick = async () => {
        closeList();
        const release = holdForGrid();
        focusGrid(el);
        try {
          await navigate(el, "host-goto", JSON.stringify({ name: n.name, sheet: n.sheet }), n.name, "list");
        } catch (e) {
          void release(false);
          await alertBox(el, "Name Box", cleanMessage(e));
          return;
        }
        await release(true);
      };
      row.addEventListener("click", pick);
      row.addEventListener("keydown", (e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          void pick();
        }
      });
      pop.appendChild(row);
    });
    // The grid captures the pointer on pointerdown (selection drag): a press on the list is the list's.
    for (const t of ["pointerdown", "pointerup", "mousedown", "mouseup"]) pop.addEventListener(t, (e) => e.stopPropagation());
    pop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      const rows = [...pop.querySelectorAll("[role=option]")];
      const at = rows.indexOf(sr.activeElement);
      if (e.key === "Escape") {
        e.preventDefault();
        closeList();
        focusGrid(el);
      } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        rows[(at + (e.key === "ArrowDown" ? 1 : rows.length - 1)) % rows.length]?.focus();
      }
    });
    const nbr = (box() || el._ch).getBoundingClientRect();
    const vr = v.getBoundingClientRect();
    pop.style.left = Math.max(0, Math.round(nbr.left - vr.left)) + "px";
    pop.style.top = Math.max(0, Math.round(nbr.bottom - vr.top)) + "px";
    v.appendChild(pop);
    list = pop;
    document.addEventListener("pointerdown", outside, true);
    pop.querySelector("[role=option]")?.focus({ preventScroll: true });
  }

  // ---- Go To (F5 / Ctrl+G) ----

  async function openGoTo() {
    if (editing()) return;
    const listed = await hostAction(el, "host-names");
    // Excel lists the references gone to recently (most recent first) above the defined names.
    const raw = [...listed.recent.map((ref) => ({ recent: true, ref })), ...listed.names];
    const { dlg, done } = openDialog(el, {
      testid: "goto-dialog",
      title: "Go To",
      html: `<div>Go to:</div><div class="gl" role="listbox" aria-label="Go to" tabindex="0" data-testid="goto-list"></div>
<label>Reference:<input type="text" spellcheck="false" autocomplete="off" data-testid="goto-ref"></label>
<p class="err" role="alert" data-testid="goto-error"></p>
<div class="foot"><button type="button" data-testid="goto-special">Special…</button><button type="button" class="ok" data-testid="goto-ok">OK</button><button type="button" data-testid="goto-cancel">Cancel</button></div>`,
    });
    dlg.classList.add("xg-gt");
    const gl = dlg.querySelector(".gl");
    const input = dlg.querySelector("input");
    const err = dlg.querySelector(".err");
    const select = (row, n) => {
      gl.querySelectorAll("[role=option]").forEach((r) => r.setAttribute("aria-selected", String(r === row)));
      input.value = n.recent ? n.ref : n.sheet != null ? `${quoteSheet(n.scope)}!${n.name}` : n.name;
      err.textContent = "";
    };
    if (!raw.length) gl.insertAdjacentHTML("beforeend", `<div class="empty">No defined names</div>`);
    const rows = raw.map((n) => {
      const row = document.createElement("div");
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", "false");
      row.dataset.testid = n.recent ? "goto-recent" : "goto-option";
      if (n.recent) row.dataset.ref = n.ref;
      else row.dataset.name = n.name;
      const nm = document.createElement("span");
      nm.textContent = n.recent ? n.ref : n.sheet != null ? `${n.name} (${n.scope})` : n.name;
      row.append(nm);
      if (!n.recent) {
        const rf = document.createElement("span");
        rf.className = "r";
        rf.textContent = n.ref;
        row.append(rf);
      }
      row.addEventListener("click", () => select(row, n));
      row.addEventListener("dblclick", () => dlg.querySelector(".ok").click());
      gl.appendChild(row);
      return row;
    });
    gl.addEventListener("keydown", (e) => {
      const at = rows.findIndex((r) => r.getAttribute("aria-selected") === "true");
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const to = Math.max(0, Math.min(rows.length - 1, at + (e.key === "ArrowDown" ? 1 : -1)));
        if (rows[to]) {
          select(rows[to], raw[to]);
          rows[to].scrollIntoView({ block: "nearest" });
        }
      } else if (e.key === "Enter") {
        e.preventDefault();
        dlg.querySelector(".ok").click();
      }
    });
    input.addEventListener("input", () => {
      err.textContent = "";
      rows.forEach((r) => r.setAttribute("aria-selected", "false"));
    });
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        dlg.querySelector(".ok").click();
      }
    });
    dlg.querySelector("[data-testid=goto-cancel]").addEventListener("click", () => dlg.close());
    // Special… closes Go To and opens Go To Special, as Excel does.
    let special = false;
    dlg.querySelector("[data-testid=goto-special]").addEventListener("click", () => {
      special = true;
      dlg.close();
    });
    dlg.querySelector(".ok").addEventListener("click", async () => {
      const text = input.value.trim();
      if (!text) {
        err.textContent = "Reference isn't valid.";
        input.focus();
        return;
      }
      const release = holdForGrid(dlg);
      try {
        await navigate(el, "host-goto", text, text, "go-to");
      } catch (e) {
        // Excel keeps the dialog open and says why.
        void release(false);
        err.textContent = cleanMessage(e);
        input.focus();
        input.select();
        return;
      }
      dlg.close();
      await done; // the sheet has the focus back
      await release(true);
    });
    input.focus();
    await done;
    if (special) await openSpecial(el);
  }

  const openSpecial = async (el) => (await import("./xlsx-special.js")).openSpecial(el);
  // Find & Select's own entries are Go To Special with its choice made (Excel's "All" for formats and validation).
  const SELECT_BY = {
    "home.select-comments": { type: "notes" },
    "home.select-conditional": { type: "conditionalFormats" },
    "home.select-constants": { type: "constants" },
    "home.select-formulas": { type: "formulas" },
    "home.select-validation": { type: "dataValidation" },
  };

  // F5 and Ctrl+G, in the capture phase: before the grid, the input proxy, the hotkey table and the browser's reload.
  el.addEventListener(
    "keydown",
    (e) => {
      const go = e.key === "F5" ? !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey : (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "g";
      if (!go) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      void openGoTo().catch((error) => el._emitError(error));
    },
    true,
  );

  // The ▾ button (`data-a="name-list"`) and the ribbon's Go To are shell actions the engine does not know.
  const inner = el.shellAction.bind(el);
  el.shellAction = async (op, arg = "") => {
    if (op === "name-list") {
      await openList();
      return { ui: null };
    }
    if (op === "cmd" && arg === "home.go-to") {
      await openGoTo();
      return { ui: null };
    }
    if (op === "cmd" && arg === "home.go-to-special") {
      if (!editing()) await openSpecial(el);
      return { ui: null };
    }
    if (op === "cmd" && SELECT_BY[arg]) {
      if (!editing()) await (await import("./xlsx-special.js")).runSpecial(el, SELECT_BY[arg]);
      return { ui: null };
    }
    return inner(op, arg);
  };
}
