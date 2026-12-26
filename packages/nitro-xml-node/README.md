# @nitro-xml/node

Server side of "view, edit, save" for [Nitro XML](https://github.com/jgridifier/nitro-xml): a save receiver for the bytes
from `viewer.save()` and an HMAC-signed webhook. No dependencies beyond `node:crypto`/`node:fs`.

```js
import { createSaveHandler } from "@nitro-xml/node";

// (req: Request) => Promise<Response>; works in Node 20+, Next/Remix routes, Hono, Workers (use onSave there).
export const save = createSaveHandler({
  root: "/data/docs",            // or onSave({name, bytes, sha256}) for S3/DB
  maxBytes: 50 * 1024 * 1024,
  webhook: { url: "https://app.example/hooks/nitro", secret: process.env.NITRO_HOOK_SECRET },
});
```

Browser: `await fetch("/save?name=" + encodeURIComponent(name), { method: "POST", body: await viewer.save() })`
(`saveAs` from the viewer gives the name and MIME).

## Behaviour

| Step | Failure | Response |
| --- | --- | --- |
| method | not POST/PUT | 405 `method_not_allowed` |
| name (`?name=` or `x-nitro-filename`), basename only, extension docx/xlsx/pptx (+m variants) | missing/invalid | 400 `bad_request` |
| size: `Content-Length` and again while streaming, reading stops at the limit | over `maxBytes` | 413 `payload_too_large` |
| structure: ZIP with `[Content_Types].xml` and the format's main part, then your `validate` hook | not OOXML | 422 `invalid_ooxml` |
| write: temp file then `rename` (atomic) | I/O error | 500 `save_failed` |

Success is `200 {file, bytes, sha256, savedAt, webhook?}`. Errors are `{code, message}`.

The built-in check is structural only. To have the Rust core validate the package, pass its `inspect_package`:
`validate: coreValidator(wasm.inspect_package)` (from the `nitro-xml` WASM module).

## Webhook

`POST` of `{file, bytes, sha256, savedAt}` with headers `x-nitro-timestamp` (unix seconds) and
`x-nitro-signature: v1=<hex>`, the HMAC-SHA256 of `"<timestamp>.<raw body>"`. Retries: at most **3** attempts
(`maxAttempts` can only lower it), 250 ms then 500 ms apart, only for network errors and 5xx; 4xx is not retried.
The final failure is never swallowed: it is returned as `webhook: {ok:false, attempts, status?, error}` in the save response
(the file is still saved) and passed to `webhook.onError`.

Receiver:

```js
import { verifyWebhook } from "@nitro-xml/node";
// raw body text, NOT re-serialised JSON. Throws NitroSaveError (code webhook_signature_*) on failure.
const payload = verifyWebhook(rawBody, req.headers, secret, { toleranceSeconds: 300 });
```

Express: `app.post("/save", express.raw({ type: "*/*", limit: "50mb" }), async (req, res) => { const r = await save(new Request(url, { method: "POST", body: req.body })); res.status(r.status).json(await r.json()); })`.
See `examples/node-efs-react/`. Out of scope: versioning, locking, queueing.

## Headless PDF: `@nitro-xml/node/convert`

```js
import { chromium } from "playwright";
import { toPdf, PdfConvertError } from "@nitro-xml/node/convert";

// Unhinted text keeps the letter spacing even at every zoom of the PDF.
const browser = await chromium.launch({ args: ["--font-render-hinting=none"] });
try {
  const pdf = await toPdf(new Uint8Array(await readFile("report.docx")), { browser, timeoutMs: 60000 });
  await writeFile("report.pdf", pdf);
} catch (e) {
  if (e instanceof PdfConvertError) console.error(e.code, e.message);
  else throw e;
} finally {
  await browser.close();
}
```

`toPdf(bytes, {browser, format?, timeoutMs?, nitroXmlDir?})` resolves with the PDF bytes. The package stays
dependency-free: `browser` is typed structurally (a launched Playwright `Browser`; Puppeteer's works too). Nitro XML
measures text with the browser, so there is no browser-free path; only Chromium has a headless PDF API.

How it works: a loopback HTTP server (127.0.0.1, fixed file whitelist, document served at `/doc`) feeds the `nitro-xml`
package to a fresh page, which opens the bytes and waits for the viewer's explicit print-ready state
(`whenPrintReady()`), then `page.pdf({preferCSSPageSize: true, printBackground: true})`. The browser must be able to
reach 127.0.0.1 on this machine (not a remote browser). `nitro-xml` (with `pkg/` built) is resolved from this package's
location, or pass `nitroXmlDir`. Fonts are the system's; install the fonts your documents use.

Printed: docx, one page per laid-out page at each section's size and orientation, with headers and footers; pptx, one
page per visible slide; xlsx, the active sheet's `_xlnm.Print_Area` (single range) or used range, with pageSetup
orientation and paper size (letter, A4, legal; others fall back to letter), margins and printOptions gridLines/headings
(default off), paginated down then over. Not printed: any chrome, docx comments, pptx hidden slides and notes, xlsx
fit-to-page scaling, header/footer text, print titles, manual page breaks, cell comments.

Security: the conversion server binds 127.0.0.1 on an ephemeral port and serves nothing outside a per-conversion secret
path (`/<32 random bytes, base64url>/...`: the page, the document and the loader files). Any other path, including `/doc`
without the token, is a 404, so another local process or user that finds the port cannot read the document. The server is
closed (and its connections dropped) when the conversion ends, however it ends. The browser still has to reach 127.0.0.1
on the machine running Node; the token is not a substitute for not sharing that browser with untrusted pages.

Every failure rejects with `PdfConvertError` (`code`, never a partial PDF): `bad_argument`, `unsupported_format`,
`over_limit`, `corrupt`, `password_protected`, `timeout`, `nitro_xml_missing`, `browser_error`, `print_failed`, or the
viewer's `print_empty`, `print_too_large` (over 2000 pages), `print_area_unsupported` (multi-range print area),
`print_layout`, `print_timeout`. Example: `examples/pdf-convert/`.
