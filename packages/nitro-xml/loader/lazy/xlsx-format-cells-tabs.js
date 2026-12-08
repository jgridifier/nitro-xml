// SPDX-License-Identifier: MIT
// Format Cells, Alignment / Font / Fill tabs (#1059), lazy with the dialog. The engine reads the selection and says,
// per property, the value every selected cell shares or `mixed` (`state` of `format-cells`). A mixed field shows
// indeterminate, and only fields the person touched go back in the one `format.apply:` command, as Excel does.

const STYLE = `
.nx-fc-tabs{display:flex;gap:2px;border-bottom:1px solid var(--bd,var(--nx-border,#c8c6c4));margin:0 0 8px}
.nx-fc-tabs [role=tab]{padding:4px 14px;font:inherit;color:inherit;background:transparent;border:1px solid transparent;border-bottom:0;border-radius:4px 4px 0 0;cursor:pointer}
.nx-fc-tabs [role=tab][aria-selected=true]{font-weight:600;background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)));border-color:var(--bd,var(--nx-border,#c8c6c4));margin-bottom:-1px;border-bottom:1px solid var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)))}
.nx-fc-tabs [role=tab]:focus-visible{outline:2px solid var(--acc,var(--nx-accent,#185abd));outline-offset:1px}
.nx-fc-panel{display:grid;gap:8px 16px;grid-template-columns:minmax(0,1fr) minmax(0,1fr);min-height:250px;align-content:start}
.nx-fc-panel[hidden]{display:none!important}
.nx-fc-panel fieldset{margin:0;padding:6px 8px 8px;border:1px solid var(--bd,var(--nx-border,#c8c6c4));display:grid;gap:6px;align-content:start;min-width:0}
.nx-fc-panel legend{padding:0 4px;color:var(--mut,var(--nx-ink-muted,#605e5c))}
.nx-fc-panel label{display:grid;gap:2px}
.nx-fc-panel label.nx-fc-check{display:flex;align-items:center;gap:6px}
.nx-fc-panel :is(input[type=text],input[type=number],select){box-sizing:border-box;width:100%;font:inherit;color:inherit;background:var(--bg,var(--nx-bg,#fff));border:1px solid var(--bd,var(--nx-border,#8a8886));padding:2px 4px}
.nx-fc-sw{display:grid;grid-template-columns:repeat(10,18px);gap:3px}
.nx-fc-sw button{width:18px;height:18px;padding:0;border:1px solid var(--bd,var(--nx-border,#8a8886));cursor:pointer}
.nx-fc-sw button[aria-pressed=true]{outline:2px solid var(--acc,var(--nx-accent,#185abd));outline-offset:1px}
.nx-fc-sw button.nx-fc-none{grid-column:1/-1;width:auto;height:auto;padding:2px 6px;text-align:left;background:var(--bg,var(--nx-bg,#fff));color:inherit;font:inherit}
.nx-fc-prev{display:flex;align-items:center;justify-content:center;min-height:56px;padding:6px;border:1px solid var(--bd,var(--nx-border,#c8c6c4));background:#fff;color:#000;overflow:hidden}
.nx-fc-wide{grid-column:1/-1}
`;

const el = (tag, props = {}, ...kids) => {
  const e = Object.assign(document.createElement(tag), props);
  if (props.testid) e.dataset.testid = props.testid;
  e.append(...kids);
  return e;
};

