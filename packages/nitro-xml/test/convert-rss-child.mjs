// SPDX-License-Identifier: MIT
// Child process for convert.test.mjs: converts a workbook to CSV into a discarding sink and prints
// rows, output bytes and peak RSS growth over the post-init baseline (VmHWM from /proc, so the peak
// is process-lifetime, not a sample) next to the budget: 2x sharedStrings size + 64 MiB.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { Writable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { convert } from "../convert/index.js";

const file = process.argv[2];
const hwm = () => Number(/VmHWM:\s+(\d+) kB/.exec(readFileSync("/proc/self/status", "utf8"))[1]) * 1024;

// Size of xl/sharedStrings.xml (uncompressed) from the central directory listing.
const listing = execFileSync("unzip", ["-l", file], { encoding: "utf8" });
const sst = Number(/^\s*(\d+)\s+\S+\s+\S+\s+xl\/sharedStrings\.xml$/m.exec(listing)[1]);

// Warm up: load the WASM core and convert a tiny sheet so baseline includes the module.
await pipeline(convert(new URL("../../../fixtures/generated/xlsx/cells_1k.xlsx", import.meta.url).pathname, { to: "csv" }), new Writable({ write: (_c, _e, cb) => cb() }));
const baseline = hwm();

let bytes = 0;
let lines = 0;
await pipeline(
  convert(file, { to: "csv" }),
  new Writable({
    write(chunk, _enc, cb) {
      bytes += chunk.length;
      for (let i = chunk.indexOf(10); i !== -1; i = chunk.indexOf(10, i + 1)) lines++;
      cb();
    },
  }),
);
const peak = hwm();
console.log(JSON.stringify({ rows: lines, csvBytes: bytes, sharedStringsBytes: sst, baselineBytes: baseline, peakBytes: peak, peakGrowthBytes: peak - baseline, budgetBytes: 2 * sst + 64 * 1024 * 1024 }));
