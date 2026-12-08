// SPDX-License-Identifier: MIT
// The rare parts of a shell action's reply (save, copy, hyperlink). `ShellViewerElement.shellAction` loads this
// chunk only when the reply carries one of them; the reply is already awaited, so no caller sees a new gap.
export async function settle(el, r) {
  if (r.save && !el._readonly && el._d?.save) {
    const bytes = await el.save();
    el.dispatchEvent(new CustomEvent("nitro-save", { detail: bytes, bubbles: !0 }));
    await el._downloadBytes(bytes);
  }
  if (r.c != null) {
    navigator.clipboard && navigator.clipboard.writeText && navigator.clipboard.writeText(r.c);
    el.dispatchEvent(new CustomEvent("nitro-copy", { detail: r.c, bubbles: !0 }));
  }
  if (r.p) {
    (await import("./hyperlink.js")).emit(el, r.p);
  }
}
