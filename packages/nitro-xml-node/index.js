// SPDX-License-Identifier: MIT
import { createRequire } from "node:module";
import { open as openFile } from "node:fs/promises";
import { readSync } from "node:fs";

const require = createRequire(import.meta.url);

export class NitroError extends Error {
  constructor(code, message) {
    super(message);
    this.name = "NitroError";
    this.code = code;
  }
}

// Thin wrapper: the WASM engine owns all parsing; these are the host's positional reads.
function fileSource(handle, size) {
  return {
    size: () => size,
    read(offset, length) {
      const buf = new Uint8Array(length);
      let got = 0;
      while (got < length) {
        const n = readSync(handle.fd, buf, got, length - got, offset + got);
        if (n === 0) throw new NitroError("source_read", `short read at ${offset + got}`);
        got += n;
      }
      return buf;
    },
    close: () => handle.close(),
  };
}

async function toSource(source) {
  const path = typeof source === "string" ? source : source?.path;
  if (typeof path === "string") {
    let handle;
    try {
      handle = await openFile(path, "r");
    } catch (e) {
      throw new NitroError("source_read", `open ${path}: ${e.message}`);
    }
    try {
      return { src: fileSource(handle, (await handle.stat()).size), name: path };
    } catch (e) {
      await handle.close();
      throw new NitroError("source_read", `stat ${path}: ${e.message}`);
    }
  }
  if (source && typeof source.read === "function" && typeof source.size === "function") {
    return { src: source, name: "" };
  }
  throw new NitroError("bad_source", "source must be a path, {path} or a RangeSourceLike");
}

function wrap(e) {
  if (e instanceof NitroError) return e;
  if (e && typeof e.code === "string" && typeof e.message === "string") return new NitroError(e.code, e.message);
  return e;
}

export async function open(source, opts = {}) {
  const { src, name } = await toSource(source);
  try {
    const format = opts.format ?? name.split(".").pop().toLowerCase();
    if (!["xlsx", "xlsm", "xltx", "xltm"].includes(format) && !(opts.format === undefined && name === "")) {
      throw new NitroError("unsupported_format", `unsupported format: ${format}`);
    }
    const size = await src.size();
    // The sync core needs sync reads: the source's read() must return bytes, not a promise.
    const stats = { bytesRead: 0 };
    const read = (off, len) => {
      const out = src.read(off, len);
      if (out instanceof Promise) {
        throw new NitroError("source_read", "range source read() must be synchronous for the WASM core");
      }
      stats.bytesRead += out.length;
      return out;
    };
    const { NodeReader } = require("./pkg/nitro_xml_wasm.js");
    let reader;
    try {
      reader = new NodeReader(read, size);
    } catch (e) {
      throw wrap(e);
    }
    return makeDocument(reader, src, stats);
  } catch (e) {
    await src.close?.();
    throw e;
  }
}

function makeDocument(reader, src, stats) {
  let disposed = false;
  const live = () => {
    if (disposed) throw new NitroError("disposed", "document is disposed");
  };
  const call = (fn) => {
    try {
      return fn();
    } catch (e) {
      throw wrap(e);
    }
  };
  return {
    get bytesRead() {
      return stats.bytesRead;
    },
    sheets() {
      live();
      return JSON.parse(reader.sheets());
    },
    readRange(sheet, range) {
      live();
      const idx = typeof sheet === "number" ? sheet : call(() => reader.sheetIndex(sheet));
      return JSON.parse(call(() => reader.readRange(idx, range)));
    },
    async dispose() {
      if (disposed) return;
      disposed = true;
      reader.free();
      await src.close?.();
    },
  };
}
