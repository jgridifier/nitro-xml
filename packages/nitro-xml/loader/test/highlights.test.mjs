// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  parseHighlightAddress,
  setHighlights,
  addHighlights,
  removeHighlight,
  clearHighlights,
  onReload,
} from "../lazy/host-highlights.js";

describe("host highlights address parsing and lifecycle", () => {
  it("parses A1, A1:B2, quoted sheet names, and drops out-of-bounds or unknown sheets", () => {
    // Catches: invalid sheet prefixes, reversed ranges, or out-of-grid cells (XFE1 / A0) crashing or applying.
    const tabs = [
      { index: 0, name: "Sheet1", active: true },
      { index: 1, name: "My 'Sheet'", active: false },
    ];
    const r1 = parseHighlightAddress("B11:B20", tabs, tabs[0]);
    assert.deepEqual(r1, {
      ok: true,
      sheetIndex: 0,
      sheetName: "Sheet1",
      hasExplicitSheet: false,
      r0: 10,
      c0: 1,
      r1: 19,
      c1: 1,
    });

    const r2 = parseHighlightAddress("'My ''Sheet'''!$G$14:$E$14", tabs, tabs[0]);
    assert.deepEqual(r2, {
      ok: true,
      sheetIndex: 1,
      sheetName: "My 'Sheet'",
      hasExplicitSheet: true,
      r0: 13,
      c0: 4,
      r1: 13,
      c1: 6,
    });

    assert.equal(parseHighlightAddress("Missing!A1", tabs, tabs[0]).ok, false);
    assert.equal(parseHighlightAddress("XFE1", tabs, tabs[0]).ok, false);
    assert.equal(parseHighlightAddress("A0", tabs, tabs[0]).ok, false);
    assert.equal(parseHighlightAddress("A1048577", tabs, tabs[0]).ok, false);
    assert.equal(parseHighlightAddress("1:1", tabs, tabs[0]).ok, false);
  });

  it("drops all items on docx and pptx with the phase 2 reason", async () => {
    // Catches: docx/pptx elements throwing or silently dropping without the documented phase 2 reason.
    for (const localName of ["nitro-docx", "nitro-pptx"]) {
      const el = { localName };
      const res = await setHighlights(el, [
        { id: "a", range: "B2:C3" },
        { id: "b", range: "A1" },
      ]);
      assert.deepEqual(res, {
        applied: [],
        dropped: [
          { id: "a", reason: "not supported yet (phase 2, #620)" },
          { id: "b", reason: "not supported yet (phase 2, #620)" },
        ],
      });
    }
  });

  it("rejects declaration-injection colors and drops bad items without throwing", async () => {
    // Catches: CSS injection in color or one bad item aborting valid items in the same call.
    let tabs = [
      { index: 0, name: "Sheet1", active: true },
      { index: 2, name: "Sheet2", active: false },
    ];
    const el = {
      localName: "nitro-xlsx",
      shadowRoot: null,
      document: {
        _position: { sheet: 0, scrollLeft: 0, scrollTop: 0, zoom: 100 },
        shellAction: async () => ({ ui: { tabs } }),
      },
    };
    const res = await setHighlights(el, [
      { id: "ok1", range: "B11:B20", label: "1" },
      { id: "badRange", range: "NoSheet!A1" },
      { id: "badColor", range: "A1", color: "red;} body{display:none" },
      { id: "ok2", range: "Sheet2!E14:G14", color: "#0b6e4f", label: "2" },
    ]);
    assert.deepEqual(res.applied, ["ok1", "ok2"]);
    assert.equal(res.dropped.length, 2);
    assert.equal(el._hl.length, 2);

    await addHighlights(el, [{ id: "ok1", range: "C1:C2", label: "updated" }]);
    assert.equal(el._hl.length, 2);
    assert.equal(el._hl[0].range, "C1:C2");

    // Simulate reload where Sheet2 is removed: ok2 is dropped, ok1 survives.
    tabs = [{ index: 0, name: "Sheet1", active: true }];
    await onReload(el);
    assert.deepEqual(
      el._hl.map((h) => h.id),
      ["ok1"],
    );

    assert.equal(await removeHighlight(el, "ok1"), true);
    assert.equal(el._hl.length, 0);
    await clearHighlights(el);
    assert.equal(el._hl.length, 0);
  });
});
