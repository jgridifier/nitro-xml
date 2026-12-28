// SPDX-License-Identifier: MIT
// Pointer, key and wheel forwarding. Loaded after connect; the surface and first paint do not need it.
import { EventKind as EK, KeyId } from "../events.js";
const bound = new WeakSet();
export function bindInput(el) {
// Runs on every connect; an element that moved in the page already has its listeners, and a second set would send each key twice.
if (bound.has(el._v)) return;
bound.add(el._v);
import("./sr-live.js").then((m) => m.attach(el)).catch((e) => el._emitError(e));
const keys = (e) => ({
shiftKey: !!e.shiftKey,
ctrlKey: !!e.ctrlKey,
altKey: !!e.altKey,
metaKey: !!e.metaKey,
});
// Bit 4 of a pointer event's modifiers tells the engine the page runs on macOS (Option copies there, Command stops snapping).
el._nxMacModifier = /mac|iphone|ipad|ipod/i.test((navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "") ? 16 : 0;
const p = (t) => (e) => {
if (!el._d) return;
const r = el._pr();
el._d.pushEvent({
kind: EK.Pointer,
time_ms: performance.now(),
x: e.clientX - r.left,
y: e.clientY - r.top,
type: t,
button: e.button,
buttons: e.buttons,
mods: el._nxMacModifier,
...keys(e),
});
if (t === 0 && el._v && el._v !== el) {
el._v.focus();
try {
el._v.setPointerCapture(e.pointerId);
} catch {
/* capture is optional */
}
}
el._tick();
};
const t = el._v;
// pptx: capture. At the target, capture listeners run first, so the press is queued before any bubble-phase handler
// (pptx-caret) sends a shell action that flushes the queue; otherwise that action's frame misses the press.
t.addEventListener("pointerdown", p(0), el.localName === "nitro-pptx");
t.addEventListener("pointermove", p(1));
t.addEventListener("pointerup", p(2));
const keyEv = (type) => (e) => {
if (!el._d) return;
const id = KeyId[e.key];
if (!id) return;
const corner = e.key === "Home" || e.key === "End";
if (corner && !((e.ctrlKey || e.metaKey) && el.localName === "nitro-xlsx")) return;
const arrow = e.key.indexOf("Arrow") === 0 || e.key === "PageUp" || e.key === "PageDown";
if (arrow && /nitro-(pptx|docx)/.test(el.localName)) return;
// Excel's Alt+Shift+Right / Left (Group, Ungroup) is a command for the shell's key handler, not a longer selection.
if (e.altKey && e.shiftKey && !e.ctrlKey && !e.metaKey && (id === KeyId.ArrowLeft || id === KeyId.ArrowRight) && el._readonly === false && !el.shadowRoot?.querySelector(".xfb-editing")) return e.preventDefault();
const selectAll = (e.ctrlKey || e.metaKey) && (e.key === "a" || e.key === "A");
// Ctrl+A, Ctrl+arrows and Ctrl+Home / End in a cell being edited (or just opened by a character) act on its text: the shell's
// key handler sends them to the editor. Here they would select cells, or be lost.
if ((e.ctrlKey || e.metaKey) && ((arrow && !e.key.startsWith("Page")) || selectAll || corner) && el.localName === "nitro-xlsx" && (el.shadowRoot?.querySelector(".xfb-editing") || el._nxGridSel?.opening())) return e.preventDefault();
// So is a plain arrow: it enters what was typed, moves the caret or points a formula, in order with the keys around it.
if (el._nxGridSel?.editorArrow(e)) return e.preventDefault();
if (arrow || selectAll || corner) {
e.preventDefault();
e.stopPropagation();
}
el._d.pushEvent({
kind: EK.Keyboard,
time_ms: performance.now(),
key_id: id,
code_id: 0,
type,
...keys(e),
});
if (!type) el._tick();
};
t.addEventListener("keydown", keyEv(0));
t.addEventListener("keyup", keyEv(1));
t.addEventListener(
"wheel",
(e) => {
if (!el._d) return;
el._wp && e.preventDefault();
const r = el._pr();
el._d.pushEvent({
kind: EK.Wheel,
time_ms: performance.now(),
x: e.clientX - r.left,
y: e.clientY - r.top,
dx: e.deltaX,
dy: e.deltaY,
});
el._tick();
},
{ passive: !el._wp },
);
}
