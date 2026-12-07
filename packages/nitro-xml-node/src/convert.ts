// SPDX-License-Identifier: MIT
// Headless .docx / .xlsx / .pptx to PDF. A browser lays the document out (Nitro XML measures text with the browser),
// so there is no browser-free path: this drives a Chromium page the caller already launched. It serves the
// `nitro-xml` loader and wasm to a fresh page from a loopback HTTP server, opens the bytes, waits for the viewer's
// explicit "print ready" state, and calls `page.pdf()`. No dependency: the browser is typed structurally.
import { randomBytes } from "node:crypto";
import { createServer, type Server } from "node:http";
import { readFile, stat } from "node:fs/promises";
import { createRequire } from "node:module";
import { dirname, join, resolve, sep } from "node:path";
import { zipEntries } from "./zip.js";

/** The part of a Playwright (or Puppeteer) `Page` this uses. */
export interface PdfPageLike {
  goto(url: string, options?: { waitUntil?: "load"; timeout?: number }): Promise<unknown>;
  evaluate(expression: string): Promise<unknown>;
  pdf(options: { preferCSSPageSize?: boolean; printBackground?: boolean }): Promise<Uint8Array>;
  close(): Promise<void>;
}
/** The part of a Playwright (or Puppeteer) `Browser` this uses. The browser must be able to reach 127.0.0.1 on this machine. */
export interface PdfBrowserLike {
  newPage(): Promise<PdfPageLike>;
}

export type PdfFormat = "docx" | "xlsx" | "pptx";

export type PdfConvertCode =
  | "bad_argument"
  | "unsupported_format"
  | "over_limit"
  | "corrupt"
  | "password_protected"
  | "timeout"
  | "nitro_xml_missing"
  | "browser_error"
  | "print_failed";

export interface ToPdfOptions {
  /** A launched Playwright `Browser` (`chromium.launch()`). Puppeteer's `Browser` works too. */
  browser: PdfBrowserLike;
  /** `docx`, `xlsx` or `pptx`. Default: read from the package. */
  format?: PdfFormat;
  /** Whole conversion budget (default 60000 ms). */
  timeoutMs?: number;
  /** Directory of the `nitro-xml` package (with `pkg/` built). Default: resolved from this package's own location. */
  nitroXmlDir?: string;
}

/**
 * Every failure of {@link toPdf}. `code` is one of {@link PdfConvertCode}, or the viewer's own code when it refused
 * to print (`print_empty`, `print_too_large`, `print_area_unsupported`, `print_layout`, ...).
 */
export class PdfConvertError extends Error {
  constructor(public readonly code: PdfConvertCode | (string & {}), message: string, options?: { cause?: unknown }) {
    super(message, options);
    this.name = "PdfConvertError";
  }
}

const MAIN: Record<PdfFormat, string> = { docx: "word/document.xml", xlsx: "xl/workbook.xml", pptx: "ppt/presentation.xml" };
const MIME: Record<string, string> = { ".js": "text/javascript", ".wasm": "application/wasm" };
const SERVED = /^\/nitro-xml\/(index\.js|loader\/.+\.js|pkg\/[\w.-]+\.(js|wasm))$/;

function formatOf(bytes: Uint8Array): PdfFormat {
  let entries: Set<string>;
  try {
    entries = zipEntries(bytes);
  } catch (e) {
    throw new PdfConvertError("unsupported_format", `not an OOXML package: ${(e as Error).message}`, { cause: e });
  }
  const found = (Object.keys(MAIN) as PdfFormat[]).filter((f) => entries.has(MAIN[f]));
  if (found.length !== 1) throw new PdfConvertError("unsupported_format", "the package is not a .docx, .xlsx or .pptx (no single main part)");
  return found[0];
}

async function nitroXmlDir(given: string | undefined): Promise<string> {
  let dir = given;
  if (!dir) {
    try {
      dir = dirname(createRequire(import.meta.url).resolve("nitro-xml/package.json"));
    } catch (e) {
      throw new PdfConvertError("nitro_xml_missing", "the `nitro-xml` package is not installed; install it or pass `nitroXmlDir`", { cause: e });
    }
  }
  const root = resolve(dir);
  try {
    await stat(join(root, "pkg", "nitro_xml_wasm_bg.wasm"));
  } catch (e) {
    throw new PdfConvertError("nitro_xml_missing", `${root} has no pkg/nitro_xml_wasm_bg.wasm (build the wasm package first)`, { cause: e });
  }
  return root;
}

// The page. `defineNitro*` and `initCore` come from the loader; load errors map to the loader's stable codes.
const PAGE = `<!doctype html><meta charset="utf-8"><style>html,body{margin:0}</style><body><script type="module">
window.__nitroPdf = async (tag) => {
  const fail = (code, message) => ({ ok: false, code, message });
  try {
    const L = await import("./nitro-xml/loader/index.js");
    const { errorCode } = await import("./nitro-xml/loader/lazy/load-url.js");
    await L.initCore({ fontSource: false });
    L["defineNitro" + tag[0].toUpperCase() + tag.slice(1)]();
    const buf = await (await fetch("./doc")).arrayBuffer();
    const el = document.createElement("nitro-" + tag);
    el.setAttribute("readonly", "");
    el.style.cssText = "display:block;width:100vw;height:100vh";
    document.body.append(el);
    let late = null;
    el.addEventListener("nitro-error", (e) => { late = late || e.detail; });
    try { await el.loadBuffer(buf, "document." + tag); } catch (e) { return fail(errorCode(e), String((e && e.message) || e)); }
    const r = await el.whenPrintReady();
    if (late) return fail(late.code, late.message);
    return { ok: true, pages: r.pages, notes: r.notes };
  } catch (e) {
    return fail((e && e.code) || "print_failed", String((e && e.message) || e));
  }
};
</script>`;

