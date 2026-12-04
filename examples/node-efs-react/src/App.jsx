// SPDX-License-Identifier: MIT
import { useEffect, useState } from "react";
import { NitroViewer } from "@nitro-xml/react";

const SERVER = import.meta.env.VITE_RANGE_SERVER ?? "http://127.0.0.1:4580";
const NAME = "cells_100k.xlsx";
const CHUNK = 64 * 1024;

/** Reads the whole document with HEAD + sequential Range requests (no range source in the viewer yet). */
async function fetchByRanges(url) {
  const head = await fetch(url, { method: "HEAD" });
  if (!head.ok) throw new Error(`HEAD ${head.status}`);
  if (head.headers.get("accept-ranges") !== "bytes") throw new Error("server does not accept ranges");
  const size = Number(head.headers.get("content-length"));
  const etag = head.headers.get("etag");
  const out = new Uint8Array(size);
  let requests = 0;
  for (let at = 0; at < size; at += CHUNK) {
    const end = Math.min(at + CHUNK, size) - 1;
    const res = await fetch(url, { headers: { Range: `bytes=${at}-${end}`, "If-Range": etag } });
    if (res.status !== 206) throw new Error(`range ${at}-${end}: ${res.status}`);
    out.set(new Uint8Array(await res.arrayBuffer()), at);
    requests += 1;
  }
  return { bytes: out, size, requests };
}

export function App() {
  const [doc, setDoc] = useState(null);
  const [status, setStatus] = useState("loading");

  useEffect(() => {
    fetchByRanges(`${SERVER}/${NAME}`).then(setDoc, (err) => setStatus(`error:${err.message}`));
  }, []);

  return (
    <div style={{ fontFamily: "system-ui, sans-serif", padding: 16 }}>
      <h1>Nitro XML · Node range server + React</h1>
      <div data-testid="status">
        {status} · bytes={doc?.size ?? 0} · requests={doc?.requests ?? 0}
      </div>
      <div style={{ height: 520, border: "1px solid #ccc", marginTop: 12 }}>
        {doc && (
          <NitroViewer
            file={doc.bytes}
            fileName={NAME}
            mode="embedded"
            onReady={() => setStatus("ready")}
            onError={(err) => setStatus(`error:${err.message}`)}
            style={{ height: "100%" }}
          />
        )}
      </div>
    </div>
  );
}