const H_ALIGN = [
  ["General", null],
  ["Left (Indent)", "left"],
  ["Center", "center"],
  ["Right (Indent)", "right"],
  ["Fill", "fill"],
  ["Justify", "justify"],
  ["Center Across Selection", "centerContinuous"],
  ["Distributed (Indent)", "distributed"],
];
const V_ALIGN = [["Top", "top"], ["Center", "center"], ["Bottom", "bottom"], ["Justify", "justify"], ["Distributed", "distributed"]];
const STYLES = ["Regular", "Italic", "Bold", "Bold Italic"];
const UNDERLINES = [["None", null], ["Single", "single"], ["Double", "double"], ["Single Accounting", "singleAccounting"], ["Double Accounting", "doubleAccounting"]];
const FONTS = ["Calibri", "Arial", "Times New Roman", "Courier New", "Verdana", "Georgia", "Cambria", "Tahoma", "Segoe UI", "Consolas"];
// Excel's Pattern Style list, with the file's name for each; "" is no pattern (a background colour then fills solid).
const PATTERNS = [
  ["", "", "None"],
  ["mediumGray", "", "50% Gray"],
  ["darkGray", "", "75% Gray"],
  ["lightGray", "", "25% Gray"],
  ["gray125", "", "12.5% Gray"],
  ["gray0625", "", "6.25% Gray"],
  ["darkHorizontal", "0deg", "Horizontal Stripe"],
  ["darkVertical", "90deg", "Vertical Stripe"],
  ["darkDown", "45deg", "Reverse Diagonal Stripe"],
  ["darkUp", "135deg", "Diagonal Stripe"],
  ["darkGrid", "grid", "Diagonal Crosshatch"],
  ["darkTrellis", "grid", "Thick Diagonal Crosshatch"],
  ["lightHorizontal", "0deg", "Thin Horizontal Stripe"],
  ["lightVertical", "90deg", "Thin Vertical Stripe"],
  ["lightDown", "45deg", "Thin Reverse Diagonal Stripe"],
  ["lightUp", "135deg", "Thin Diagonal Stripe"],
  ["lightGrid", "grid", "Thin Horizontal Crosshatch"],
  ["lightTrellis", "grid", "Thin Diagonal Crosshatch"],
];
const GRAY = { mediumGray: 50, darkGray: 75, lightGray: 25, gray125: 12.5, gray0625: 6.25 };

/** The dialog's values: what the engine said for each property, and whether the person has changed it. */
export function makeModel(state, palette) {
  const f = {};
  for (const [k, s] of Object.entries(state)) f[k] = s.mixed ? { v: null, mixed: true, touched: false } : { v: s.v, mixed: false, touched: false };
  const fill = state.fill.mixed ? { pattern: "none", background: null, patternColor: null } : state.fill.v;
  return { tab: 0, f, palette, fill: { ...fill, mixed: !!state.fill.mixed, touched: false, gradient: fill.pattern === "gradient" } };
}

const set = (m, k, v) => Object.assign(m.f[k], { v, mixed: false, touched: true });
const argb = (hex) => ({ rgb: "FF" + hex });

/** The `format.apply:` payload (no `numFmt`): only touched fields; `null` when the tabs changed nothing. */
export function specOf(m) {
  const t = (k) => m.f[k].touched;
  const v = (k) => m.f[k].v;
  const font = {};
  const alignment = {};
  if (t("name") && String(v("name")).trim()) Object.assign(font, { name: String(v("name")).trim(), scheme: null });
  if (t("size") && v("size") != null) font.size = v("size");
  if (t("bold") || t("italic")) Object.assign(font, { bold: v("bold") || null, italic: v("italic") || null });
  if (t("underline")) font.underline = v("underline");
  if (t("strike")) font.strike = v("strike") || null;
  if (t("vertAlign")) font.vertAlign = v("vertAlign");
  if (t("color")) font.color = v("color") ? argb(v("color")) : null;
  if (t("horizontal")) alignment.horizontal = v("horizontal");
  if (t("vertical")) alignment.vertical = v("vertical") === "bottom" ? null : v("vertical");
  if (t("indent")) alignment.indent = v("indent") || null;
  if (t("wrapText")) alignment.wrapText = v("wrapText") || null;
  if (t("shrinkToFit")) alignment.shrinkToFit = v("shrinkToFit") || null;
  if (t("textRotation")) alignment.textRotation = v("textRotation") || null;
  const spec = {};
  if (Object.keys(font).length) spec.font = font;
  if (Object.keys(alignment).length) spec.alignment = alignment;
  if (t("merge")) spec.merge = !!v("merge");
  const fl = m.fill;
  if (fl.touched) {
    const solid = !fl.pattern || fl.pattern === "none" || fl.pattern === "solid";
    spec.fill = solid
      ? fl.background ? { type: "pattern", pattern: "solid", fgColor: argb(fl.background) } : { type: "pattern", pattern: "none" }
      : { type: "pattern", pattern: fl.pattern, ...(fl.patternColor && { fgColor: argb(fl.patternColor) }), ...(fl.background && { bgColor: argb(fl.background) }) };
  }
  return Object.keys(spec).length ? spec : null;
}

