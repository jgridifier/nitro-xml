// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { currentSetup, setupArgs } from "../lazy/ribbon/show-setup-dialog.js";

const chrome = (json) => ({ querySelector: () => (json == null ? null : { dataset: { pshow: JSON.stringify(json) } }) });

describe("PowerPoint Set Up Slide Show dialog", () => {
  it("starts from the deck's saved setup", () => {
    // Catches: the dialog opening on the defaults over a deck saved as a looping kiosk of slides 2 to 4, or failing
    // on a chrome without the setup.
    const cur = currentSetup(chrome({ kind: "kiosk", loop: false, timings: false, animations: false, from: 2, to: 4, count: 6 }));
    assert.deepEqual(cur, { kind: "kiosk", loop: false, timings: false, animations: false, from: 2, to: 4, count: 6 });
    assert.equal(currentSetup(chrome(null)).kind, "speaker");
    assert.equal(currentSetup(chrome({ kind: "theatre" })).kind, "speaker");
  });

  it("sends every choice, and All instead of a range", () => {
    // Catches: a kiosk sent without its loop, a range sent with All picked (the show would stay limited), or the
    // From and To boxes sent as text.
    assert.deepEqual(setupArgs({ kind: "kiosk", loop: false, animations: true, timings: true, all: true, from: "1", to: "6" }), {
      kind: "kiosk", loop: true, animations: true, timings: true, all: true,
    });
    assert.deepEqual(setupArgs({ kind: "speaker", loop: true, animations: false, timings: false, all: false, from: "2", to: "4" }), {
      kind: "speaker", loop: true, animations: false, timings: false, from: 2, to: 4,
    });
  });
});
