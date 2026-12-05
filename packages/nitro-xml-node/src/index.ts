// SPDX-License-Identifier: MIT
import { createHash, createHmac, randomBytes, timingSafeEqual } from "node:crypto";
import { mkdir, rename, rm, writeFile } from "node:fs/promises";
import { basename, extname, resolve } from "node:path";

export type SaveErrorCode =
  | "method_not_allowed"
  | "bad_request"
  | "payload_too_large"
  | "invalid_ooxml"
  | "save_failed"
  | "webhook_signature_missing"
  | "webhook_signature_invalid"
  | "webhook_timestamp_expired";

/** Every failure carries a stable `code`; HTTP handlers map it to a status and a JSON `{code, message}` body. */
export class NitroSaveError extends Error {
  constructor(public readonly code: SaveErrorCode, message: string, public readonly status = 400) {
    super(message);
    this.name = "NitroSaveError";
  }
}

export interface WebhookPayload { file: string; bytes: number; sha256: string; savedAt: string }
export interface WebhookResult { ok: boolean; attempts: number; status?: number; error?: string }
export interface WebhookOptions {
  url: string;
  /** Shared HMAC-SHA256 secret. */
  secret: string | Uint8Array;
  /** Total delivery attempts, 1 to 3 (default 3). Only network errors and 5xx are retried, 250 ms then 500 ms apart. */
  maxAttempts?: number;
  /** Per-attempt timeout (default 5000 ms). */
  timeoutMs?: number;
  /** Called once with the final failure, in addition to it being returned in the response. */
  onError?: (error: NitroSaveError | Error, result: WebhookResult) => void;
  /** Override for tests or proxies (default global `fetch`). */
  fetch?: typeof fetch;
}
export interface SavedFile { name: string; bytes: Uint8Array; sha256: string }
export interface SaveHandlerOptions {
  /** Directory to write into (atomic temp + rename). Exactly one of `root` / `onSave`. */
  root?: string;
  /** Custom sink instead of the filesystem (S3, database...). Throwing yields a 500 `save_failed`. */
  onSave?: (file: SavedFile) => void | Promise<void>;
  /** Upload ceiling in bytes; enforced on Content-Length and again while streaming. */
  maxBytes: number;
  /** Extra validation after the built-in structural check, e.g. {@link coreValidator}. Throw to reject (422). */
  validate?: (bytes: Uint8Array, name: string) => void | Promise<void>;
  webhook?: WebhookOptions;
}

const EXT_MAIN: Record<string, string> = {
  ".docx": "word/document.xml", ".docm": "word/document.xml",
  ".xlsx": "xl/workbook.xml", ".xlsm": "xl/workbook.xml",
  ".pptx": "ppt/presentation.xml", ".pptm": "ppt/presentation.xml",
};

/** Names of the entries in the ZIP central directory. Throws on a malformed archive. */
function zipEntries(b: Uint8Array): Set<string> {
  const v = new DataView(b.buffer, b.byteOffset, b.byteLength);
  let eocd = -1;
  for (let i = b.length - 22; i >= Math.max(0, b.length - 22 - 65535); i--) {
    if (v.getUint32(i, true) === 0x06054b50) { eocd = i; break; }
  }
  if (eocd < 0) throw new Error("not a ZIP archive (no end-of-central-directory record)");
  const count = v.getUint16(eocd + 10, true);
  let p = v.getUint32(eocd + 16, true);
  const names = new Set<string>();
  const dec = new TextDecoder();
  for (let n = 0; n < count; n++) {
    if (p + 46 > b.length || v.getUint32(p, true) !== 0x02014b50) throw new Error("corrupt ZIP central directory");
    const nl = v.getUint16(p + 28, true), xl = v.getUint16(p + 30, true), cl = v.getUint16(p + 32, true);
    if (p + 46 + nl > b.length) throw new Error("corrupt ZIP central directory");
    names.add(dec.decode(b.subarray(p + 46, p + 46 + nl)));
    p += 46 + nl + xl + cl;
  }
  return names;
}

