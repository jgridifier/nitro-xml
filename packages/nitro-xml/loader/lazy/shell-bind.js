// SPDX-License-Identifier: MIT
// Existing shell keyboard/chrome handlers, loaded before the first document opens.
import { applyChromePatch } from "./chrome-patch.js";
import { offFrame, scopeEvents } from "./frame-scope.js";
import { watchFrame } from "./office-frame.js";
/** Runs on every connect. Resolves once the Office frame is up when the element wants one (`mode="full"`): the open waits for it. */
export function bindShell() {
// Before any other module listens there: keys and clicks on the ribbon are not the document's.
scopeEvents(this.shadowRoot);
const g = (o, a) => this.shellAction(o, a || "");
// A refusal of a key reaches the host (`error` / `nitro-error`); it belongs to that key alone, so nothing else carries it.
const fail = (err) => this._emitError(err);
const ch = this._ch;
ch.onclick = (e) => {
const b = e.target.closest && e.target.closest("[data-a]");
if (!b) return;
// Like Office's message bar, dismissing the repair notice hands focus back to the document.
g(b.dataset.a, b.dataset.g).then(() => b.dataset.a == "repair-dismiss" && this._v && this._v.focus({ preventScroll: true })).catch(fail);
};
ch.oninput = (e) => {
e.target.classList.contains("q") && g("find-query", e.target.value).catch(fail);
};
const mac=typeof navigator!="undefined"&&/mac|iphone|ipad|ipod/i.test((navigator.userAgentData&&navigator.userAgentData.platform)||navigator.platform||"");
this.onkeydown = offFrame((e) => {
if (!this._d) return;
const q = e.target.classList.contains("q");
const m = e.ctrlKey || e.metaKey;
// Typing in a text box or list of a menu or pane over the document is not typing in the document behind it.
const at = e.composedPath?.()[0];
if (!m && !e.altKey && at !== this._nxpTa && /^(INPUT|TEXTAREA|SELECT)$/.test(at?.nodeName) && !ch.contains(at)) return;
let k = (m ? "m" : "") + e.key;
if (q && e.key == "Enter") k = e.shiftKey ? "qSEnter" : "qEnter";
else if (q && e.key == "Escape") k = "qEscape";
const paintEdit = (edit) => {
if (k == "Tab") this._tabFree = !(edit && edit.handled);
if (!edit || !edit.handled) return;
e.preventDefault();
// A commit or cancel often returns only the formula-bar delta (`hf`): without it the bar keeps `.xfb-editing`,
// which the selection code reads as "still editing" and then routes the next pointer press away from the select path.
if (this._ch) applyChromePatch(this._ch, edit);
this._tick();
};
const hkRoot = (ch.querySelector && ch.querySelector("[data-hk]")) || ch.firstElementChild;
for (const p of ((hkRoot && hkRoot.dataset.hk) || "").split("|")) {
const i = p.indexOf(":");
if (p.slice(0, i) === k) {
// An editable pptx/docx keeps arrows for the caret and the shape nudge, even while the chrome still carries the read-only table (it is rebuilt one round trip after the editor opens).
if (this._readonly === false && /^Arrow/.test(k)) break;
if (k == "Escape" && this._d.editorKey) return this._d.editorKey(e, mac).then((x) => (x && x.handled ? paintEdit(x) : g("find-close"))).catch(fail);
e.preventDefault();
return g(p.slice(i + 1)).catch(fail);
}
}
const inFind = (e.composedPath ? e.composedPath() : []).some(
(n) => n.classList && n.classList.contains("q"),
);

// Alt+Enter is a line break in the cell, never a shortcut: it goes to the editor now, in order with the keys typed around it
// (after the async shortcut match below it landed behind the characters typed next).
const lineBreak = e.altKey && !e.ctrlKey && !e.metaKey && e.key == "Enter";
// Selecting, moving and deleting by word in a cell being edited are the editor's keys, never a shortcut: they go to it now.
// Behind the async match below, Ctrl+A landed after the characters typed next, which were then added to the old formula (#1475).
const inCell = (e.ctrlKey || e.metaKey) && !e.altKey && /^(a|Arrow.*|Home|End|Backspace|Delete)$/i.test(e.key) && this.localName === "nitro-xlsx" && (ch.querySelector(".xfb-editing") || this._nxGridSel?.opening());
if (!this._readonly && !lineBreak && !inCell && (e.ctrlKey || e.metaKey || e.altKey)) {
void this._d.matchShortcut(e, mac).then((hit) => {
if (hit && (hit.command || hit.action)) {
e.preventDefault();
if (hit.command) {
const run = g("cmd", hit.command);
// Ctrl+Shift+C / Ctrl+Shift+V (Format Painter): a refusal reaches the host and the painter's message.
// Ctrl+D / Ctrl+R with nothing to fill take the same path: the message box (input-proxy) and the host's error.
// Ctrl+9 / Ctrl+0 (Hide Rows / Columns) and Ctrl+Shift+F (Format Cells) are `format.*`: their refusals take it too.
if (/^(home\.(format-|fill-(down|right|up|left)$)|format\.)/.test(hit.command)) run.then((r) => r && r.pe && this._emitError(Object.assign(new Error(r.pe.message), { code: r.pe.code })), (err) => this._emitError(err));
}
else if (hit.action === "help") g("diagnostics-toggle").catch(fail);
// Ctrl+Shift+U: the same toggle as the formula bar's expand arrow.
else if (hit.action === "formula-expand") g("formula-expand").catch(fail);
return;
}
if (!inFind && this._d.editorKey) return this._d.editorKey(e, mac).then(paintEdit).catch(fail);
});
return;
}
if (!this._readonly && !inFind && this._d.editorKey) {
void this._d.editorKey(e, mac).then(paintEdit).catch(fail);
}
});
return watchFrame(this);
}