/** A row of colour swatches: `none` is the first button (No Color / Automatic); `cur` is the pressed hex or null. */
function swatches(m, noneLabel, cur, pick, testid) {
  const box = el("div", { className: "nx-fc-sw", testid });
  const hexes = m.palette.map(([h]) => h);
  const all = cur && !hexes.includes(cur) ? [...m.palette, [cur, "#" + cur]] : m.palette;
  const none = el("button", { type: "button", className: "nx-fc-none", textContent: noneLabel, testid: testid + "-none" });
  none.setAttribute("aria-pressed", String(cur === null));
  none.addEventListener("click", () => pick(null));
  box.append(none);
  for (const [hex, name] of all) {
    const b = el("button", { type: "button", title: name, testid: `${testid}-${hex}` });
    b.style.background = "#" + hex;
    b.setAttribute("aria-label", name);
    b.setAttribute("aria-pressed", String(cur === hex));
    b.addEventListener("click", () => pick(hex));
    box.append(b);
  }
  return box;
}

const field = (legend, ...kids) => el("fieldset", {}, el("legend", {}, legend), ...kids);
const row = (text, input) => el("label", {}, text, input);
const check = (text, input) => el("label", { className: "nx-fc-check" }, input, text);

/** Fill a select: `mixed` adds a blank option so nothing looks chosen. */
function options(select, labels, at, mixed) {
  select.replaceChildren(...labels.map((t, i) => el("option", { value: String(i), textContent: t })));
  if (mixed) select.append(el("option", { value: "-1", textContent: "" }));
  select.value = mixed ? "-1" : String(at);
}

