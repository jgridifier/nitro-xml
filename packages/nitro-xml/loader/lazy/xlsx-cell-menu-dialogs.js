// SPDX-License-Identifier: MIT
// What the cell right-click menu's last rows open (#1248), lazy: off the eager budget. The engine owns every rule:
// `host-autocomplete` lists the Pick From Drop-down List entries, `host-name-defaults` and `host-link` say what the
// New Name and Hyperlink dialogs open with, and `defineName`, `setHyperlink` and `removeHyperlink` are the edit
// commands (one undo step each; a refusal comes back with Excel's words and is shown in the dialog).
import { hostAction } from "./autofilter.js";
import { markEdited } from "./ribbon/dirty.js";
import { cleanMessage, edited, focusGrid, openDialog, runEdit } from "./xlsx-dialog-kit.js";
import { alertBox, goTo } from "./xlsx-names.js";

const coded = (code, message) => Object.assign(new Error(message), { code });
const quoteSheet = (s) => "'" + s.replace(/'/g, "''") + "'";
/** One edit finished: repaint, tell the host, count it as activity for the unsaved-changes tracker. */
const finished = (el) => {
  edited(el);
  markEdited(el);
};

// ---- Pick From Drop-down List… (and Alt+Down) ----

/**
 * The distinct text of the column block around the active cell, in a list under the cell. Arrow keys, Home and End
 * move, Enter or a click picks (one undo step), Escape, Tab or a press outside closes. The list wears the data
 * validation dropdown's look (`nx-dv-list`, styled by xlsx-validation.js).
 */
export async function openPickList(el) {
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v || !el.document) return;
  if (el._nxPickList) el._nxPickList.close(false);
  const grid = el._nxGridSel;
  if (grid) await grid.settled();
  const at = await hostAction(el, "host-autocomplete");
  const box = (grid && grid.activeBox()) || v.getBoundingClientRect();
  const vr = v.getBoundingClientRect();
  const list = document.createElement("div");
  list.className = "nx-dv-list";
  list.dataset.nxUi = "";
  list.dataset.testid = "pick-list";
  list.setAttribute("role", "listbox");
  list.setAttribute("aria-label", "Pick from drop-down list");
  list.tabIndex = -1;
  const add = (text, disabled) => {
    const o = document.createElement("div");
    o.setAttribute("role", "option");
    o.id = `nx-pk-o${list.children.length}`;
    o.dataset.testid = "pick-option";
    if (disabled) o.setAttribute("aria-disabled", "true");
    o.textContent = text;
    list.appendChild(o);
  };
  at.items.forEach((t) => add(t, false));
  if (!at.items.length) add("No entries", true);
  list.style.cssText = `display:block;min-width:${Math.round(box.width)}px;left:${Math.round(box.left - vr.left)}px;top:${Math.round(box.bottom - vr.top)}px`;
  let hi = 0;
  const mark = (i) => {
    const opts = [...list.children];
    hi = Math.max(0, Math.min(opts.length - 1, i));
    opts.forEach((o, k) => o.setAttribute("aria-selected", String(k === hi)));
    opts[hi].scrollIntoView({ block: "nearest" });
    list.setAttribute("aria-activedescendant", opts[hi].id);
  };
  const away = (e) => {
    if (!e.composedPath().includes(list)) close(false);
  };
  const close = (refocus) => {
    if (!list.isConnected) return;
    document.removeEventListener("pointerdown", away, true);
    list.remove();
    if (el._nxPickList === handle) el._nxPickList = null;
    if (refocus) focusGrid(el);
  };
  const handle = { close };
  const pick = async (i) => {
    const text = at.items[i];
    close(true);
    if (text === undefined) return;
    try {
      await runEdit(el, { command: "setCellInput", sheet: at.sheet, row: at.row, col: at.col, text });
      finished(el);
    } catch (e) {
      el._emitError(e);
    }
  };
  // The grid captures the pointer on pointerdown (selection drag): a press on the list is the list's.
  for (const t of ["pointerdown", "mousedown"]) {
    list.addEventListener(t, (e) => {
      e.preventDefault();
      e.stopPropagation();
    });
  }
  list.addEventListener("click", (e) => {
    const i = [...list.children].indexOf(e.target.closest("[role=option]"));
    if (i >= 0) void pick(i);
  });
  list.addEventListener("keydown", (e) => {
    const k = e.key;
    if (k === "ArrowDown" && !e.altKey) mark(hi + 1);
    else if (k === "ArrowUp" && !e.altKey) mark(hi - 1);
    else if (k === "Home") mark(0);
    else if (k === "End") mark(list.children.length - 1);
    else if (k === "Enter") void pick(hi);
    else if (k === "Escape" || k === "Tab" || (e.altKey && (k === "ArrowUp" || k === "ArrowDown"))) close(true);
    else return;
    e.preventDefault();
    e.stopPropagation();
  });
  v.appendChild(list);
  el._nxPickList = handle;
  document.addEventListener("pointerdown", away, true);
  mark(0);
  list.focus({ preventScroll: true });
}

