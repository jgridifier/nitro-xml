// SPDX-License-Identifier: MIT
import { test } from "node:test";
import assert from "node:assert/strict";
import { statSync, existsSync, writeFileSync, mkdtempSync, rmSync } from "node:fs";
import { open as openFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { open } from "../index.js";

const root = resolve(import.meta.dirname, "../../..");
const big = join(root, "fixtures/generated/xlsx/cells_1m.xlsx");
const small = join(root, "fixtures/generated/xlsx/cells_1k.xlsx");

test("cells_1m by path: sheets + A1:J20 read < 10% of the file", async () => {
  assert.ok(existsSync(big), "cells_1m.xlsx is on-demand: python3 fixtures/gen/generate.py --id gen-xlsx-cells-1m");
  const size = statSync(big).size;
  const doc = await open(big);
  try {
    const sheets = doc.sheets();
    assert.ok(sheets.length >= 1);
    const grid = doc.readRange(0, "A1:J20");
    assert.equal(grid.length, 20);
    assert.ok(grid.every((r) => r.length === 10));
    assert.ok(grid.flat().some((v) => v !== null));
    assert.ok(doc.bytesRead > 0 && doc.bytesRead < size / 10, `read ${doc.bytesRead} of ${size}`);
  } finally {
    await doc.dispose();
  }
});

test("{path} form and sheet-name lookup match the index read", async () => {
  const doc = await open({ path: small });
  try {
    const [first] = doc.sheets();
    assert.deepEqual(doc.readRange(first.name, "A1:C3"), doc.readRange(0, "A1:C3"));
  } finally {
    await doc.dispose();
  }
});

test("RangeSourceLike source is read positionally and closed on dispose", async () => {
  const h = await openFile(small, "r");
  const { size } = await h.stat();
  let closed = 0;
  const { readSync } = await import("node:fs");
  const doc = await open({
    size: () => size,
    read(off, len) {
      const b = new Uint8Array(len);
      readSync(h.fd, b, 0, len, off);
      return b;
    },
    close: async () => {
      closed++;
      await h.close();
    },
  });
  assert.equal(doc.readRange(0, "A1").length, 1);
  await doc.dispose();
  await doc.dispose();
  assert.equal(closed, 1);
});

// A path-opened document must release its descriptor on dispose and on every error path.
function openFds() {
  return new Set(
    // /proc/self/fd links resolve to the paths we care about.
    require_readdir("/proc/self/fd").map((fd) => safeLink(fd)).filter(Boolean),
  );
}
import { readdirSync, readlinkSync } from "node:fs";
const require_readdir = (p) => readdirSync(p).map((n) => join(p, n));
const safeLink = (p) => {
  try {
    return readlinkSync(p);
  } catch (e) {
    if (e.code === "ENOENT") return null; // the fd readdirSync itself used
    throw e;
  }
};
const holds = (path) => [...openFds()].filter((l) => l === path).length;

test("file handle is closed on dispose", async () => {
  assert.equal(holds(small), 0);
  const doc = await open(small);
  assert.equal(holds(small), 1);
  await doc.dispose();
  assert.equal(holds(small), 0);
});

test("file handle is closed when open fails (corrupt zip) with a typed code", async () => {
  const dir = mkdtempSync(join(tmpdir(), "nitro-node-"));
  const bad = join(dir, "bad.xlsx");
  writeFileSync(bad, Buffer.alloc(4096, 7));
  try {
    await assert.rejects(open(bad), (e) => e.name === "NitroError" && e.code === "zip_eocd_missing");
    assert.equal(holds(bad), 0);
  } finally {
    rmSync(dir, { recursive: true });
  }
});

test("errors carry codes: missing file, unsupported ext, bad range, unknown sheet", async () => {
  await assert.rejects(open(join(tmpdir(), "nope-740.xlsx")), (e) => e.code === "source_read");
  const dir = mkdtempSync(join(tmpdir(), "nitro-node-"));
  try {
    const docx = join(dir, "a.docx");
    writeFileSync(docx, "x");
    await assert.rejects(open(docx), (e) => e.code === "unsupported_format");
    assert.equal(holds(docx), 0);
  } finally {
    rmSync(dir, { recursive: true });
  }
  const doc = await open(small);
  try {
    assert.throws(() => doc.readRange(0, "not a range"), (e) => e.code === "bad_range");
    assert.throws(() => doc.readRange("no such sheet", "A1"), (e) => e.code === "sheet_not_found");
  } finally {
    await doc.dispose();
  }
  assert.throws(() => doc.sheets(), (e) => e.code === "disposed");
});

test("a failing source read surfaces as source_read and closes the source", async () => {
  let closed = false;
  await assert.rejects(
    open({
      size: () => 100_000,
      read() {
        throw new Error("EIO");
      },
      close() {
        closed = true;
      },
    }),
    (e) => e.code === "source_read",
  );
  assert.ok(closed);
});