function alignmentPanel(m, redraw) {
  const hSel = el("select", { testid: "fmt-halign" });
  const vSel = el("select", { testid: "fmt-valign" });
  const indent = el("input", { type: "number", min: 0, max: 250, step: 1, testid: "fmt-indent" });
  const wrap = el("input", { type: "checkbox", testid: "fmt-wrap" });
  const shrink = el("input", { type: "checkbox", testid: "fmt-shrink" });
  const merge = el("input", { type: "checkbox", testid: "fmt-merge" });
  const deg = el("input", { type: "number", min: -90, max: 90, step: 1, testid: "fmt-rotation" });
  const stacked = el("input", { type: "checkbox", testid: "fmt-vertical-text" });
  const f = m.f;
  options(hSel, H_ALIGN.map((x) => x[0]), H_ALIGN.findIndex((x) => x[1] === f.horizontal.v), f.horizontal.mixed);
  options(vSel, V_ALIGN.map((x) => x[0]), V_ALIGN.findIndex((x) => x[1] === f.vertical.v), f.vertical.mixed);
  const tri = (box, k) => {
    box.checked = !f[k].mixed && !!f[k].v;
    box.indeterminate = f[k].mixed;
  };
  tri(wrap, "wrapText");
  tri(shrink, "shrinkToFit");
  tri(merge, "merge");
  const rot = f.textRotation;
  const isStacked = !rot.mixed && rot.v === 255;
  stacked.checked = isStacked;
  stacked.indeterminate = rot.mixed;
  deg.value = rot.mixed || isStacked ? "" : String(rot.v > 90 ? 90 - rot.v : rot.v);
  deg.disabled = isStacked;
  indent.value = f.indent.mixed ? "" : String(f.indent.v);
  // Indent applies to left, right and distributed alignment.
  indent.disabled = !f.horizontal.mixed && !["left", "right", "distributed"].includes(f.horizontal.v);
  hSel.addEventListener("change", () => {
    const next = H_ALIGN[Number(hSel.value)][1];
    set(m, "horizontal", next);
    if (!["left", "right", "distributed"].includes(next)) set(m, "indent", 0);
    redraw();
  });
  vSel.addEventListener("change", () => (set(m, "vertical", V_ALIGN[Number(vSel.value)][1]), redraw()));
  indent.addEventListener("input", () => indent.value !== "" && set(m, "indent", Number(indent.value)));
  // Wrap text and Shrink to fit exclude each other, as in Excel.
  wrap.addEventListener("change", () => {
    set(m, "wrapText", wrap.checked);
    if (wrap.checked) set(m, "shrinkToFit", false);
    redraw();
  });
  shrink.addEventListener("change", () => {
    set(m, "shrinkToFit", shrink.checked);
    if (shrink.checked) set(m, "wrapText", false);
    redraw();
  });
  merge.addEventListener("change", () => (set(m, "merge", merge.checked), redraw()));
  // Degrees up are 0..90; below horizontal the file stores 90 plus the degrees down (91..180).
  deg.addEventListener("input", () => {
    if (deg.value === "") return;
    const d = Math.max(-90, Math.min(90, Math.round(Number(deg.value))));
    set(m, "textRotation", d >= 0 ? d : 90 - d);
  });
  stacked.addEventListener("change", () => (set(m, "textRotation", stacked.checked ? 255 : 0), redraw()));
  const panel = el("div", { className: "nx-fc-panel", role: "tabpanel", testid: "fmt-panel-alignment" });
  panel.append(
    field("Text alignment", row("Horizontal:", hSel), row("Indent:", indent), row("Vertical:", vSel)),
    field("Orientation", row("Degrees:", deg), check("Vertical text", stacked)),
    field("Text control", check("Wrap text", wrap), check("Shrink to fit", shrink), check("Merge cells", merge)),
  );
  return panel;
}

