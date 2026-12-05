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
