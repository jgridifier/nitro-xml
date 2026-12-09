// SPDX-License-Identifier: MIT
// Excel's Fill Color and Font Color for the shared colour menu (color-menu.js, #1193). A pick is the command id
// `home.fill-color=<v>` / `home.font-color=<v>` with `<v>` one of `RRGGBB` (saved as `rgb="FFRRGGBB"`), `theme:<N>` or
// `theme:<N>:<tint>` (saved as `theme="N" tint="..."`; N is SpreadsheetML's theme index, which is the grid column:
// 0 Background 1, 1 Text 1, 2 Background 2, 3 Text 2, 4..9 Accent 1..6), `none` (No Fill) or `auto` (Automatic).
// The workbook's ten theme colours arrive on the chrome state as `data-ptheme`. The engine owns the colour and refuses a
// bad value; this file only says which values the menu offers and how a swatch looks.

import { THEME_SLOTS, colorName } from "./color-menu.js";

/** The five rows under the base row, as Excel's own tints per column (the values Excel writes into styles.xml). */
const ACCENT = [0.7999816888943144, 0.5999938962981048, 0.3999755851924192, -0.249977111117893, -0.499984740745262];
const TINTS = [
  [-0.0499893185216834, -0.14999847407452621, -0.249977111117893, -0.34998626667073579, -0.499984740745262], // Background 1
  [0.499984740745262, 0.34998626667073579, 0.249977111117893, 0.14999847407452621, 0.0499893185216834], // Text 1
  [-0.0999786370433668, -0.249977111117893, -0.499984740745262, -0.749992370372631, -0.899990844447157], // Background 2
  ACCENT, // Text 2
  ...Array(6).fill(ACCENT), // Accent 1..6
];

/** A tint as the percent Excel's tooltip names: `Lighter 80%` / `Darker 25%`. */
const how = (t) => `${t > 0 ? "Lighter" : "Darker"} ${Math.round(Math.abs(t) * 100)}%`;
// Excel's tint (-1..1) changes the lightness of the colour in its 0..240 HLS space, in whole numbers. This is the same
// arithmetic the grid painter uses (rs/crates/nitro-xml-xlsx/src/view/tint.rs), so a swatch is the colour that gets painted.
const HLS = 240;
const div = (a, b) => Math.trunc(a / b);
function toHls(r, g, b) {
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = div((max + min) * HLS + 255, 2 * 255);
  if (max === min) return [div(HLS * 2, 3), l, 0];
  const sum = max + min;
  const s = l <= HLS / 2 ? div((max - min) * HLS + div(sum, 2), sum) : div((max - min) * HLS + div(2 * 255 - sum, 2), 2 * 255 - sum);
  const d = (c) => div((max - c) * div(HLS, 6) + div(max - min, 2), max - min);
  let h = r === max ? d(b) - d(g) : g === max ? div(HLS, 3) + d(r) - d(b) : div(2 * HLS, 3) + d(g) - d(r);
  if (h < 0) h += HLS;
  if (h > HLS) h -= HLS;
  return [h, l, s];
}
function hue(n1, n2, h) {
  if (h < 0) h += HLS;
  if (h > HLS) h -= HLS;
  if (h < div(HLS, 6)) return n1 + div((n2 - n1) * h + div(HLS, 12), div(HLS, 6));
  if (h < HLS / 2) return n2;
  if (h < div(HLS * 2, 3)) return n1 + div((n2 - n1) * (div(HLS * 2, 3) - h) + div(HLS, 12), div(HLS, 6));
  return n1;
}
function shade(hex, t) {
  const [r, g, b] = [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16));
  const [h, l0, s] = toHls(r, g, b);
  const l = Math.min(HLS, Math.max(0, t < 0 ? Math.trunc(l0 * (1 + t)) : Math.round(l0 * (1 - t) + HLS * t)));
  const c255 = (v) => Math.min(255, Math.max(0, v));
  let rgb;
  if (s === 0) rgb = Array(3).fill(c255(Math.round((l * 255) / HLS)));
  else {
    const m2 = l <= HLS / 2 ? div(l * (HLS + s) + div(HLS, 2), HLS) : l + s - div(l * s + div(HLS, 2), HLS);
    const m1 = 2 * l - m2;
    rgb = [h + div(HLS, 3), h, h - div(HLS, 3)].map((x) => c255(div(hue(m1, m2, x) * 255 + div(HLS, 2), HLS)));
  }
  return rgb.map((v) => v.toString(16).padStart(2, "0")).join("").toUpperCase();
}

/** The grid: 6 rows of `{ value, hex, name }` per theme column, given the ten base colours. */
export function xlsxGrid(base) {
  const rows = Array.from({ length: 6 }, () => []);
  THEME_SLOTS.forEach(([, label], col) => {
    const hex = base[col];
    const name = colorName(hex);
    rows[0].push({ value: `theme:${col}`, hex, name: `${name}, ${label}` });
    TINTS[col].forEach((t, i) => rows[i + 1].push({ value: `theme:${col}:${t}`, hex: shade(hex, t), name: `${name}, ${label}, ${how(t)}` }));
  });
  return rows;
}

/** The colour a stored choice shows as: a theme choice through the workbook's theme, a hex as it is. */
export function xlsxSwatch(value, base) {
  if (!value || value === "none" || value === "auto") return null;
  if (!value.startsWith("theme:")) return value.replace(/^#/, "").toUpperCase();
  const [, col, t] = value.split(":");
  const hex = base[Number(col)];
  return hex ? (t ? shade(hex, Number(t)) : hex) : null;
}

/**
 * Borders > Line Style: `[file-format style, name, stroke width, dash array, double]`, in Excel's order. The first
 * is the default thin line. A pick is `home.border-line-style=<style>`; plain presets draw with it (Thick and Double
 * presets keep the weight they name).
 */
export const LINE_STYLES = [
  ["thin", "Thin", 1, ""],
  ["hair", "Hair", 0.5, ""],
  ["dotted", "Dotted", 1, "1 2"],
  ["dashed", "Dashed", 1, "4 2"],
  ["dashDot", "Dash Dot", 1, "6 2 1 2"],
  ["dashDotDot", "Dash Dot Dot", 1, "6 2 1 2 1 2"],
  ["medium", "Medium", 2, ""],
  ["mediumDashed", "Medium Dashed", 2, "5 2"],
  ["mediumDashDot", "Medium Dash Dot", 2, "6 2 1 2"],
  ["mediumDashDotDot", "Medium Dash Dot Dot", 2, "6 2 1 2 1 2"],
  ["slantDashDot", "Slanted Dash Dot", 2, "6 2 1 2"],
  ["thick", "Thick", 3, ""],
  ["double", "Double", 1, "", true],
];

export const XLSX_SPEC = {
  kinds: {
    font: { cmd: "home.font-color", label: "Font Color", none: ["Automatic", "color-automatic", "auto"] },
    fill: { cmd: "home.fill-color", label: "Fill Color", none: ["No Fill", "color-no-fill"] },
    /** Borders > Line Color: the same palette; Automatic is the pen's default. */
    border: { cmd: "home.border-color", label: "Line Color", none: ["Automatic", "color-automatic", "auto"] },
    /** Borders > Line Style: a list of line previews, no palette. */
    borderstyle: { cmd: "home.border-line-style", label: "Line Style", lines: LINE_STYLES },
  },
  /** Excel's face buttons start at yellow (Fill) and red (Font). */
  last: { font: "FF0000", fill: "FFFF00" },
  grid: xlsxGrid,
  swatch: xlsxSwatch,
};