// Every path lives under a per-conversion secret (`/<token>/...`), so another local process or user that finds the
// port cannot read the document: anything else is a 404.
function serve(root: string, doc: Uint8Array): Promise<{ server: Server; url: string }> {
  const token = randomBytes(32).toString("base64url");
  const prefix = `/${token}`;
  const server = createServer((req, res) => {
    const full = new URL(req.url ?? "/", "http://localhost").pathname;
    const path = full === prefix || full.startsWith(`${prefix}/`) ? full.slice(prefix.length) || "/" : null;
    const send = (status: number, type: string, body: string | Uint8Array) => {
      res.writeHead(status, { "content-type": type, "cache-control": "no-store" });
      res.end(body);
    };
    if (path === null) return send(404, "text/plain", "not found");
    if (req.method !== "GET") return send(405, "text/plain", "method not allowed");
    if (path === "/") return send(200, "text/html", PAGE);
    if (path === "/doc") return send(200, "application/octet-stream", doc);
    const file = SERVED.test(path) ? resolve(root, path.slice("/nitro-xml/".length)) : null;
    if (!file || !file.startsWith(root + sep)) return send(404, "text/plain", "not found");
    readFile(file).then(
      (b) => send(200, MIME[path.slice(path.lastIndexOf("."))] ?? "application/octet-stream", b),
      () => send(404, "text/plain", "not found"),
    );
  });
  return new Promise((ok, no) => {
    server.once("error", no);
    server.listen(0, "127.0.0.1", () => ok({ server, url: `http://127.0.0.1:${(server.address() as { port: number }).port}${prefix}/` }));
  });
}

/**
 * Convert a .docx, .xlsx or .pptx to PDF with the caller's Chromium. Resolves with the PDF bytes, or rejects with a
 * {@link PdfConvertError}; there is never a partial result. docx pages keep each section's size and orientation, pptx
 * prints one page per visible slide, xlsx prints the active sheet's print area (or used range).
 */
export async function toPdf(bytes: Uint8Array, options: ToPdfOptions): Promise<Uint8Array> {
  const { browser, timeoutMs = 60000 } = options;
  if (!(bytes instanceof Uint8Array) || bytes.length === 0) throw new PdfConvertError("bad_argument", "`bytes` must be a non-empty Uint8Array");
  if (!browser || typeof browser.newPage !== "function") throw new PdfConvertError("bad_argument", "`browser` must be a launched Playwright or Puppeteer Browser");
  if (!(timeoutMs > 0) || !Number.isFinite(timeoutMs)) throw new PdfConvertError("bad_argument", "`timeoutMs` must be a positive number");
  const format = options.format ?? formatOf(bytes);
  if (!(format in MAIN)) throw new PdfConvertError("bad_argument", `unknown format "${String(format)}"`);
  const root = await nitroXmlDir(options.nitroXmlDir);
  const { server, url } = await serve(root, bytes);
  let page: PdfPageLike | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const work = (async () => {
    try {
      page = await browser.newPage();
    } catch (e) {
      throw new PdfConvertError("browser_error", `the browser could not open a page: ${(e as Error).message}`, { cause: e });
    }
    let out: { ok: boolean; code?: string; message?: string };
    try {
      await page.goto(url, { waitUntil: "load", timeout: timeoutMs });
      out = (await page.evaluate(`window.__nitroPdf(${JSON.stringify(format)})`)) as typeof out;
    } catch (e) {
      throw new PdfConvertError("browser_error", `the page failed: ${(e as Error).message}`, { cause: e });
    }
    if (!out || out.ok !== true) throw new PdfConvertError(out?.code || "print_failed", out?.message || "the viewer did not report a result");
    try {
      return new Uint8Array(await page.pdf({ preferCSSPageSize: true, printBackground: true }));
    } catch (e) {
      throw new PdfConvertError("browser_error", `the browser could not print to PDF: ${(e as Error).message}`, { cause: e });
    }
  })();
  const deadline = new Promise<never>((_, no) => {
    timer = setTimeout(() => no(new PdfConvertError("timeout", `no PDF within ${timeoutMs} ms`)), timeoutMs);
  });
  let failure: unknown;
  try {
    return await Promise.race([work, deadline]);
  } catch (e) {
    failure = e;
    throw e;
  } finally {
    clearTimeout(timer);
    // Closing the page ends `work` if the deadline won; its own rejection is then the timeout already being thrown.
    work.catch(() => undefined);
    let closeError: unknown;
    try {
      await page?.close();
    } catch (e) {
      closeError = e;
    }
    server.closeAllConnections();
    await new Promise<void>((done) => server.close(() => done()));
    if (closeError && !failure) throw new PdfConvertError("browser_error", `the page could not be closed: ${(closeError as Error).message}`, { cause: closeError });
  }
}
