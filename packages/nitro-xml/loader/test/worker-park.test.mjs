// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { applyCommandBuffer, Op } from "../apply.js";
import { takePrewarmedWorker } from "../bootstrap.js";
import { createEventCoalescer, EventKind } from "../events.js";
import { patch } from "../lazy/wp.js";

function u32(n) {
  const b = new Uint8Array(4);
  new DataView(b.buffer).setUint32(0, n, true);
  return b;
}
function i32(n) {
  const b = new Uint8Array(4);
  new DataView(b.buffer).setInt32(0, n, true);
  return b;
}
function concat(parts) {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let o = 0;
  for (const p of parts) {
    out.set(p, o);
    o += p.length;
  }
  return out;
}
/** Page line plus a caret whose left edge is `caretX` px. */
function paintedPage(caretX) {
  return concat([
    Uint8Array.of(Op.CreateElement),
    u32(1),
    u32(1),
    u32(0),
    Uint8Array.of(Op.CreateElement),
    u32(2),
    u32(1),
    u32(0),
    Uint8Array.of(Op.SetAttr),
    u32(2),
    u32(2),
    u32(3),
    Uint8Array.of(Op.PlaceBox),
    u32(2),
    i32(caretX),
    i32(20),
    i32(1),
    i32(16),
  ]);
}
function mockElement() {
  return {
    style: {},
    attrs: {},
    children: [],
    setAttribute(k, v) {
      this.attrs[k] = v;
    },
    appendChild(c) {
      this.children.push(c);
      return c;
    },
    replaceChildren() {
      this.children.length = 0;
    },
  };
}

