// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { _setup } from "../lazy/pptx-slideshow.js";

const { setupFrom, nextShown, following } = _setup;
const show = (count, setup, hidden = []) => ({ count, hidden: new Set(hidden), setup: setupFrom(setup, count) });

describe("PowerPoint Set Up Slide Show in the player", () => {
  it("reads the setup from the chrome or the engine the same way", () => {
    // Catches: the chrome's 1-based `from`/`to` and the engine's `range` pair read differently, a kiosk that does
    // not loop, or a range covering every slide treated as a limit.
    assert.deepEqual(setupFrom({ kind: "kiosk", from: 2, to: 4, timings: true }, 6), {
      kind: "kiosk", loop: true, timings: true, animations: true, range: [1, 3],
    });
    assert.deepEqual(setupFrom({ kind: "speaker", range: [2, 4], loop: false, animations: false }, 6).range, [1, 3]);
    assert.equal(setupFrom({ from: 1, to: 6 }, 6).range, null, "every slide is no range");
    assert.deepEqual(setupFrom({ from: 5, to: 99 }, 6).range, [4, 5], "clamped to the deck");
    assert.equal(setupFrom({ kind: "cinema" }, 3).kind, "speaker");
    assert.equal(setupFrom(null, 3).timings, true);
  });

  it("stays inside the slide range and loops round it", () => {
    // Catches: the show running past the set-up range, the end screen after the last slide of a looping show, a
    // loop landing on a hidden slide, or a looping one-slide show restarting itself forever.
    const s = show(6, { from: 2, to: 4 });
    assert.equal(nextShown(s, 1, 1), 2);
    assert.equal(nextShown(s, 3, 1), -1, "slide 4 is the range's last");
    assert.equal(nextShown(s, 1, -1), -1, "slide 2 is the range's first");
    assert.equal(following(s, 3), -1, "no loop: the end screen");
    const loop = show(6, { from: 2, to: 4, loop: true }, [1]);
    assert.equal(following(loop, 3), 2, "round to the first shown slide of the range");
    const kiosk = show(3, { kind: "kiosk" });
    assert.equal(following(kiosk, 2), 0);
    assert.equal(following(show(1, { loop: true }), 0), -1);
    // Outside the range (From Current Slide), the whole deck.
    assert.equal(nextShown(s, 4, 1), 5);
  });
});
