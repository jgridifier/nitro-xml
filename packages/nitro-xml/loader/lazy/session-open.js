// SPDX-License-Identifier: MIT
// Main-thread `openDocument` (the `DocumentSession` path). `session.js` keeps the class; the open sequence loads here
// on the first call, and the caller already awaits it.
import { initCore, getWasmMemory, unsupportedFormatError } from "../bootstrap.js";
import { isSupportedExtension } from "../formats.js";
import { applyFontSourceToHandle } from "../font-source.js";
import { DocumentSession } from "../session.js";
export async function open(bytes, opts) {
  if (opts.name && !isSupportedExtension(opts.name)) {
    throw unsupportedFormatError();
  }
  const { glue, memory } = await initCore();
  const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  const handle = new glue.Handle(u8);
  applyFontSourceToHandle(handle, opts.fontSource);
  if (opts.name) {
    try {
      handle.openDocument(opts.name);
    } catch (e) {
      try { handle.free(); } catch { /* best-effort: the open error is rethrown below and must not be masked */ }
      throw e;
    }
  }
  return new DocumentSession(handle, {
    memory: memory || getWasmMemory(),
    canvas: opts.canvas || null,
    root: opts.root || null,
    name: opts.name || "",
  });
}