/** Built-in gate: a well-formed ZIP with `[Content_Types].xml` and the main part for the file's extension. */
export function checkOoxmlStructure(bytes: Uint8Array, name: string): void {
  const main = EXT_MAIN[extname(name).toLowerCase()];
  if (!main) throw new NitroSaveError("bad_request", `unsupported file extension: ${extname(name) || "(none)"}`, 400);
  let entries: Set<string>;
  try { entries = zipEntries(bytes); } catch (e) { throw new NitroSaveError("invalid_ooxml", (e as Error).message, 422); }
  for (const need of ["[Content_Types].xml", main]) {
    if (!entries.has(need)) throw new NitroSaveError("invalid_ooxml", `missing package part ${need}`, 422);
  }
}

/** Adapt the Rust core's `inspect_package` (from the `nitro-xml` WASM module) into a `validate` hook. */
export function coreValidator(inspectPackage: (bytes: Uint8Array) => string): (bytes: Uint8Array) => void {
  return (bytes) => {
    try { inspectPackage(bytes); } catch (e) {
      throw new NitroSaveError("invalid_ooxml", `core rejected the package: ${(e as Error)?.message ?? e}`, 422);
    }
  };
}

const sha256 = (b: Uint8Array) => createHash("sha256").update(b).digest("hex");

/** `v1=<hex HMAC-SHA256 of "<timestamp>.<body>">`. */
export function signWebhook(body: string, secret: string | Uint8Array, timestamp: number): string {
  return "v1=" + createHmac("sha256", secret).update(`${timestamp}.${body}`).digest("hex");
}

export interface VerifyOptions { toleranceSeconds?: number; now?: () => number }
/**
 * Verify a webhook delivery. `headers` is a Fetch `Headers` or a plain lower-case record (Express `req.headers`).
 * `body` must be the exact raw request text. Throws {@link NitroSaveError} on a missing/invalid signature or a
 * timestamp outside `toleranceSeconds` (default 300); otherwise returns the parsed payload.
 */
export function verifyWebhook(
  body: string,
  headers: Headers | Record<string, string | string[] | undefined>,
  secret: string | Uint8Array,
  opts: VerifyOptions = {},
): WebhookPayload {
  const get = (k: string): string | undefined => {
    if (typeof (headers as Headers).get === "function") return (headers as Headers).get(k) ?? undefined;
    const v = (headers as Record<string, string | string[] | undefined>)[k];
    return Array.isArray(v) ? v[0] : v;
  };
  const sig = get("x-nitro-signature");
  const ts = Number(get("x-nitro-timestamp"));
  if (!sig || !Number.isFinite(ts)) throw new NitroSaveError("webhook_signature_missing", "missing x-nitro-signature or x-nitro-timestamp", 401);
  const now = (opts.now ?? (() => Date.now()))() / 1000;
  if (Math.abs(now - ts) > (opts.toleranceSeconds ?? 300)) throw new NitroSaveError("webhook_timestamp_expired", "webhook timestamp outside tolerance", 401);
  const want = Buffer.from(signWebhook(body, secret, ts));
  const got = Buffer.from(sig);
  if (want.length !== got.length || !timingSafeEqual(want, got)) throw new NitroSaveError("webhook_signature_invalid", "webhook signature mismatch", 401);
  return JSON.parse(body) as WebhookPayload;
}

async function deliver(w: WebhookOptions, payload: WebhookPayload): Promise<WebhookResult> {
  const max = Math.min(3, Math.max(1, w.maxAttempts ?? 3));
  const f = w.fetch ?? fetch;
  const body = JSON.stringify(payload);
  const result: WebhookResult = { ok: false, attempts: 0 };
  let last: Error | undefined;
  for (let i = 0; i < max; i++) {
    if (i > 0) await new Promise((r) => setTimeout(r, 250 * 2 ** (i - 1)));
    result.attempts++;
    const ts = Math.floor(Date.now() / 1000);
    try {
      const res = await f(w.url, {
        method: "POST",
        headers: { "content-type": "application/json", "x-nitro-timestamp": String(ts), "x-nitro-signature": signWebhook(body, w.secret, ts) },
        body,
        signal: AbortSignal.timeout(w.timeoutMs ?? 5000),
      });
      result.status = res.status;
      if (res.ok) { result.ok = true; delete result.error; return result; }
      result.error = `webhook responded ${res.status}`;
      last = new Error(result.error);
      if (res.status < 500) break; // 4xx will not improve on retry
    } catch (e) {
      last = e as Error;
      result.error = last.message;
    }
  }
  w.onError?.(last!, result);
  return result;
}

