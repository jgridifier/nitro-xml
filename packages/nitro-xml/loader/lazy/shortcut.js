// SPDX-License-Identifier: MIT
export async function matchShortcut(ev, mac) {
// The shortcut table exists only once the editor chrome is unlocked (worker `er`, after the first paint). An early
// Ctrl+S was matched against nothing and dropped (#771): run the first tick if it has not run, then wait for `er`.
if (!this._ro) {
this._eArmed || (await this.tick());
await this._eP;
}
const msg = await this._request("match-shortcut", () => {
this._worker.postMessage({
type: "match-shortcut",
key: ev.key || "",
code: ev.code || "",
ctrl: !!ev.ctrlKey,
meta: !!ev.metaKey,
alt: !!ev.altKey,
shift: !!ev.shiftKey,
mac: !!mac,
});
});
try {
return JSON.parse(msg.result || "{}");
} catch {
return {};
}
}
