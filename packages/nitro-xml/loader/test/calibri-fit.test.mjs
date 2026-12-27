// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { calibriFitCss } from "../lazy/calibri-fit.js";

/** A device with these families, each this wide (px) for the sample at 100 px; bold is 5% wider. */
const device = (installed) => (font) => {
  const names = [...font.matchAll(/"([^"]+)"|(monospace|serif)/g)].map((m) => m[1] ?? m[2]);
  const known = { monospace: 5760, serif: 4100, ...installed };
  const w = known[names.find((n) => known[n])];
  return font.startsWith("700") ? w * 1.05 : w;
};

describe("Calibri's width on a device without it", () => {
  it("scales the first installed base to Calibri's width, in four styles", () => {
    // Catches: #1478 and #1480, text drawn in Arial about 8% too wide, so lines wrap and labels break inside a word.
    const css = calibriFitCss(device({ Arial: 4300 }));
    assert.equal(css.match(/@font-face/g).length, 4);
    assert.equal(css.match(/font-family:"Carlito"/g).length, 4);
    assert.match(css, /local\("Arial"\),local\("ArialMT"\).*size-adjust:92\.63%/);
    assert.match(css, /font-weight:700;font-style:italic;src:local\("Arial Bold Italic"\),local\("Arial-BoldItalicMT"\)/);
    // The seat of the text is Calibri's: 75% above the baseline, whatever the scale.
    const [ratio, up] = [/size-adjust:([\d.]+)/, /ascent-override:([\d.]+)/].map((r) => +r.exec(css)[1]);
    assert.ok(Math.abs((ratio * up) / 100 - 75) < 0.02);
  });

  it("leaves a device with Calibri or Carlito, or with no known base, alone", () => {
    // Catches: the real Calibri or Carlito replaced by a scaled Arial.
    assert.equal(calibriFitCss(device({ Calibri: 3983, Arial: 4300 })), "");
    assert.equal(calibriFitCss(device({ Carlito: 3983, Arial: 4300 })), "");
    assert.equal(calibriFitCss(device({})), "");
  });
});
