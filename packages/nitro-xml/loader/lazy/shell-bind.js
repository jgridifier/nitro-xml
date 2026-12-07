// SPDX-License-Identifier: MIT
// Existing shell keyboard/chrome handlers, loaded before the first document opens.
import { applyChromePatch } from "./chrome-patch.js";
export function bindShell() {
const g = (o, a) => this.shellAction(o, a || "");
const ch = this._ch;
ch.onclick = (e) => {
const b = e.target.closest && e.target.closest("[data-a]");
if (!b) return;
const run = g(b.dataset.a, b.dataset.g);
// Like Office's message bar, dismissing the repair notice hands focus back to the document.
if (b.dataset.a == "repair-dismiss") Promise.resolve(run).then(() => this._v && this._v.focus({ preventScroll: true }));
};
// The chrome is rebuilt now and then (the editor chrome loads right after open). A press that straddles a rebuild
// loses its click (the pressed button is gone, so no engine sends one): run the action on release instead.
let dn;
ch.onpointerdown = (e) => {
dn = e.target.closest && e.target.closest("[data-a]");
};
ch.onpointerup = (e) => {
const d = dn;
dn = null;
const b = e.target.closest && e.target.closest("[data-a]");
if (d && !d.isConnected && b && b.dataset.a == d.dataset.a && b.dataset.g == d.dataset.g) ch.onclick({ target: b });
};
ch.oninput = (e) => {
e.target.classList.contains("q") && g("find-query", e.target.value);
};
const mac=typeof navigator!="undefined"&&/mac|iphone|ipad|ipod/i.test((navigator.userAgentData&&navigator.userAgentData.platform)||navigator.platform||"");
this.onkeydown = (e) => {
if (!this._d) return;
const q = e.target.classList.contains("q");
const m = e.ctrlKey || e.metaKey;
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
if (k == "Escape" && this._d.editorKey) return this._d.editorKey(e, mac).then((x) => (x && x.handled ? paintEdit(x) : g("find-close")));
e.preventDefault();
return g(p.slice(i + 1));
}
}
const inFind = (e.composedPath ? e.composedPath() : []).some(
(n) => n.classList && n.classList.contains("q"),
);

if (!this._readonly && (e.ctrlKey || e.metaKey || e.altKey)) {
void this._d.matchShortcut(e, mac).then((hit) => {
if (hit && (hit.command || hit.action)) {
e.preventDefault();
if (hit.command) {
const run = g("cmd", hit.command);
// Ctrl+Shift+C / Ctrl+Shift+V (Format Painter): a refusal reaches the host and the painter's message.
if (/^home\.format-/.test(hit.command)) run.then((r) => r && r.pe && this._emitError(Object.assign(new Error(r.pe.message), { code: r.pe.code })), (err) => this._emitError(err));
}
else if (hit.action === "help") g("diagnostics-toggle");
return;
}
if (!inFind && this._d.editorKey) return this._d.editorKey(e, mac).then(paintEdit);
});
return;
}
if (!this._readonly && !inFind && this._d.editorKey) {
void this._d.editorKey(e, mac).then(paintEdit);
}
};
}