function fontPanel(m, redraw) {
  const f = m.f;
  const name = el("input", { type: "text", spellcheck: false, testid: "fmt-font-name" });
  name.setAttribute("list", "nx-fc-fonts");
  const list = el("datalist", { id: "nx-fc-fonts" }, ...FONTS.map((n) => el("option", { value: n })));
  const style = el("select", { size: 4, testid: "fmt-font-style" });
  const size = el("input", { type: "number", min: 1, max: 409, step: 0.5, testid: "fmt-font-size" });
  const under = el("select", { testid: "fmt-underline" });
  const strike = el("input", { type: "checkbox", testid: "fmt-strike" });
  const sup = el("input", { type: "checkbox", testid: "fmt-super" });
  const sub = el("input", { type: "checkbox", testid: "fmt-sub" });
  const preview = el("div", { className: "nx-fc-prev", testid: "fmt-font-preview" }, el("span", { textContent: "AaBbCcYyZz" }));
  style.setAttribute("aria-label", "Font style");
  name.value = f.name.mixed ? "" : f.name.v || "";
  size.value = f.size.mixed || f.size.v == null ? "" : String(f.size.v);
  const styleMixed = f.bold.mixed || f.italic.mixed;
  options(style, STYLES, (f.bold.v ? 2 : 0) + (f.italic.v ? 1 : 0), false);
  if (styleMixed) style.selectedIndex = -1;
  options(under, UNDERLINES.map((x) => x[0]), UNDERLINES.findIndex((x) => x[1] === f.underline.v), f.underline.mixed);
  strike.checked = !f.strike.mixed && !!f.strike.v;
  strike.indeterminate = f.strike.mixed;
  sup.checked = !f.vertAlign.mixed && f.vertAlign.v === "superscript";
  sub.checked = !f.vertAlign.mixed && f.vertAlign.v === "subscript";
  sup.indeterminate = sub.indeterminate = f.vertAlign.mixed;
  const colors = el("div", { testid: "fmt-font-color-box" });
  const drawColors = () =>
    colors.replaceChildren(swatches(m, "Automatic", f.color.mixed ? undefined : f.color.v, (hex) => (set(m, "color", hex), drawColors(), drawPreview()), "fmt-font-color"));
  const drawPreview = () => {
    const s = preview.firstChild.style;
    const v = (k, d) => (f[k].mixed || f[k].v == null ? d : f[k].v);
    s.fontFamily = v("name", "Calibri");
    s.fontSize = Math.min(Number(v("size", 11)), 36) * (96 / 72) + "px";
    s.fontWeight = v("bold", false) ? "700" : "400";
    s.fontStyle = v("italic", false) ? "italic" : "normal";
    const u = v("underline", null);
    s.textDecoration = [u ? "underline" : "", v("strike", false) ? "line-through" : ""].filter(Boolean).join(" ") || "none";
    s.textDecorationStyle = u && u.startsWith("double") ? "double" : "solid";
    s.color = "#" + (v("color", null) || "000000");
    const va = v("vertAlign", null);
    s.verticalAlign = va === "superscript" ? "super" : va === "subscript" ? "sub" : "baseline";
  };
  name.addEventListener("input", () => (set(m, "name", name.value), drawPreview()));
  size.addEventListener("input", () => size.value !== "" && (set(m, "size", Number(size.value)), drawPreview()));
  style.addEventListener("change", () => {
    const i = style.selectedIndex;
    set(m, "bold", i >= 2);
    set(m, "italic", i % 2 === 1);
    drawPreview();
  });
  under.addEventListener("change", () => (set(m, "underline", UNDERLINES[Number(under.value)][1]), redraw()));
  strike.addEventListener("change", () => (set(m, "strike", strike.checked), redraw()));
  // Superscript and Subscript exclude each other.
  sup.addEventListener("change", () => (set(m, "vertAlign", sup.checked ? "superscript" : null), redraw()));
  sub.addEventListener("change", () => (set(m, "vertAlign", sub.checked ? "subscript" : null), redraw()));
  drawColors();
  drawPreview();
  const panel = el("div", { className: "nx-fc-panel", role: "tabpanel", testid: "fmt-panel-font" });
  panel.append(
    field("Font", row("Font:", name), list, row("Font style:", style)),
    field("Size and underline", row("Size:", size), row("Underline:", under)),
    field("Color", colors),
    field("Effects", check("Strikethrough", strike), check("Superscript", sup), check("Subscript", sub)),
    el("div", { className: "nx-fc-wide" }, field("Preview", preview)),
  );
  return panel;
}

/** A CSS picture of a pattern fill: the pattern colour over the background, as close as CSS goes. */
function patternCss(kind, name, fg, bg) {
  if (GRAY[name]) return { backgroundColor: bg, backgroundImage: `linear-gradient(color-mix(in srgb, ${fg} ${GRAY[name]}%, transparent), color-mix(in srgb, ${fg} ${GRAY[name]}%, transparent))` };
  if (kind === "grid") return { backgroundColor: bg, backgroundImage: `repeating-linear-gradient(45deg, ${fg} 0 1px, transparent 1px 5px), repeating-linear-gradient(135deg, ${fg} 0 1px, transparent 1px 5px)` };
  return { backgroundColor: bg, backgroundImage: `repeating-linear-gradient(${kind}, ${fg} 0 1px, transparent 1px 5px)` };
}