// ---- Define Name… ----

/** Excel's New Name dialog: Name, Scope, Comment, Refers to. A refusal is shown in it and the dialog stays open. */
export async function openDefineName(el) {
  const grid = el._nxGridSel;
  if (grid) await grid.settled();
  let d;
  try {
    d = await hostAction(el, "host-name-defaults");
  } catch (e) {
    await alertBox(el, "New Name", cleanMessage(e));
    return;
  }
  const { dlg, done } = openDialog(el, {
    testid: "new-name-dialog",
    title: "New Name",
    html: `<label>Name:<input type="text" spellcheck="false" autocomplete="off" data-testid="new-name-name"></label>
<label>Scope:<select data-testid="new-name-scope"></select></label>
<label>Comment:<textarea rows="3" maxlength="255" data-testid="new-name-comment"></textarea></label>
<label>Refers to:<input type="text" spellcheck="false" autocomplete="off" data-testid="new-name-refers"></label>
<p class="err" role="alert" data-testid="new-name-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="new-name-ok">OK</button><button type="button" data-testid="new-name-cancel">Cancel</button></div>`,
  });
  const q = (id) => dlg.querySelector(`[data-testid=new-name-${id}]`);
  const [name, scope, comment, refers, err] = ["name", "scope", "comment", "refers", "error"].map(q);
  name.value = d.name || "";
  refers.value = d.refersTo;
  scope.append(new Option("Workbook", ""));
  d.sheets.forEach((s, i) => scope.append(new Option(s, String(i))));
  const ok = async () => {
    const spec = { command: "defineName", name: name.value, formula: refers.value.trim().replace(/^=/, "") };
    if (scope.value !== "") spec.localSheet = Number(scope.value);
    if (comment.value) spec.comment = comment.value;
    try {
      await runEdit(el, spec);
    } catch (e) {
      // Excel says why and leaves the dialog up.
      err.textContent = cleanMessage(e);
      name.focus();
      return;
    }
    finished(el);
    dlg.close();
  };
  q("ok").addEventListener("click", ok);
  q("cancel").addEventListener("click", () => dlg.close());
  for (const input of [name, refers]) {
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        void ok();
      }
    });
    input.addEventListener("input", () => (err.textContent = ""));
  }
  name.focus();
  name.select();
  await done;
}

// ---- Link… / Edit Link… / Open Link / Remove Link ----

const A1 = /^\$?[A-Za-z]{1,3}\$?\d+(:\$?[A-Za-z]{1,3}\$?\d+)?$/;

