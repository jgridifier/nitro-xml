// SPDX-License-Identifier: MIT
// Calibri sets text narrower than the fonts a browser falls back to. On a machine with neither Calibri nor Carlito (its
// free twin with the same widths), and with no web fonts, a line that fits in Office wraps, a label breaks inside a word
// and a full text box runs over what is below it (#1478, #1480). Here "Carlito", which every Calibri stack names next,
// becomes the device's own sans-serif scaled to Calibri's width and seated on its baseline. Nothing is downloaded.

/** What the widths are compared on, and its width in Calibri at 1 px: regular and bold. */
const SAMPLE = "The board reviewed total revenue for the last three quarters and expects growth of 12.5% in 2026";
const CALIBRI = { 400: 39.83056640625, 700: 40.6240234375 };
/** Calibri's ascent, descent and line gap, in em. */
const METRICS = [0.75, 0.25, 0.22];

/** Families to scale, best first, with the full and PostScript names of their bold, italic and bold italic faces. */
const BASES = [
  ["Liberation Sans", "LiberationSans", "Bold", "Italic", "Bold Italic"],
  ["Arial", "Arial", "Bold", "Italic", "Bold Italic", "MT"],
  ["Helvetica Neue", "HelveticaNeue", "Bold", "Italic", "Bold Italic"],
  ["Helvetica", "Helvetica", "Bold", "Oblique", "Bold Oblique"],
  ["Roboto", "Roboto", "Bold", "Italic", "Bold Italic"],
  ["Noto Sans", "NotoSans", "Bold", "Italic", "Bold Italic"],
  ["DejaVu Sans", "DejaVuSans", "Bold", "Oblique", "Bold Oblique"],
];

const localNames = ([full, ps, bold, italic, both, suffix = ""], weight, slanted) => {
  const face = weight === 700 ? (slanted ? both : bold) : slanted ? italic : "";
  if (!face) return [full, ps + suffix, `${full} Regular`, `${ps}-Regular`];
  return [`${full} ${face}`, `${ps}-${face.replace(" ", "")}${suffix}`];
};

/**
 * The `@font-face` rules that make "Carlito" the first installed base scaled to Calibri's width, or "" when Calibri or
 * Carlito is installed, or no base is. `widthOf(font)` is the sample's width in a CSS `font` shorthand at 100 px.
 */
export function calibriFitCss(widthOf) {
  const has = (family) => ["monospace", "serif"].some((other) => Math.abs(widthOf(`100px "${family}", ${other}`) - widthOf(`100px ${other}`)) > 0.5);
  if (has("Calibri") || has("Carlito")) return "";
  const base = BASES.find(([full]) => has(full));
  if (!base) return "";
  let css = "";
  for (const weight of [400, 700]) {
    const ratio = (CALIBRI[weight] * 100) / widthOf(`${weight} 100px "${base[0]}"`);
    if (!(ratio > 0.5 && ratio < 1.5)) return "";
    const pct = (v) => `${(v * 100).toFixed(2)}%`;
    const [up, down, gap] = METRICS.map((m) => pct(m / ratio));
    for (const slanted of [false, true]) {
      const src = localNames(base, weight, slanted).map((n) => `local("${n}")`).join(",");
      css += `@font-face{font-family:"Carlito";font-weight:${weight};font-style:${slanted ? "italic" : "normal"};src:${src};size-adjust:${pct(ratio)};ascent-override:${up};descent-override:${down};line-gap-override:${gap}}\n`;
    }
  }
  return css;
}

let done = false;
/**
 * Once per page, as the first document opens: only where the host turned web fonts off (`fontSource` false or "off") and
 * supplies no Calibri or Carlito itself. With a font service the real Carlito comes from there.
 */
export function fitCalibri(fonts, fontSource) {
  if (done || (fontSource !== false && fontSource !== "off") || typeof document === "undefined" || typeof CSSStyleSheet === "undefined" || !document.adoptedStyleSheets || !document.fonts) return;
  if (fonts?.some((f) => /^\s*(calibri|carlito)\s*$/i.test(f?.family || ""))) return;
  done = true;
  if ([...document.fonts].some((f) => /calibri|carlito/i.test(f.family))) return;
  const canvas = document.createElement("canvas").getContext("2d");
  if (!canvas) return;
  const css = calibriFitCss((font) => {
    canvas.font = font;
    return canvas.measureText(SAMPLE).width;
  });
  if (!css) return;
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(css);
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  // Ask for the two common faces now, so the first page is laid out with them.
  return Promise.all([400, 700].map((weight) => document.fonts.load(`${weight} 16px "Carlito"`)));
}
