# @nitro-xml/node

Server-side helpers for Nitro XML. Currently: `createRangeHandler`.

```js
import http from "node:http";
import { createRangeHandler } from "@nitro-xml/node";

const handler = createRangeHandler({
  root: "/mnt/efs/docs",
  cors: true, // or an origin string; omit for no CORS headers
  authorize: async (req, path) => { if (!(await canRead(req, path))) throw new Error("no"); },
});
http.createServer(handler).listen(4580); // also works as an Express/Fastify raw handler
```

## Behaviour

- `GET`/`HEAD`/`OPTIONS` only (405 otherwise). `Accept-Ranges: bytes`, strong `ETag` (size + mtime), `If-None-Match` → 304, `If-Range` honoured.
- **Range policy:** one range per request → 206. Multi-range or unsatisfiable → **416** with `Content-Range: bytes */size` (no multipart). Malformed `Range` → 400.
- **Paths:** decoded, then rejected with 404 on `..`, NUL, backslash, or when the real path (symlinks resolved) leaves `root`. Nothing is opened before that check.
- **authorize(req, path):** awaited before any filesystem access, with the root-relative POSIX path. Any rejection → 403, empty body.
- **CORS:** with `cors` set, every response carries `Access-Control-Expose-Headers: Content-Range, Content-Length, ETag, Accept-Ranges`; `OPTIONS` answers the preflight.
- Invalid options throw a `TypeError` with `code: "NITRO_NODE_BAD_OPTIONS"`; unexpected I/O errors answer 500 `{"code":"NITRO_NODE_IO"}`.
