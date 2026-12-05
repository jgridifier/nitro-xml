// SPDX-License-Identifier: MIT
// Minimal save receiver + webhook consumer using @nitro-xml/node (Node 20+, no framework).
// Run: node server.mjs   then POST bytes to http://localhost:8787/save?name=book.xlsx
import http from "node:http";
import { createSaveHandler, verifyWebhook } from "@nitro-xml/node";

const secret = process.env.NITRO_HOOK_SECRET ?? "dev-secret";
const save = createSaveHandler({
  root: process.env.SAVE_DIR ?? "./saved",
  maxBytes: 50 * 1024 * 1024,
  webhook: { url: "http://localhost:8787/hook", secret, onError: (e) => console.error("webhook failed", e) },
});

http.createServer(async (req, res) => {
  const chunks = [];
  if (req.url?.startsWith("/hook")) {
    for await (const c of req.on("data", () => {})) chunks.push(c);
    try {
      console.log("saved:", verifyWebhook(Buffer.concat(chunks).toString(), req.headers, secret));
      res.writeHead(204).end();
    } catch (e) { res.writeHead(401).end(e.code); }
    return;
  }
  // Node's http request is a stream, so hand it to the Fetch-style handler directly.
  const r = await save(new Request(`http://localhost${req.url}`, { method: req.method, headers: req.headers, body: req.method === "GET" ? undefined : req, duplex: "half" }));
  res.writeHead(r.status, { "content-type": "application/json" }).end(await r.text());
}).listen(8787);