/** Excel's Insert / Edit Hyperlink dialog over the three kinds of link the editor keeps. */
export async function openLinkDialog(el) {
  const grid = el._nxGridSel;
  if (grid) await grid.settled();
  const info = await hostAction(el, "host-link");
  const link = info.link;
  const place = link && link.location ? /^(?:'((?:[^']|'')+)'|([^'!]+))!(.+)$/.exec(link.location) : null;
  const kind0 = !link ? "web" : link.location ? "place" : /^mailto:/i.test(link.address) ? "email" : "web";
  const { dlg, done } = openDialog(el, {
    testid: "link-dialog",
    title: link ? "Edit Hyperlink" : "Insert Hyperlink",
    html: `<div class="bar" role="radiogroup" aria-label="Link to">
<label style="display:flex;gap:6px;align-items:center"><input type="radio" name="lk" value="web" data-testid="link-kind-web">Existing File or Web Page</label>
<label style="display:flex;gap:6px;align-items:center"><input type="radio" name="lk" value="place" data-testid="link-kind-place">Place in This Document</label>
<label style="display:flex;gap:6px;align-items:center"><input type="radio" name="lk" value="email" data-testid="link-kind-email">E-mail Address</label>
</div>
<label>Text to display:<input type="text" data-testid="link-text"></label>
<label>ScreenTip text:<input type="text" maxlength="255" data-testid="link-tip"></label>
<div data-pane="web"><label>Address:<input type="text" spellcheck="false" autocomplete="off" data-testid="link-address"></label></div>
<div data-pane="place" hidden><label>Sheet:<select data-testid="link-sheet"></select></label><label>Type the cell reference:<input type="text" spellcheck="false" autocomplete="off" data-testid="link-cell"></label></div>
<div data-pane="email" hidden><label>E-mail address:<input type="text" spellcheck="false" autocomplete="off" data-testid="link-email"></label></div>
<p class="err" role="alert" data-testid="link-error"></p>
<div class="foot"><button type="button" data-testid="link-remove" hidden>Remove Link</button><button type="button" class="ok" data-testid="link-ok">OK</button><button type="button" data-testid="link-cancel">Cancel</button></div>`,
  });
  const q = (id) => dlg.querySelector(`[data-testid=link-${id}]`);
  const [text, tip, address, sheet, cell, email, err] = ["text", "tip", "address", "sheet", "cell", "email", "error"].map(q);
  info.sheets.forEach((s, i) => sheet.append(new Option(s, String(i))));
  const shownText = info.text || "";
  text.value = shownText;
  tip.value = (link && link.tooltip) || "";
  if (link && link.address) {
    if (kind0 === "email") email.value = link.address.replace(/^mailto:/i, "");
    else address.value = link.address;
  }
  sheet.value = String(info.sheet);
  cell.value = "A1";
  if (place) {
    const name = place[1] ? place[1].replace(/''/g, "'") : place[2];
    const at = info.sheets.findIndex((s) => s.toLowerCase() === name.toLowerCase());
    if (at >= 0) sheet.value = String(at);
    cell.value = place[3];
  } else if (link && link.location) cell.value = link.location;
  const kinds = [...dlg.querySelectorAll("input[name=lk]")];
  const show = () => {
    const kind = kinds.find((r) => r.checked).value;
    for (const pane of dlg.querySelectorAll("[data-pane]")) pane.hidden = pane.dataset.pane !== kind;
    err.textContent = "";
    return kind;
  };
  kinds.find((r) => r.value === kind0).checked = true;
  kinds.forEach((r) => r.addEventListener("change", show));
  show();
  const remove = q("remove");
  remove.hidden = !link;
  remove.addEventListener("click", async () => {
    try {
      await removeLink(el);
    } catch (e) {
      err.textContent = cleanMessage(e);
      return;
    }
    dlg.close();
  });
  const ok = async () => {
    const kind = show();
    const spec = { command: "setHyperlink", sheet: info.sheet, row: info.row, col: info.col, tooltip: tip.value };
    if (text.value !== shownText) spec.text = text.value;
    if (kind === "web") spec.address = address.value;
    else if (kind === "email") spec.address = email.value.trim() ? `mailto:${email.value.trim()}` : "";
    else {
      const ref = cell.value.trim();
      // A cell reference is on the chosen sheet; anything else (a defined name, a `Sheet!ref`) goes as typed.
      spec.location = A1.test(ref) ? `${quoteSheet(info.sheets[Number(sheet.value)])}!${ref}` : ref;
    }
    try {
      await runEdit(el, spec);
    } catch (e) {
      err.textContent = cleanMessage(e);
      return;
    }
    finished(el);
    dlg.close();
  };
  q("ok").addEventListener("click", ok);
  q("cancel").addEventListener("click", () => dlg.close());
  for (const input of [text, tip, address, cell, email]) {
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        void ok();
      }
    });
  }
  (kind0 === "email" ? email : kind0 === "place" ? cell : address).focus();
  await done;
}

