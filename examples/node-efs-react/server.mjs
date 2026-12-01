// SPDX-License-Identifier: MIT
// Serves a directory (stand-in for an EFS mount) with Range support for the React page.
import http from "node:http";
import { resolve } from "node:path";
import { createRangeHandler } from "@nitro-xml/node";

const root = resolve(process.env.NITRO_DOC_ROOT ?? "docs");
const port = Number(process.env.PORT ?? 4580);
const handler = createRangeHandler({
  root,
  cors: process.env.NITRO_CORS_ORIGIN ?? true,
  authorize: (req, path) => {
    if (!/\.(xlsx|docx|pptx)$/i.test(path)) throw new Error("only OOXML documents are served");
  },
});
http.createServer((req, res) => void handler(req, res)).listen(port, "127.0.0.1", () => {
  console.log(`node-efs-react: serving ${root} on http://127.0.0.1:${port}`);
});
