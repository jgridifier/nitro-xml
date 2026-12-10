// SPDX-License-Identifier: MIT
import {
compileWasmModule,
initCore,
unsupportedFormatError,
} from "./bootstrap.js";
import { isSupportedExtension } from "./formats.js";
import { applyFontSourceToHandle } from "./font-source.js";
let handle = null;
let glue = null;
let chain = Promise.resolve();
let _isDirty = false;
function unlockChrome(op) {
if (op !== undefined && !handle.shellOpEdits(op)) return;
_isDirty = true;
if (!self._pendingEditorChrome) return;
self._pendingEditorChrome = 0;
handle.setReadOnly(false);
handle.loadEditorChrome();
}
self.onmessage = (ev) => {
const msg = ev.data || {};
chain = chain
.then(async () => {
if (self._calcWarmIntent) {
if (msg.type === "editor-key" || msg.type === "mut-frame") self._calcWarmIntent();
if (msg.type === "apply-edit" || (msg.type === "mut-frame" && msg.op !== "k") || /^(Enter|Tab|Delete|Backspace)$/.test(msg.key)) self._calcWarmCommit();
}
switch (msg.type) {
case "prewarm": {
if (msg.module) {
await compileWasmModule(msg.module);
msg.module = null;
}
await initCore();
self.postMessage({type:"ready"});
break;
}
case "open": {
self._calcWarmRun = self._calcWarmCommit = self._calcWarmIntent = self._calcWarmFinish = null;
if (msg.name && !isSupportedExtension(msg.name)) {
throw unsupportedFormatError();
}
self.postMessage({ type: "progress", phase: "init", loaded: 0, total: 4 });
const core = await initCore();
glue = core.glue;
if (handle) {
try {
handle.free();
} catch {/*best-effort*/}
}
_isDirty = false;
self._strs = null;
{
let bytes =
msg.bytes instanceof Uint8Array ? msg.bytes : new Uint8Array(msg.bytes);
msg.bytes = null;
self.postMessage({ type: "progress", phase: "parse", loaded: 1, total: 4 });
handle = new glue.Handle(bytes);
bytes = null;
}
applyFontSourceToHandle(handle, typeof msg.fontSource != "function" ? msg.fontSource : void 0);
self.postMessage({ type: "progress", phase: "fonts", loaded: 2, total: 4 });
await(await import("./lazy/load-fonts.js")).wof(msg);
self._openFrameApplied = false;
self.postMessage({ type: "progress", phase: "layout", loaded: 3, total: 4 });
if (msg.name) {
try {
handle.openDocument(msg.name);
} catch (e) {
try{handle.free()}catch{/*best-effort*/}
handle = null;
throw e;
}
}
handle.setReadOnly(true);
self._pendingEditorChrome = msg.readonly === false ? 1 : 0;
handle.holdRepair(msg.readonly === false);
// `er` is owed to an editable open even if another op unlocks the chrome first.
self._erOwed = self._pendingEditorChrome;
self.postMessage({type:"opened",byteLength:handle.byteLength,format:handle.documentFormat(),t:handle.t!==false});
break;
}
case "events": {
if (!handle) throw new Error("no document");
const n = handle.pushEventBatch(msg.bytes);
self.postMessage({type:"events-acked",count:n});
break;
}
case "take-frame": {
if (!handle) throw new Error("no document");
const { buildAndPostFrame } = await import("./lazy/frame-build.js");
await buildAndPostFrame(handle, self, { type: "frame" });
break;
}
case "mut-frame": {
if (!handle) throw new Error("no document");
{
const op = msg.op || "a";
if (op === "a" || op === "k") unlockChrome();
else unlockChrome(msg.sa || "ui");
let result;
if (op === "a") result = handle.applyEdit(msg.spec || "");
else if (op === "k")
result = handle.editorKey(msg.key||"",!!msg.ctrl,!!msg.meta,!!msg.alt,!!msg.shift,!!msg.mac);
else result = handle.shellAction(msg.sa || "ui", msg.arg || "");
const { buildAndPostFrame } = await import("./lazy/frame-build.js");
await buildAndPostFrame(handle, self, { type: "mut-frame", result });
}
break;
}
case "measure-results":
case "outline-results":
case "layout-results":
if (!handle) throw new Error("no document");
self.postMessage((await import("./lazy/worker-results.js")).results(handle, msg));
break;
case "sa":
if (!handle) throw new Error("no document");
{
const op = msg.op || "ui";
unlockChrome(op);
self.postMessage({type:"sa",result:handle.shellAction(op,msg.arg||"")});
}
break;
case "editor-key":
case "match-shortcut":
case "cell-text":
case "edit-pos":
if (!handle) throw new Error("no document");
if (msg.type === "editor-key") unlockChrome();
{const{v}=await import("./lazy/worker-extra.js");self.postMessage(v(handle,msg));}
break;
case "settle-clock":
if (handle) (await import("./lazy/frame-build.js")).settleClock(handle, self);
break;
case "editor-chrome":
case "host-mode":
if (!handle) throw new Error("no document");
self.postMessage((await import("./lazy/worker-chrome.js")).chrome(handle, msg));
break;
case "original-bytes":
case "save": {
if (!handle) throw new Error("no document");
if (msg.type === "save" && self._calcWarmFinish) await self._calcWarmFinish();
const { postSave } = await import("./lazy/save.js");
postSave(handle, self, msg.type, _isDirty);
break;
}
case "apply-edit":
if (!handle) throw new Error("no document");
unlockChrome();
self.postMessage({type:"apply-edit",result:handle.applyEdit(msg.spec||"")});
break;
case "dispose": {
self._calcWarmRun = self._calcWarmCommit = self._calcWarmIntent = self._calcWarmFinish = null;
self._pendingEditorChrome = 0;
self._erOwed = 0;
_isDirty = false;
if (handle) {
try {
handle.free();
} catch {/*best-effort*/}
handle = null;
}
glue = null;
self.postMessage({type:"disposed"});
break;
}
default:
self.postMessage({ type: "error", message: `unknown message ${msg.type}` });
}
})
.catch((e) => {
self.postMessage({type:"error",code:e&&e.code,limit:e&&e.limit,actual:e&&e.actual,part:e&&e.part,message:(e&&e.message)||String(e)});
});
};