/** Open Link: web and e-mail addresses open in a new window without an opener; a place in this workbook is gone to. */
export async function openLink(el, link) {
  if (link.address) {
    if (!/^(https?|mailto):/i.test(link.address)) {
      throw coded("link_scheme_blocked", "This link cannot be opened here: only web and e-mail addresses open from the sheet.");
    }
    window.open(link.address, "_blank", "noopener");
    return;
  }
  if (!link.location) throw coded("link_empty", "This link has no address to open.");
  try {
    await goTo(el, link.location);
  } catch (e) {
    // Excel's message box for a place that is not there.
    await alertBox(el, "Hyperlink", cleanMessage(e));
  }
}

/** Remove Link: the link goes, the cell keeps its text. */
export async function removeLink(el) {
  const info = await hostAction(el, "host-link");
  await runEdit(el, { command: "removeHyperlink", sheet: info.sheet, row: info.row, col: info.col });
  finished(el);
}

// ---- Paste Special… ----

// Excel's dialog: what each choice is called, its letter, and the engine's mode for it.
const PASTE_KINDS = [
  ["all", "All", "A"],
  ["formulas", "Formulas", "F"],
  ["values", "Values", "V"],
  ["formats", "Formats", "T"],
  ["comments", "Comments and Notes", "C"],
  ["validation", "Validation", "N"],
  ["noBorders", "All except borders", "x"],
  ["columnWidths", "Column widths", "w"],
  ["formulasNumberFormats", "Formulas and number formats", "r"],
  ["valuesNumberFormats", "Values and number formats", "u"],
];
const PASTE_OPERATIONS = [
  ["none", "None", "o"],
  ["add", "Add", "d"],
  ["subtract", "Subtract", "S"],
  ["multiply", "Multiply", "M"],
  ["divide", "Divide", "i"],
];
/** What a paste of plain text can be. */
const TEXT_KINDS = ["all", "formulas", "values"];
const underlined = (label, key) => {
  const i = label.indexOf(key);
  return `${label.slice(0, i)}<u>${key}</u>${label.slice(i + 1)}`;
};
const choice = (group, [id, label, key], on) =>
  `<label class="ps-c"><input type="radio" name="ps-${group}" value="${id}" data-key="${key.toLowerCase()}" data-testid="paste-special-${group === "op" ? "op-" : ""}${id}"${on ? " checked" : ""}><span>${underlined(label, key)}</span></label>`;