function fillPanel(m, redraw) {
  const fl = m.fill;
  const pat = el("select", { testid: "fmt-pattern" });
  const sample = el("div", { className: "nx-fc-prev", testid: "fmt-fill-sample" });
  sample.style.minHeight = "48px";
  const at = fl.mixed ? -1 : Math.max(0, PATTERNS.findIndex((p) => p[0] === fl.pattern));
  options(pat, PATTERNS.map((p) => p[2]), at, fl.mixed && !fl.touched);
  const touch = (patch) => (Object.assign(fl, patch, { touched: true, mixed: false }), redraw());
  const shown = fl.mixed ? undefined : fl.background;
  const bg = swatches(m, "No Color", shown, (hex) => touch({ background: hex }), "fmt-fill-bg");
  const pc = swatches(m, "Automatic", fl.mixed ? undefined : fl.patternColor, (hex) => touch({ patternColor: hex }), "fmt-pattern-color");
  pat.addEventListener("change", () => touch({ pattern: PATTERNS[Number(pat.value)][0] || "none" }));
  const p = PATTERNS.find((x) => x[0] === fl.pattern);
  const patterned = p && p[0] !== "";
  Object.assign(sample.style, { backgroundImage: "none", backgroundColor: fl.background ? "#" + fl.background : "#fff" });
  if (patterned) Object.assign(sample.style, patternCss(p[1], p[0], "#" + (fl.patternColor || "000000"), fl.background ? "#" + fl.background : "#fff"));
  sample.dataset.pattern = patterned ? p[0] : fl.background ? "solid" : "none";
  const note = fl.gradient && !fl.touched ? el("div", { className: "nx-fc-wide", textContent: "This cell has a gradient fill. Choosing a colour or pattern replaces it." }) : null;
  const panel = el("div", { className: "nx-fc-panel", role: "tabpanel", testid: "fmt-panel-fill" });
  panel.append(
    field("Background Color:", bg),
    field("Pattern", row("Pattern Color:", pc), row("Pattern Style:", pat)),
    ...(note ? [note] : []),
    el("div", { className: "nx-fc-wide" }, field("Sample", sample)),
  );
  return panel;
}

/** The tab strip with the Number panel (built by the caller) and the three panels of this file. */
export function buildTabs(m, numberPanel) {
  const names = ["Number", "Alignment", "Font", "Fill"];
  const makers = [null, alignmentPanel, fontPanel, fillPanel];
  const strip = el("div", { className: "nx-fc-tabs", role: "tablist" });
  strip.setAttribute("aria-label", "Format Cells");
  const root = el("div", {}, el("style", { textContent: STYLE }), strip, numberPanel);
  const panels = [numberPanel, null, null, null];
  const show = (i, focus) => {
    m.tab = i;
    tabs.forEach((t, k) => {
      t.setAttribute("aria-selected", String(k === i));
      t.tabIndex = k === i ? 0 : -1;
    });
    panels.forEach((p, k) => (p.hidden = k !== i));
    if (focus) tabs[i].focus();
  };
  const tabs = names.map((n, i) => {
    const b = el("button", { type: "button", role: "tab", textContent: n, testid: "fmt-tab-" + n.toLowerCase() });
    b.addEventListener("click", () => show(i));
    b.addEventListener("keydown", (e) => {
      const to = e.key === "ArrowRight" ? (i + 1) % 4 : e.key === "ArrowLeft" ? (i + 3) % 4 : -1;
      if (to < 0) return;
      e.preventDefault();
      show(to, true);
    });
    return b;
  });
  strip.append(...tabs);
  // A change that affects other controls of its tab draws the tab again, from the model; focus stays on the control.
  const draw = (i) => {
    const old = panels[i];
    const was = old && root.getRootNode().activeElement;
    const keep = was && old.contains(was) ? was.dataset.testid : null;
    const next = makers[i](m, () => draw(i));
    next.hidden = m.tab !== i;
    if (old) old.replaceWith(next);
    else root.append(next);
    panels[i] = next;
    if (keep) next.querySelector(`[data-testid="${keep}"]`)?.focus();
  };
  for (let i = 1; i < 4; i++) draw(i);
  show(m.tab);
  return root;
}