describe("worker park / edit coalesce", () => {
  it("parks one worker and hands it back on takePrewarmedWorker", () => {
    // Catches: remount terminating the worker so React remount pays spin-up again.
    const fake = {
      terminate() {
        this.dead = true;
      },
    };
    takePrewarmedWorker(fake);
    assert.equal(takePrewarmedWorker(), fake);
    assert.equal(takePrewarmedWorker(), null);
  });

  it("patches applyEdit to coalesce setCellInput by cell key", async () => {
    // Catches: typing a cell firing one worker round-trip per keystroke in the same frame.
    if (typeof requestAnimationFrame !== "function") {
      globalThis.requestAnimationFrame = (fn) => setTimeout(fn, 0);
    }
    let calls = 0;
    class FakeDoc {
      applyEdit(spec) {
        calls++;
        return Promise.resolve(spec);
      }
    }
    patch(FakeDoc);
    const d = new FakeDoc();
    const a = d.applyEdit('{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"a"}');
    const b = d.applyEdit('{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"ab"}');
    const [ra, rb] = await Promise.all([a, b]);
    assert.equal(calls, 1);
    assert.equal(ra, rb);
    assert.match(rb, /ab/);
  });

  it("keeps the docx page painted and advances the caret after typing", async () => {
    // Catches: a Word keystroke painting the pre-measure frame and skipping the next tick, so the page stays blank and the caret never moves.
    const prevDocument = globalThis.document;
    globalThis.document = { createElement: () => mockElement() };
    try {
      const strings = { 1: "div", 2: "class", 3: "nxc" };
      class KeyDoc {
        constructor() {
          this._worker = { postMessage() {} };
          this._name = "pages.docx";
          this._root = mockElement();
          this._root.appendChild(mockElement());
          this._nodes = new Map();
          this._strings = strings;
        }
        _request(_type, send) {
          send();
          return Promise.resolve({
            result: "{}",
            commands: new Uint8Array(0),
            layoutCount: 1,
            strings,
          });
        }
        _queueLayout() {}
        tick() {
          applyCommandBuffer(paintedPage(140), {
            root: this._root,
            nodes: this._nodes,
            resolve: (id) => strings[id] || "",
          });
          return Promise.resolve({ ops: [1] });
        }
        editorKey() {
          return Promise.resolve("{}");
        }
        shellAction() {}
        applyEdit() {}
      }
      patch(KeyDoc);
      const d = new KeyDoc();
      const before = 100;
      d._root.children[0].style.left = `${before}px`;
      let recaret = 0;
      d._nxReCaret = () => {
        recaret++;
      };
      await d.editorKey({ key: "Z" }, false);
      await d.tick();
      assert.ok(recaret >= 1, "measured frame did not re-place the caret");
      assert.ok(d._root.children.length > 0, "follow-up frame did not repaint the page");
      const caret = d._root.children.find((el) => el.attrs.class === "nxc");
      assert.ok(caret, "caret missing after typing");
      assert.ok(
        parseFloat(caret.style.left) > before,
        `caret did not advance (${before} -> ${caret.style.left})`,
      );
    } finally {
      globalThis.document = prevDocument;
    }
  });

  it("uses mut-frame for spreadsheet applyEdit when a worker is present", async () => {
    // Catches: xlsx staying on apply+tick (two RTs) after sync/history were fixed —
    // mut-frame must run for spreadsheets too (#341 left them on the slow path).
    let mutOps = 0;
    class FakeDoc {
      applyEdit() {
        return Promise.resolve("direct");
      }
    }
    patch(FakeDoc);
    const d = new FakeDoc();
    d._worker = { postMessage() {} };
    d._request = async (type, send) => {
      if (type === "mut-frame") {
        mutOps++;
        send();
        // No `commands` → skip paintFrame import in wp.js.
        return { type: "mut-frame", result: '{"h":""}' };
      }
      return {};
    };
    const out = await d.applyEdit(
      '{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"z"}',
    );
    assert.equal(mutOps, 1);
    assert.equal(out, '{"h":""}');
  });

  it("keeps xlsx _nxPainted across empty ticks until pending view events", async () => {
    // Catches: host rAF tick clearing _nxPainted after mut-frame so the caller's
    // await tick() rebuilds CellIndex over cells_1m (~90 ms session-p50 outliers).
    let origTicks = 0;
    class SheetDoc {
      constructor() {
        this._name = "cells.xlsx";
      }
      applyEdit() {
        return Promise.resolve("{}");
      }
      tick() {
        origTicks++;
        return Promise.resolve({ ops: [1] });
      }
    }
    patch(SheetDoc);
    const d = new SheetDoc();
    d._nxPainted = 1;
    const a = await d.tick();
    const b = await d.tick();
    assert.deepEqual(a.ops, []);
    assert.deepEqual(b.ops, []);
    assert.equal(d._nxPainted, 1);
    assert.equal(origTicks, 0);
    d._events = { length: 1, flushNow() {} };
    const c = await d.tick();
    assert.equal(origTicks, 1);
    assert.equal(d._nxPainted, 0);
    assert.deepEqual(c.ops, [1]);
  });

  it("repaints an xlsx grid an edit painted once its recalculated values arrive", async () => {
    // Catches: the tick after a background recalculation keeping the grid the edit painted, so the cells that depend
    // on it showed their old values until the next click.
    let origTicks = 0;
    class SheetDoc {
      _name = "cells.xlsx";
      _onMessage() {}
      applyEdit() {}
      tick() {
        origTicks++;
        return Promise.resolve({ ops: [1] });
      }
    }
    patch(SheetDoc);
    const d = new SheetDoc();
    d._nxPainted = 1;
    d._onMessage({ type: "calc", p: -1, r: 0 });
    await new Promise((r) => setTimeout(r));
    assert.equal(origTicks, 0, "nothing calculated: the painted grid stays");
    d._onMessage({ type: "calc", p: -1, r: 1 });
    await new Promise((r) => setTimeout(r));
    assert.equal(origTicks, 1);
  });

  it("repaints an xlsx grid after paste when a flushed pointer event arrives", async () => {
    // Catches: #679 — after a paste the grid stops repainting: the click's pointer
    // event is flushed by the coalescer's rAF before the element's tick rAF runs,
    // so the _nxPainted short-circuit sees an empty pending queue and skips the
    // take-frame even though the worker has un-painted input.
    const prevRaf = globalThis.requestAnimationFrame;
    const prevCancel = globalThis.cancelAnimationFrame;
    const rafQueue = [];
    globalThis.requestAnimationFrame = (fn) => {
      rafQueue.push(fn);
      return rafQueue.length;
    };
    globalThis.cancelAnimationFrame = (id) => {
      rafQueue[id - 1] = null;
    };
    try {
      let origTicks = 0;
      let flushed = 0;
      class SheetDoc {
        constructor() {
          this._name = "sample.xlsx";
          this._events = createEventCoalescer(() => {
            flushed++;
          });
        }
        pushEvent(ev) {
          this._events.push(ev);
        }
        applyEdit() {
          return Promise.resolve("{}");
        }
        tick() {
          origTicks++;
          return Promise.resolve({ ops: [1] });
        }
        editorKey() {
          return Promise.resolve("{}");
        }
        shellAction() {
          return Promise.resolve({});
        }
      }
      patch(SheetDoc);
      const d = new SheetDoc();
      // Settled post-paste state: mut-frame painted the grid, nothing since.
      d._nxPainted = 1;
      d._nxPaintedGen = 0;
      assert.deepEqual((await d.tick()).ops, []);
      assert.equal(origTicks, 0, "empty tick after paste must stay cheap");
      // Click: the element pushes the pointer, then schedules its tick rAF.
      d.pushEvent({
        kind: EventKind.Pointer,
        time_ms: 1,
        x: 10,
        y: 10,
        type: 0,
        button: 0,
        buttons: 1,
      });
      let tickP;
      globalThis.requestAnimationFrame(() => {
        tickP = d.tick();
      });
      // Drain rAFs in scheduling order: coalescer flush first, then the tick.
      while (rafQueue.length) rafQueue.shift()?.();
      await tickP;
      assert.equal(flushed, 1, "pointer event never reached the worker");
      assert.equal(origTicks, 1, "tick short-circuited after a flushed pointer event");
    } finally {
      globalThis.requestAnimationFrame = prevRaf;
      globalThis.cancelAnimationFrame = prevCancel;
    }
  });

  it("repaints an xlsx grid after paste when typing or a ribbon command mutates it", async () => {
    // Catches: #679 — typed values and ribbon edits go into the model after a paste
    // but never appear on screen, because editorKey / shellAction mutate the worker
    // without pushing a coalescer event, so the _nxPainted short-circuit keeps
    // skipping the take-frame. A pure `ui` read must not defeat the short-circuit.
    let origTicks = 0;
    class SheetDoc {
      constructor() {
        this._name = "sample.xlsx";
      }
      applyEdit() {
        return Promise.resolve("{}");
      }
      tick() {
        origTicks++;
        return Promise.resolve({ ops: [1] });
      }
      editorKey() {
        return Promise.resolve("{}");
      }
      shellAction() {
        return Promise.resolve({});
      }
    }
    patch(SheetDoc);
    const d = new SheetDoc();
    d._nxPainted = 1;
    d._nxPaintedGen = 0;
    await d.shellAction("ui");
    assert.deepEqual((await d.tick()).ops, []);
    assert.equal(origTicks, 0, "`ui` must not defeat the short-circuit");
    await d.editorKey({ key: "9" }, false);
    assert.deepEqual((await d.tick()).ops, [1]);
    assert.equal(origTicks, 1, "tick after typing must take a fresh frame");
    d._nxPainted = 1;
    d._nxPaintedGen = d._nxMutGen | 0;
    await d.shellAction("cmd", "home.bold");
    assert.deepEqual((await d.tick()).ops, [1]);
    assert.equal(origTicks, 2, "tick after a ribbon command must take a fresh frame");
  });

  it("waits for in-flight mut-frame before a concurrent tick take-frame", async () => {
    // Catches: element._tick rAF entering origTick while mut-frame prepareFrame
    // is still running (double paint / CellIndex::build on the edit grid).
    let releaseMut;
    const mutGate = new Promise((r) => {
      releaseMut = r;
    });
    let origTicks = 0;
    let mutStarted = 0;
    class SheetDoc {
      constructor() {
        this._name = "cells.xlsx";
      }
      applyEdit() {
        return Promise.resolve("{}");
      }
      tick() {
        origTicks++;
        return Promise.resolve({ ops: [1] });
      }
    }
    patch(SheetDoc);
    const d = new SheetDoc();
    d._worker = { postMessage() {} };
    d._request = async (type, send) => {
      if (type === "mut-frame") {
        mutStarted++;
        send();
        await mutGate;
        d._nxPainted = 1;
        return { type: "mut-frame", result: '{"h":""}' };
      }
      return {};
    };
    const editP = d.applyEdit(
      '{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"z"}',
    );
    // Let the microtask start flush / mut-frame, then overlap a host tick.
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(mutStarted, 1);
    const tickP = d.tick();
    await Promise.resolve();
    assert.equal(origTicks, 0, "tick must not take-frame during mut-frame");
    releaseMut();
    await editP;
    const tickResult = await tickP;
    assert.deepEqual(tickResult.ops, []);
    assert.equal(origTicks, 0);
    assert.equal(d._nxPainted, 1);
  });
});
