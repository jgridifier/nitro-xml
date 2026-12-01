// SPDX-License-Identifier: MIT
// Node entry for sheet conversion (#744). Thin wrapper: all logic is the Rust `CsvExport`
// (nitro-xml-xlsx `csv_export`). Not part of the eager browser loader.
import { readFile } from "node:fs/promises";
import { Readable } from "node:stream";

const fail = (code, message, extra) => Object.assign(new Error(message), { code }, extra);

let corePromise = null;
/** Loads and instantiates the WASM core once per process. */
function loadCore() {
  corePromise ??= (async () => {
    const glue = await import("../pkg/nitro_xml_wasm.js");
    const wasm = await readFile(new URL("../pkg/nitro_xml_wasm_bg.wasm", import.meta.url));
    glue.initSync({ module: wasm });
    return glue;
  })();
  return corePromise;
}

async function sourceBytes(source) {
  if (source instanceof Uint8Array) return source;
  if (source instanceof ArrayBuffer) return new Uint8Array(source);
  const path = typeof source === "string" ? source : source && typeof source.path === "string" ? source.path : null;
  if (path === null) {
    throw fail("invalid_argument", "source must be a Uint8Array, ArrayBuffer, a path string or { path }");
  }
  return new Uint8Array(await readFile(path));
}

/**
 * Convert one sheet of an .xlsx to CSV (RFC 4180, CRLF) as a Readable of Buffers.
 * Each `read()` pulls at most one ~64 KiB chunk from the Rust core, so a slow consumer pauses
 * the inflate and parse instead of buffering. Failures destroy the stream with an Error whose
 * `code` is the NitroError code.
 */
export function convert(source, options = {}) {
  const { to, sheet = 0 } = options;
  if (to !== "csv") {
    throw fail("unsupported_conversion", `convert: unsupported target "${to}" (only "csv")`);
  }
  let exp = null;
  let starting = null;
  return new Readable({
    highWaterMark: 64 * 1024,
    read() {
      starting ??= (async () => {
        const [core, bytes] = await Promise.all([loadCore(), sourceBytes(source)]);
        exp = new core.CsvExport(bytes, sheet);
      })();
      starting
        .then(() => {
          if (exp === null) return;
          const chunk = exp.next();
          if (chunk === undefined) {
            exp.free();
            exp = null;
            this.push(null);
          } else {
            this.push(Buffer.from(chunk.buffer, chunk.byteOffset, chunk.byteLength));
          }
        })
        .catch((e) => this.destroy(e));
    },
    destroy(err, cb) {
      if (exp !== null) {
        exp.free();
        exp = null;
      }
      cb(err);
    },
  });
}