/** Excel's Paste Special: what to paste, an operation with the values that are there, Skip blanks, Transpose, Paste Link. */
export async function openPasteSpecial(el) {
  const clip = el._nxClip;
  const kind = clip ? clip.kind() : "text";
  const { dlg, done } = openDialog(el, {
    testid: "paste-special-dialog",
    title: "Paste Special",
    html: `<style>.ps-g{border:0;margin:0 0 10px;padding:0;display:grid;grid-template-columns:1fr 1fr;grid-auto-flow:column;gap:2px 16px}.ps-g legend{font-weight:600;padding:0 0 4px}.xg-rd .ps-c{display:flex;gap:6px;align-items:center;min-height:24px}.xg-rd .ps-c:has(:disabled){opacity:.55}.ps-foot{justify-content:flex-start!important}.ps-foot .sp{flex:1}</style>
<fieldset class="ps-g" style="grid-template-rows:auto repeat(5,auto)" aria-label="Paste"><legend>Paste</legend>${PASTE_KINDS.map((k, i) => choice("kind", k, i === 0)).join("")}</fieldset>
<fieldset class="ps-g" style="grid-template-rows:auto repeat(3,auto)" aria-label="Operation"><legend>Operation</legend>${PASTE_OPERATIONS.map((k, i) => choice("op", k, i === 0)).join("")}</fieldset>
<div class="ps-g" style="grid-template-rows:auto"><label class="ps-c"><input type="checkbox" data-key="b" data-testid="paste-special-skip-blanks"><span>Skip <u>b</u>lanks</span></label><label class="ps-c"><input type="checkbox" data-key="e" data-testid="paste-special-transpose"><span>Transpos<u>e</u></span></label></div>
<div class="foot ps-foot"><button type="button" data-key="l" data-testid="paste-special-link">Paste <u>L</u>ink</button><span class="sp"></span><button type="button" class="ok" data-testid="paste-special-ok">OK</button><button type="button" data-testid="paste-special-cancel">Cancel</button></div>`,
  });
  dlg.style.width = "min(440px,calc(100vw - 24px))";
  const q = (id) => dlg.querySelector(`[data-testid=paste-special-${id}]`);
  const picked = (group) => dlg.querySelector(`input[name=ps-${group}]:checked`).value;
  // What the copied cells cannot be pasted as is there, greyed, as in Excel.
  const { needsFormulas } = await import("./xlsx-paste-modes.js");
  for (const r of dlg.querySelectorAll("input[name=ps-kind]")) {
    r.disabled = kind === "text" ? !TEXT_KINDS.includes(r.value) : kind === "array" && r.value !== "all" && needsFormulas(r.value);
  }
  const ops = [...dlg.querySelectorAll("input[name=ps-op]")];
  const show = () => {
    const mode = picked("kind");
    const numbers = kind === "cells" ? needsFormulas(mode) || mode.startsWith("values") : kind === "array" && mode.startsWith("values");
    for (const r of ops) r.disabled = r.value !== "none" && !numbers;
    if (!numbers) ops[0].checked = true;
    q("skip-blanks").disabled = kind === "text";
    q("link").disabled = kind === "text";
  };
  show();
  let chosen = null;
  const ok = () => {
    const mode = picked("kind");
    const transpose = q("transpose").checked;
    // Text has the plain pastes only, by their names.
    if (kind === "text" || (kind === "array" && mode === "all")) chosen = transpose ? "transpose" : mode;
    else chosen = { mode, transpose, operation: picked("op"), skipBlanks: q("skip-blanks").checked };
    // The dialog's plain choices are the menu's: they keep the Paste Options button.
    if (typeof chosen === "object" && !transpose && !chosen.skipBlanks && chosen.operation === "none" && !["comments", "validation", "columnWidths"].includes(mode)) chosen = mode;
    dlg.close();
  };
  q("ok").addEventListener("click", ok);
  q("link").addEventListener("click", () => {
    chosen = "link";
    dlg.close();
  });
  q("cancel").addEventListener("click", () => dlg.close());
  dlg.addEventListener("change", show);
  dlg.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.target.closest("button")) {
      e.preventDefault();
      return void ok();
    }
    // The underlined letters, alone or with Alt.
    if (e.ctrlKey || e.metaKey || !/^(Key[A-Z])$/.test(e.code || "")) return;
    const hit = dlg.querySelector(`[data-key=${e.code.slice(3).toLowerCase()}]:not(:disabled)`);
    if (!hit) return;
    e.preventDefault();
    hit.focus();
    hit.click();
  });
  dlg.querySelector("input[name=ps-kind]:checked").focus();
  await done;
  if (chosen && clip) await clip.pasteSpecial(chosen);
}