async function readLimited(req: Request, max: number): Promise<Uint8Array> {
  const declared = Number(req.headers.get("content-length"));
  if (Number.isFinite(declared) && declared > max) {
    await req.body?.cancel();
    throw new NitroSaveError("payload_too_large", `body exceeds ${max} bytes`, 413);
  }
  if (!req.body) return new Uint8Array(0);
  const chunks: Uint8Array[] = [];
  let total = 0;
  const reader = req.body.getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > max) {
      await reader.cancel();
      throw new NitroSaveError("payload_too_large", `body exceeds ${max} bytes`, 413);
    }
    chunks.push(value);
  }
  const out = new Uint8Array(total);
  let o = 0;
  for (const c of chunks) { out.set(c, o); o += c.byteLength; }
  return out;
}

function safeName(raw: string | null): string {
  const name = raw ? basename(raw.replaceAll("\\", "/")) : "";
  if (!name || name.startsWith(".") || /[\0<>:"|?*]/.test(name) || name.length > 200) {
    throw new NitroSaveError("bad_request", "missing or invalid file name (use ?name= or the x-nitro-filename header)", 400);
  }
  return name;
}

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

/**
 * Framework-agnostic save endpoint: `POST` the raw bytes from `viewer.save()` with `?name=report.xlsx`.
 * 200 `{file, bytes, sha256, savedAt, webhook?}`; errors are `{code, message}` with 400/405/413/422/500.
 * The file is written to a temp name then renamed, so readers never see a partial document.
 */
export function createSaveHandler(opts: SaveHandlerOptions): (req: Request) => Promise<Response> {
  if (!!opts.root === !!opts.onSave) throw new NitroSaveError("bad_request", "provide exactly one of root or onSave", 500);
  if (!(opts.maxBytes > 0)) throw new NitroSaveError("bad_request", "maxBytes must be a positive number", 500);
  const root = opts.root ? resolve(opts.root) : "";
  return async (req) => {
    try {
      if (req.method !== "POST" && req.method !== "PUT") throw new NitroSaveError("method_not_allowed", "use POST or PUT", 405);
      const name = safeName(new URL(req.url, "http://localhost").searchParams.get("name") ?? req.headers.get("x-nitro-filename"));
      const bytes = await readLimited(req, opts.maxBytes);
      checkOoxmlStructure(bytes, name);
      try { await opts.validate?.(bytes, name); } catch (e) {
        if (e instanceof NitroSaveError) throw e;
        throw new NitroSaveError("invalid_ooxml", (e as Error).message, 422);
      }
      const digest = sha256(bytes);
      try {
        if (opts.onSave) await opts.onSave({ name, bytes, sha256: digest });
        else {
          await mkdir(root, { recursive: true });
          const tmp = resolve(root, `.${name}.${randomBytes(6).toString("hex")}.tmp`);
          try { await writeFile(tmp, bytes); await rename(tmp, resolve(root, name)); }
          catch (e) { await rm(tmp, { force: true }); throw e; }
        }
      } catch (e) {
        throw new NitroSaveError("save_failed", `save failed: ${(e as Error).message}`, 500);
      }
      const payload: WebhookPayload = { file: name, bytes: bytes.length, sha256: digest, savedAt: new Date().toISOString() };
      const webhook = opts.webhook ? await deliver(opts.webhook, payload) : undefined;
      return json(200, webhook ? { ...payload, webhook } : payload);
    } catch (e) {
      if (e instanceof NitroSaveError) return json(e.status, { code: e.code, message: e.message });
      throw e;
    }
  };
}
