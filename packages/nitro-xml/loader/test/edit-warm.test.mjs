// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { buildAndPostFrame } from "../lazy/frame-build.js";

const settle = (ms = 30) => new Promise((resolve) => setTimeout(resolve, ms));

/** A deck whose editing takes `slices` warm-up steps; records what the worker did to it. */
function deck(slices, log) {
  let left = slices;
  return {
    __wbg_ptr: 1,
    t: true,
    measureCount: 0,
    outlineCount: 0,
    layoutCount: 0,
    prepareFrame() {},
    takeChromeIfDirty: () => null,
    takeFormulaChromeIfDirty: () => null,
    exportStrings: () => [],
    takeFrameCommands: () => new Uint8Array(0),
    documentFormat: () => "pptx",
    shellAction(op, arg) {
      if (op !== "warm-edit") return "null";
      if (Number(arg) > 0) log.push("slice");
      if (left === 0) return "-1";
      if (Number(arg) > 0) left--;
      return String(100 - left);
    },
    setReadOnly(ro) {
      log.push(ro ? "read-only" : "editing on");
    },
    loadEditorChrome() {
      log.push("chrome");
    },
  };
}

function worker(handled) {
  const posted = [];
  const w = { _pendingEditorChrome: 1, _erOwed: 1, posted, postMessage: (m) => posted.push(m.type) };
  w.onmessage = (ev) => handled.push(ev.data.type);
  return w;
}

/** A pointer batch (events.js layout) with one event of the given pointer type. */
function pointer(type) {
  const u8 = new Uint8Array(4 + 12 + 12);
  u8[2] = 1;
  u8[4] = 2;
  u8[4 + 20] = type;
  return u8;
}

describe("turning editing on for a long deck", () => {
  it("parses in short slices after the first paint and keeps answering the page meanwhile", async () => {
    // Catches: turning editing on in one go right after the first slide, which froze a 4,000-slide deck
    // for seconds (no scrolling, no slide changes) before it would answer anything.
    const log = [];
    const handled = [];
    const w = worker(handled);
    await buildAndPostFrame(deck(5, log), w, { type: "frame" });
    assert.ok(w.posted.includes("ew"), "the page is told editing is warming");
    assert.ok(!w.posted.includes("er"), "not edit-ready before the deck is parsed");
    w.onmessage({ data: { type: "take-frame" } });
    w.onmessage({ data: { type: "events", bytes: pointer(1) } });
    await settle(80);
    assert.deepEqual(handled, ["take-frame", "events"], "frames and pointer moves go through while warming");
    assert.equal(log.filter((s) => s === "slice").length, 6);
    assert.deepEqual(log.slice(-2), ["editing on", "chrome"]);
    assert.equal(w.posted.filter((t) => t === "er").length, 1, "edit-ready once");
  });

  it("finishes at once when the person presses on the page or an edit is waiting", async () => {
    // Catches: a click or an edit during the warm-up waiting for the rest of the slices (never slower than before).
    for (const msg of [{ type: "edit-now" }, { type: "events", bytes: pointer(0) }, { type: "editor-key" }]) {
      const log = [];
      const handled = [];
      const w = worker(handled);
      await buildAndPostFrame(deck(1000, log), w, { type: "frame" });
      w.onmessage({ data: msg });
      await settle(5);
      assert.ok(log.includes("editing on"), `${msg.type} turns editing on now`);
      assert.equal(w.posted.filter((t) => t === "er").length, 1);
      assert.deepEqual(handled, msg.type === "edit-now" ? [] : [msg.type], "edit-now is the worker's own; the rest go on");
      const slices = log.filter((s) => s === "slice").length;
      await settle(30);
      assert.equal(log.filter((s) => s === "slice").length, slices, "no slices after editing is on");
    }
  });

  it("starts a workbook's calculation build before an edit made during the warm-up is handled", async () => {
    // Catches: a cell typed while a big workbook was still warming up being committed before the calculation build
    // had started, so the commit built the whole engine in one stop (seconds) instead of landing at once.
    for (const msg of [{ type: "mut-frame", op: "k", key: "7" }, { type: "events", bytes: pointer(0) }]) {
      const log = [];
      const book = deck(1000, log);
      book.documentFormat = () => "xlsx";
      book.shellOpEdits = () => false;
      book.warmCalc = (ms) => {
        log.push(`calc ${ms}`);
        return 50;
      };
      const w = worker([]);
      w.onmessage = (ev) => log.push(`handled ${ev.data.type}`);
      try {
        await buildAndPostFrame(book, w, { type: "frame" });
        w.onmessage({ data: msg });
        const at = (s) => log.indexOf(s);
        assert.ok(at("editing on") >= 0 && at("calc 0") > at("editing on"), `${msg.type}: ${log.join(", ")}`);
        assert.ok(at(`handled ${msg.type}`) > at("calc 0"), `${msg.type}: the build starts before the edit is handled`);
        assert.equal(typeof w._calcWarmCommit, "function", "a commit is noted by the build");
      } finally {
        // Ends the background build loop and any slices left.
        w._calcWarmRun = null;
        book.__wbg_ptr = 0;
      }
    }
  });

  it("starts a workbook's calculation build in the same step that turns editing on", async () => {
    // Catches: a warm-up that ended by itself leaving the calculation build to a later task, so a commit made right
    // after editing came on built the whole engine in one stop (seconds) instead of landing at once.
    const log = [];
    const book = deck(2, log);
    book.documentFormat = () => "xlsx";
    book.warmCalc = (ms) => {
      log.push(`calc ${ms}`);
      return 50;
    };
    const w = worker([]);
    try {
      await buildAndPostFrame(book, w, { type: "frame" });
      for (let i = 0; i < 50 && !log.includes("chrome"); i++) await settle(5);
      assert.equal(log[log.indexOf("chrome") + 1], "calc 0", log.join(", "));
    } finally {
      w._calcWarmRun = null;
      book.__wbg_ptr = 0;
    }
  });

  it("stops without turning editing on when another file opens", async () => {
    const log = [];
    const w = worker([]);
    await buildAndPostFrame(deck(1000, log), w, { type: "frame" });
    w.onmessage({ data: { type: "open" } });
    await settle();
    assert.ok(!log.includes("editing on"));
    assert.equal(w._editWarm, 0);
    w.onmessage({ data: { type: "edit-now" } });
    assert.ok(!w.posted.includes("error"), "a late edit-now is dropped, not reported");
  });

  it("turns a short deck's editing on straight away", async () => {
    const log = [];
    const w = worker([]);
    await buildAndPostFrame(deck(0, log), w, { type: "frame" });
    assert.ok(!w.posted.includes("ew"));
    assert.deepEqual(log, ["editing on", "chrome"]);
    assert.ok(w.posted.includes("er"));
  });
});
