// SPDX-License-Identifier: MIT
// Ribbon manifests for the Office-style frame. A control is listed only if it maps to a real
// action: a viewer `shellAction` op (o) or an editor ribbon command id (c, sent as shellAction("cmd", id)).
// Every `c` id below was checked against the engine (the saved bytes change, or copy reads them).
// All caps is a Word command that writes w:caps.
// Delete Table removes the slide table and leaves other shapes.
// Cut, paste, and group rewrite the package; copy only fills the editor clipboard.
// Grow and shrink font, character spacing, character scale, indent, right indent, line spacing,
// paragraph space before and after, paragraph shading, paragraph bottom, top, left, and right borders, double, dashed, and dotted bottom borders, page break before,
// hanging indent, first-line indent, double underline, all caps, hidden text, script, font name,
// Word bullets, insert shape, duplicate,
// delete, align and distribute, z-order (one step and all the way), shape fill, outline, dashed outline, and slide layout are listed
// only after they change the saved package.
//   i icon · l label · t tooltip · o op · a op arg · x op sent while pressed · p toggle · n tab step
//   nf Number format box: its face shows the active cell's format category · c editor cmd id · d diagnostics toggle · s slide-pane toggle (host) · v slide view (host: normal | sorter) · m dropdown entries · r readout
//   g group caption · big: large buttons · rows: stacked small buttons · sm: small button style · gal: named style-gallery tile (label shown, previewed in that style)
import { DEFAULT_FONT_NAMES } from "../font-names.js";
import { COLOR_SCHEMES, FONT_SCHEMES } from "./theme-variants.js";
const it = (c, i, l, t, extra) => ({ c, i, l, t: t || l, ...extra });

const nav = (unit) => ({
  g: unit + "s",
  big: [
    { i: "prev", l: "Previous", t: `Previous ${unit.toLowerCase()}`, o: "nav-prev", n: -1 },
    { r: "nav" },
    { i: "next", l: "Next", t: `Next ${unit.toLowerCase()}`, o: "nav-next", n: 1 },
  ],
});
const find = { g: "Editing", big: [{ i: "find", l: "Find", t: "Find (Ctrl+F)", o: "find-open", a: "dialog", x: "find-close", p: 1 }] };
/** Word's Home > Editing: Find is the find bar, Replace the Find and Replace dialog (`find-replace.js`). */
const FIND_REPLACE = { ...find, big: [...find.big, { i: "replace", l: "Replace", t: "Replace: change text throughout the document (Ctrl+H)", tid: "home.replace", fr: "replace" }] };
/** The chevron half of a split button: opens a menu of this-change / all-changes commands. */
const splitMenu = (id, l, items) => ({ i: "chevDown", l: "", tid: `${id}-options`, o: `${id}-options`, t: `${l} options: this change or all changes`, m: items });
/** Revision count; its label is refreshed from the engine (`rc`). Opens the Reviewing Pane. */
const reviewCount = () => ({ i: "reviewPane", l: "0 changes", t: "Tracked changes: show the Reviewing Pane", rc: 1 });
const menu = (i, l, items, t) => ({ i, l, t: t || l, m: items });
/** Insert > Symbols (#1434): the Symbol dialog (ribbon/symbol-dialog.js) puts the picked character at the caret. */
const SYMBOLS = { g: "Symbols", big: [{ i: "symbol", l: "Symbol", t: "Symbol: insert a character that is not on the keyboard", dlg: "symbol" }] };
/** PowerPoint's Insert > Symbols: Equation (#1441, ribbon/equation-dialog.js) types an equation, or edits the selected one. */
const PPT_SYMBOLS = {
  g: "Symbols",
  big: [{ c: "insert.equation", i: "equation", l: "Equation", t: "Equation: type a mathematical equation, or edit the selected one", dlg: "equation" }, ...SYMBOLS.big],
};
/** Word's Insert > Symbols: Equation puts one at the caret, or edits the one beside it (#1441). */
const DOC_SYMBOLS = {
  g: "Symbols",
  big: [{ c: "insert.equation", i: "equation", l: "Equation", t: "Equation: type a mathematical equation at the cursor, or edit the one beside it", dlg: "equation" }, ...SYMBOLS.big],
};
/**
 * The Shapes button (Home > Drawing, Insert > Illustrations). Its gallery is the engine's own list of the presets the
 * renderer draws, grouped like PowerPoint's (`pptx-shape-gallery`, shape-gallery.js), so the entries are not listed here;
 * `shg` sends a press there.
 */
const shapesMenu = (l) => ({ ...menu("shape", l, [], l), c: "insert.shape", shg: 1 });
/**
 * A big split button's lower half (PowerPoint's Paste, New Slide): the label and its arrow open a menu, the icon above
 * keeps the face command. The frame draws the two as one block (`split-main` over `split-arrow`).
 */
const splitBig = (id, l, items) => ({ i: "chevDown", l, tid: `${id}-options`, o: `${id}-options`, t: `${l} options`, m: items, cls: "split-arrow" });
/** The names the font box lists when the host sets none (`fontNames`, font-names.js replaces them as the list opens). */
const FONT_NAMES = DEFAULT_FONT_NAMES;
/** PowerPoint's size list, in points. */
const FONT_SIZES = [8, 9, 10, 10.5, 11, 12, 14, 16, 18, 20, 24, 28, 32, 36, 40, 44, 48, 54, 60, 66, 72, 80, 88, 96];
/** An editable box with a list: the box types a value, the list picks one; both send `<command>=<value>`. */
const fontBox = (c, i, l, t, box, lt, values) => it(c, i, l, t, { box, lt, m: values.map((v) => ({ c: `${c}=${v}`, i, l: String(v), t: `${t}: ${v}`, tx: 1 })) });
/** Home > Arrange > Selection Pane (and Shape Format > Arrange): every shape on the slide, to select, hide or rename. */
const SELECTION_PANE = { i: "selPane", l: "Selection Pane", t: "Selection Pane: list every shape on the slide to select, hide or rename it", sel: 1, p: 1, tid: "selection-pane" };
/** PowerPoint's Arrange menu: z-order, group, then the Align entries; Duplicate and Delete stay here so the ribbon still reaches them. */
const ARRANGE_MENU = [
  it("home.bring-to-front", "front", "Bring to Front"),
  it("home.send-to-back", "toBack", "Send to Back"),
  it("home.bring-forward", "forward", "Bring Forward"),
  it("home.send-backward", "back", "Send Backward"),
  it("home.group", "group", "Group", "Group the selected shapes"),
  it("home.ungroup", "ungroup", "Ungroup", "Ungroup the selected shapes"),
  it("arrange.align-left", "alignLeft", "Align Left", "Align the selected shapes to the left edge"),
  it("arrange.align-center", "alignCenter", "Align Center", "Align the selected shapes to their horizontal centre"),
  it("arrange.align-right", "alignRight", "Align Right", "Align the selected shapes to the right edge"),
  it("arrange.align-top", "alignTop", "Align Top", "Align the selected shapes to the top edge"),
  it("arrange.align-middle", "alignMiddle", "Align Middle", "Align the selected shapes to their vertical middle"),
  it("arrange.align-bottom", "alignBottom", "Align Bottom", "Align the selected shapes to the bottom edge"),
  it("arrange.distribute-horizontal", "distributeH", "Distribute Horizontally", "Space the selected shapes evenly across"),
  it("arrange.distribute-vertical", "distributeV", "Distribute Vertically", "Space the selected shapes evenly down"),
  it("arrange.rotate-right", "rotateRight", "Rotate Right 90°", "Turn the selected shapes a quarter turn clockwise"),
  it("arrange.rotate-left", "rotateLeft", "Rotate Left 90°", "Turn the selected shapes a quarter turn counter-clockwise"),
  it("arrange.flip-vertical", "flipV", "Flip Vertical", "Mirror the selected shapes top to bottom"),
  it("arrange.flip-horizontal", "flipH", "Flip Horizontal", "Mirror the selected shapes left to right"),
  it("arrange.align-to-slide", "slide", "Align to Slide", "Align and distribute relative to the slide"),
  it("arrange.align-to-selection", "alignSel", "Align Selected Objects", "Align and distribute relative to the selection"),
  it("home.duplicate", "duplicate", "Duplicate", "Duplicate shape"),
  it("home.delete", "trash", "Delete", "Delete shape"),
  SELECTION_PANE,
];
/**
 * A colour split button (PowerPoint's Font Color, Shape Fill, Shape Outline): the face applies the last-used colour, the
 * arrow opens the picker (color-menu.js). Both carry the command, so both follow its enabled state. `pick` names the
 * picker; `sub` are the picker's Weight and Dashes entries, each `c=<value>`.
 */
const colorSplit = (c, i, l, pick, extra, sub) => [
  it(c, i, l, l, { pick, sp: "main", ...extra }),
  { c, i: "chevDown", l: `${l} options`, t: `${l} options`, pick, sp: "arrow", tid: `${c}-options`, ...(sub ? { m: sub } : {}) },
];
/** Shape Outline > Weight: PowerPoint's list, in points. */
const OUTLINE_WEIGHTS = [
  ["0.25", "\u00bc pt"],
  ["0.5", "\u00bd pt"],
  ["0.75", "\u00be pt"],
  ["1", "1 pt"],
  ["1.5", "1\u00bd pt"],
  ["2.25", "2\u00bc pt"],
  ["3", "3 pt"],
  ["4.5", "4\u00bd pt"],
  ["6", "6 pt"],
].map(([v, l]) => it(`home.shape-outline=weight:${v}`, "outline", l, `Weight ${l}`, { grp: "weight" }));
/** Shape Outline > Dashes: the preset dashes the renderer draws. `dash` keeps the old Dashed Outline test id. */
const OUTLINE_DASHES = [
  ["solid", "Solid"],
  ["sysDot", "Dot"],
  ["sysDash", "Short Dash"],
  ["dash", "Dash"],
  ["dashDot", "Dash Dot"],
  ["lgDash", "Long Dash"],
  ["lgDashDot", "Long Dash Dot"],
  ["lgDashDotDot", "Long Dash Dot Dot"],
].map(([v, l]) => it(`home.shape-dash=${v}`, "borderDash", l, `Dashes: ${l}`, { grp: "dash", dash: v, ...(v === "dash" ? { tid: "home.shape-dash" } : {}) }));
/**
 * Shape Outline > Arrows: the arrowhead at the start (Begin) and the end (End) of a line, by `a:headEnd` / `a:tailEnd` type.
 * Each pick is one command, so it is one undo step. The engine refuses it on a shape that is not a line.
 */
const ARROW_TYPES = [
  ["none", "No Arrow"],
  ["triangle", "Arrow"],
  ["stealth", "Stealth Arrow"],
  ["diamond", "Diamond Arrow"],
  ["oval", "Oval Arrow"],
  ["arrow", "Open Arrow"],
];
const OUTLINE_ARROWS = [
  ["head", "Begin"],
  ["tail", "End"],
].flatMap(([end, side]) =>
  ARROW_TYPES.map(([v, l]) => it(`home.shape-outline=arrows:${end}.type=${v}`, "outline", `${side} ${l}`, `${side} Arrow Type: ${l}`, { grp: "arrows" })),
);
/** Shape Fill > Gradient (#1285): light and dark variations of the shape's fill colour, as PowerPoint's gallery. */
const GRADIENT_DIRECTIONS = [
  ["diagonal-top-left", "Linear Diagonal - Top Left to Bottom Right"],
  ["down", "Linear Down"],
  ["diagonal-top-right", "Linear Diagonal - Top Right to Bottom Left"],
  ["right", "Linear Right"],
  ["center", "From Center"],
  ["left", "Linear Left"],
  ["diagonal-bottom-left", "Linear Diagonal - Bottom Left to Top Right"],
  ["up", "Linear Up"],
  ["diagonal-bottom-right", "Linear Diagonal - Bottom Right to Top Left"],
];
const FILL_GRADIENTS = [
  it("format.gradient=none", "fill", "No Gradient", "No Gradient: a solid fill of the gradient's colour", { grp: "gradient" }),
  ...["light", "dark"].flatMap((v) =>
    GRADIENT_DIRECTIONS.map(([d, l]) => it(`format.gradient=${v}-${d}`, "fill", `${v === "light" ? "Light" : "Dark"}: ${l}`, `Gradient, ${v} variation: ${l}`, { grp: "gradient" })),
  ),
];
/** Shape Fill > Transparency (#1285): how much of what is behind shows through the selected shapes' fill. */
const FILL_TRANSPARENCY = [0, 15, 25, 50, 75].map((p) => it(`format.transparency=${p}`, "fill", `${p}%`, `Fill transparency: ${p}%`, { grp: "transparency" }));
/** Shape Fill > Picture (#1285): the picked image fills the selected shapes, stretched to each. */
const FILL_PICTURE = [it("format.picture-fill", "picture", "Picture…", "Picture: fill the selected shapes with an image from this device", { grp: "direct" })];
const FILL_SUBMENUS = [...FILL_PICTURE, ...FILL_GRADIENTS, ...FILL_TRANSPARENCY];
const pptxDrawing = {
  g: "Drawing",
  big: [
    { ...shapesMenu("Shapes"), tid: "shapes" },
    { ...menu("arrange", "Arrange", ARRANGE_MENU, "Arrange"), tid: "arrange" },
  ],
  rows: [
    colorSplit("home.shape-fill", "fill", "Shape Fill", "fill", { lbl: 1 }, FILL_SUBMENUS),
    colorSplit("home.shape-outline", "outline", "Shape Outline", "outline", { lbl: 1 }, [...OUTLINE_WEIGHTS, ...OUTLINE_DASHES, ...OUTLINE_ARROWS]),
  ],
};
const wordStyles = {
  g: "Styles",
  rows: [[
    it("home.style-normal", "styleNormal", "Normal", "Normal", { gal: "normal" }),
    it("home.style-title", "styleTitle", "Title", "Title", { gal: "title" }),
    it("home.style-heading-1", "styleH1", "Heading 1", "Heading 1", { gal: "h1" }),
    it("home.style-heading-2", "styleH2", "Heading 2", "Heading 2", { gal: "h2" }),
    it("home.style-heading-3", "styleH3", "Heading 3", "Heading 3", { gal: "h3" }),
  ]],
};
const copy = { i: "copy", l: "Copy", t: "Copy (Ctrl+C)", o: "copy" };
/** Format Painter (#589): click paints once, double-click keeps painting; the ribbon owns the brush mode (`painter.js`). */
const formatPainter = it(
  "home.format-painter",
  "formatPainter",
  "Format Painter",
  "Format Painter: click to paint once, double-click to keep painting, Esc to stop (Ctrl+Shift+C copies, Ctrl+Shift+V pastes formatting)",
  { p: 1 },
);
const editorClip = {
  g: "Clipboard",
  big: [
    it("home.cut", "cut", "Cut", "Cut (Ctrl+X)"),
    it("home.copy", "copy", "Copy", "Copy (Ctrl+C)"),
    it("home.paste", "paste", "Paste", "Paste (Ctrl+V)"),
  ],
};

/** PowerPoint Clipboard: a big split Paste, then Cut, Copy and Format Painter as small labelled buttons. */
const pptxClip = {
  g: "Clipboard",
  big: [
    it("home.paste", "paste", "Paste", "Paste (Ctrl+V)"),
    splitBig("paste", "Paste", [it("home.paste", "paste", "Paste", "Paste (Ctrl+V)")]),
  ],
  rows: [
    [it("home.cut", "cut", "Cut", "Cut (Ctrl+X)", { lbl: 1 })],
    [it("home.copy", "copy", "Copy", "Copy (Ctrl+C)", { lbl: 1 })],
    [{ ...formatPainter, lbl: 1 }],
  ],
};

// Word / PowerPoint Font: at most two rows (face/size, then emphasis).
// Less-common effects go in a dropdown. Alignment is not a Font command.
const wordFont = {
  g: "Font",
  rows: [
    [
      fontBox("home.font-name", "font", "Font", "Set the font name", "font", "Font name list", FONT_NAMES),
      fontBox("home.font-size", "fontSize", "Size", "Set the font size", "size", "Font size list", FONT_SIZES),
      it("home.grow-font", "grow", "Grow font", "Increase the font size"),
      it("home.shrink-font", "shrink", "Shrink font", "Decrease the font size"),
    ],
    [
      it("home.bold", "bold", "Bold", "Bold (Ctrl+B)", { p: 1 }),
      it("home.italic", "italic", "Italic", "Italic (Ctrl+I)", { p: 1 }),
      it("home.underline", "underline", "Underline", "Underline (Ctrl+U)", { p: 1 }),
      it("home.strikethrough", "strike", "Strikethrough", "Strikethrough (Ctrl+5)", { p: 1 }),
      it("home.subscript", "subscript", "Subscript", "Subscript", { p: 1 }),
      it("home.superscript", "superscript", "Superscript", "Superscript", { p: 1 }),
      it("home.font-color", "color", "Font color", "Set the font color"),
      it("home.highlight", "highlight", "Highlight", "Text highlight"),
      menu("smallCaps", "Effects", [
        it("home.double-underline", "doubleUnderline", "Double underline", "Double underline"),
        it("home.double-strike", "doubleStrike", "Double strikethrough", "Double strikethrough"),
        it("home.caps", "caps", "All caps", "All caps"),
        it("home.small-caps", "smallCaps", "Small caps", "Small caps"),
        it("home.hidden", "hidden", "Hidden", "Hidden text"),
        it("home.expand-spacing", "expandSpacing", "Expand", "Expand character spacing"),
        it("home.condense-spacing", "condenseSpacing", "Condense", "Condense character spacing"),
        it("home.scale-up", "scaleUp", "Scale up", "Increase character scale"),
        it("home.scale-down", "scaleDown", "Scale down", "Decrease character scale"),
      ], "Font effects"),
    ],
  ],
};
const wordParagraph = {
  g: "Paragraph",
  rows: [
    [
      it("home.bullets", "bullet", "Bullets", "Bulleted list", { p: 1 }),
      it("home.numbering", "numbering", "Numbering", "Numbered list", { p: 1 }),
      it("home.outdent", "outdent", "Decrease indent"),
      it("home.indent", "indent", "Increase indent"),
    ],
    [
      it("home.align-left", "left", "Align left", "Align left", { p: 1 }),
      it("home.align-center", "center", "Center", "Center", { p: 1 }),
      it("home.align-right", "right", "Align right", "Align right", { p: 1 }),
      it("home.align-justify", "justify", "Justify", "Justify", { p: 1 }),
      menu("spacing", "Spacing", [
        it("home.line-spacing", "spacing", "Line spacing", "Cycle line spacing"),
        it("home.space-before", "spaceBefore", "Space before", "Add 12 pt space before the paragraph"),
        it("home.space-after", "spaceAfter", "Space after", "Add 12 pt space after the paragraph"),
        it("home.hanging-indent", "hanging", "Hanging", "Hanging indent, half an inch"),
        it("home.first-line", "firstLine", "First line", "First line indent, half an inch"),
        it("home.indent-right", "indentRight", "Increase right", "Increase the right indent by half an inch"),
        it("home.outdent-right", "outdentRight", "Decrease right", "Decrease the right indent by half an inch"),
      ], "Spacing and indents"),
      menu("borderBottom", "Borders", [
        it("home.shading", "shade", "Shade", "Shade the paragraph yellow"),
        it("home.border-bottom", "borderBottom", "Bottom border", "Toggle the paragraph bottom border"),
        it("home.border-top", "borderTop", "Top border", "Toggle the paragraph top border"),
        it("home.border-left", "borderLeft", "Left border", "Toggle the paragraph left border"),
        it("home.border-right", "borderRight", "Right border", "Toggle the paragraph right border"),
        it("home.border-double", "borderDouble", "Double border", "Toggle a double paragraph bottom border"),
        it("home.border-dash", "borderDash", "Dashed border", "Toggle a dashed paragraph bottom border"),
        it("home.border-dot", "borderDot", "Dotted border", "Toggle a dotted paragraph bottom border"),
      ], "Borders and shading"),
    ],
  ],
};
/**
 * Character Spacing's list, in points (`a:rPr/@spc` is hundredths): a pick is `home.char-spacing=<points>`. The check shows
 * the caret's or selection's own spacing (`data-pcharspacing` on the chrome; none for a mix). More Spacing opens a dialog
 * for a typed value (spacing-dialog.js).
 */
const CHAR_SPACINGS = [
  ["-3", "Very Tight"],
  ["-1.5", "Tight"],
  ["0", "Normal"],
  ["3", "Loose"],
  ["6", "Very Loose"],
];
/** Change Case's list: a pick is `home.change-case=<mode>`; the engine rewrites the characters and keeps the runs. */
const CASE_MODES = [
  ["sentence", "Sentence case."],
  ["lower", "lowercase"],
  ["upper", "UPPERCASE"],
  ["each-word", "Capitalize Each Word"],
  ["toggle", "tOGGLE cASE"],
];
// PowerPoint Font. The font name and size boxes send `home.font-name=<face>` / `home.font-size=<pt>` and show the
// selection's own value (blank for no text or a mixed selection). `cmp`: PowerPoint's compact two-row layout (style.js
// `.rg.cmp`): the boxes and the size/clear buttons on row 1, every formatting control as an icon on row 2, labels in tooltips.
const pptxFont = {
  g: "Font",
  cmp: 1,
  rows: [
    [
      fontBox("home.font-name", "font", "Font", "Set the font name", "font", "Font name list", FONT_NAMES),
      fontBox("home.font-size", "fontSize", "Size", "Set the font size", "size", "Font size list", FONT_SIZES),
      it("home.grow-font", "grow", "Increase Font Size", "Increase Font Size (Ctrl+Shift+>)"),
      it("home.shrink-font", "shrink", "Decrease Font Size", "Decrease Font Size (Ctrl+Shift+<)"),
      it("home.clear-format", "clear", "Clear All Formatting", "Clear All Formatting"),
    ],
    [
      it("home.bold", "bold", "Bold", "Bold (Ctrl+B)", { p: 1 }),
      it("home.italic", "italic", "Italic", "Italic (Ctrl+I)", { p: 1 }),
      it("home.underline", "underline", "Underline", "Underline (Ctrl+U)", { p: 1 }),
      it("home.strikethrough", "strike", "Strikethrough", "Strikethrough (Ctrl+5)", { p: 1 }),
      it("home.subscript", "subscript", "Subscript", "Subscript", { p: 1 }),
      it("home.superscript", "superscript", "Superscript", "Superscript", { p: 1 }),
      {
        ...menu(
          "expandSpacing",
          "Character Spacing",
          [
            ...CHAR_SPACINGS.map(([v, l]) => it(`home.char-spacing=${v}`, "expandSpacing", l, `Character spacing: ${l}`, { chk: "pcharspacing", v })),
            { ...it("home.char-spacing", "expandSpacing", "More Spacing…", "Character spacing: a value in points"), dlg: "spacing" },
          ],
          "Character Spacing",
        ),
        tid: "char-spacing",
      },
      {
        ...menu("caps", "Change Case", CASE_MODES.map(([v, l]) => it(`home.change-case=${v}`, "caps", l, `Change case: ${l}`)), "Change Case"),
        tid: "change-case",
      },
      ...colorSplit("home.highlight", "highlight", "Text Highlight Color", "highlight"),
      ...colorSplit("home.font-color", "color", "Font Color", "font"),
      // PowerPoint keeps these in the Font dialog; there is no "Effects" menu, so this one is named for what it holds.
      {
        ...menu("smallCaps", "More font options", [
          it("home.small-caps", "smallCaps", "Small caps", "Small caps"),
          it("home.caps", "caps", "All caps", "All caps"),
          it("home.double-strike", "doubleStrike", "Double strikethrough", "Double strikethrough"),
        ], "More font options"),
        tid: "effects",
      },
    ],
  ],
};
/**
 * PowerPoint's Line Spacing list, in lines. A pick is `home.line-spacing=<lines>`; the engine writes `a:lnSpc/a:spcPct` on the
 * caret's paragraph, or on every paragraph of a selected shape. The check shows the selection's own value (`data-pspacing`
 * on the chrome; none when a paragraph inherits its spacing or the paragraphs differ). PowerPoint's last entry, Line Spacing
 * Options, opens its Paragraph dialog; there is no paragraph dialog here yet, so it is left out.
 */
const LINE_SPACINGS = ["1.0", "1.15", "1.5", "2.0", "2.5", "3.0"];
/**
 * Align Text and Text Direction (#1423): `home.align-text=<top|middle|bottom>` writes `a:bodyPr/@anchor` on the selected
 * shapes, `home.text-direction=<...>` writes `@vert`. The checks read `data-panchor` / `data-pvert` off the chrome (blank
 * for a placeholder that inherits, or shapes that differ).
 */
const ALIGN_TEXT = [
  ["top", "alignTop", "Top"],
  ["middle", "alignMiddle", "Middle"],
  ["bottom", "alignBottom", "Bottom"],
].map(([v, i, l]) => it(`home.align-text=${v}`, i, l, `Align text: ${l.toLowerCase()}`, { chk: "panchor", v }));
const TEXT_DIRECTIONS = [
  ["horizontal", "text", "Horizontal"],
  ["rotate-90", "rotateRight", "Rotate all text 90°"],
  ["rotate-270", "rotateLeft", "Rotate all text 270°"],
  ["stacked", "alignMiddle", "Stacked"],
].map(([v, i, l]) => it(`home.text-direction=${v}`, i, l, `Text direction: ${l}`, { chk: "pvert", v }));
/**
 * The Bullets and Numbering galleries (#1425): a pick is `home.bullets=<style>` / `home.numbering=<a:buAutoNum type>`
 * and sets that marker on the paragraphs (never a toggle); None turns the list off. The last entry opens the Bullets
 * and Numbering dialog, which sends the same commands with a JSON answer (`size`, `color`, `startAt`).
 */
const BULLET_GALLERY = [
  ["none", "None"],
  ["filled-round", "• Filled Round"],
  ["hollow-round", "o Hollow Round"],
  ["filled-square", "▪ Filled Square"],
  ["hollow-square", "□ Hollow Square"],
  ["star", "❖ Star"],
  ["arrow", "➢ Arrow"],
  ["check", "✓ Checkmark"],
  ["dash", "– Dash"],
].map(([v, l]) => it("home.bullets=" + v, "bullet", l, l === "None" ? "No bullets" : l + " Bullets"));
/** The galleries' last entry: the Bullets and Numbering dialog (size, colour, Start at), on the matching list. */
const bulletsDialog = (v) => ({
  ...it(v === "numbered" ? "home.numbering" : "home.bullets", v === "numbered" ? "numbering" : "bullet", "Bullets and Numbering…", "Bullets and Numbering: marker, size, colour and Start at"),
  dlg: "bullets",
  v,
  tid: `${v}-dialog`,
});
BULLET_GALLERY.push(bulletsDialog("bullets"));
const NUMBER_GALLERY = [
  ["none", "None"],
  ["arabicPeriod", "1. 2. 3."],
  ["arabicParenR", "1) 2) 3)"],
  ["romanUcPeriod", "I. II. III."],
  ["alphaUcPeriod", "A. B. C."],
  ["alphaLcParenR", "a) b) c)"],
  ["alphaLcPeriod", "a. b. c."],
  ["romanLcPeriod", "i. ii. iii."],
].map(([v, l]) => it("home.numbering=" + v, "numbering", l, l === "None" ? "No numbering" : "Numbering " + l));
NUMBER_GALLERY.push(bulletsDialog("numbered"));
/** Home > Paragraph > Columns: text columns in the selected shapes (`a:bodyPr/@numCol`); More Columns… sets the spacing too. */
const COLUMNS = [
  ...[
    ["1", "One Column"],
    ["2", "Two Columns"],
    ["3", "Three Columns"],
  ].map(([v, l]) => it(`home.columns=${v}`, "columns", l, `Columns: ${l.toLowerCase()}`)),
  { ...it("home.columns", "columns", "More Columns…", "Columns: number of columns and the space between them"), dlg: "columns", tid: "home.columns-dialog" },
];
const pptxParagraph = {
  g: "Paragraph",
  rows: [
    [
      it("home.bullets", "bullet", "Bullets", "Bulleted list", { p: 1 }),
      { ...menu("chevDown", "", BULLET_GALLERY, "Bullets: pick a style"), tid: "bullets-options", arr: 1 },
      it("home.numbering", "numbering", "Numbering", "Numbered list", { p: 1 }),
      { ...menu("chevDown", "", NUMBER_GALLERY, "Numbering: pick a style"), tid: "numbering-options", arr: 1 },
      it("home.outdent", "outdent", "Decrease List Level", "Decrease List Level (Shift+Tab)"),
      it("home.indent", "indent", "Increase List Level", "Increase List Level (Tab)"),
      {
        ...menu(
          "spacing",
          "",
          [
            ...LINE_SPACINGS.map((v) => it(`home.line-spacing=${v}`, "spacing", v, `Line spacing ${v}`, { chk: "pspacing", v })),
            { ...it("home.paragraph", "spacing", "Line Spacing Options…", "Paragraph: spacing before and after, exact line spacing and indents"), dlg: "paragraph" },
          ],
          "Line Spacing",
        ),
        tid: "spacing",
      },
    ],
    [
      it("home.align-left", "left", "Align left", "Align left (Ctrl+L)", { p: 1 }),
      it("home.align-center", "center", "Center", "Center (Ctrl+E)", { p: 1 }),
      it("home.align-right", "right", "Align right", "Align right (Ctrl+R)", { p: 1 }),
      it("home.align-justify", "justify", "Justify", "Justify (Ctrl+J)", { p: 1 }),
      // Icon-only in the row, as PowerPoint draws them at laptop widths, so Drawing and Editing stay open at 1280 px; the
      // tooltip and accessible name still say what they are.
      { ...menu("alignMiddle", "", ALIGN_TEXT, "Align Text: top, middle or bottom of the shape"), tid: "align-text" },
      { ...menu("rotateRight", "", TEXT_DIRECTIONS, "Text Direction"), tid: "text-direction" },
      { ...menu("columns", "", COLUMNS, "Add or Remove Columns: split the text into columns"), tid: "columns" },
    ],
  ],
};
/**
 * New Slide is a split button: the face adds a slide with the current slide's layout, the arrow opens the layout gallery
 * (layout-gallery.js) with Duplicate, Delete and Move under it. Layout opens the same gallery. `lay` marks both; the
 * gallery draws its own menu, so Layout's `m` is empty (it is there for the chevron and `aria-haspopup`).
 */
const pptxSlides = {
  g: "Slides",
  big: [
    it("insert.slide", "slide", "New Slide"),
    {
      ...splitBig("slide", "New Slide", [
        it("insert.duplicate-slide", "duplicate", "Duplicate Slide"),
        it("home.delete-slide", "trash", "Delete Slide"),
        it("insert.move-slide-up", "chevUp", "Move Slide Up"),
        it("insert.move-slide-down", "chevDown", "Move Slide Down"),
      ]),
      lay: "new",
    },
  ],
  rows: [
    [it("home.layout", "layout", "Layout", "Change slide layout", { lbl: 1, lay: "layout", m: [] })],
    // Reset: the slide's placeholders go back to the layout's position, size and formatting (text stays).
    [it("home.reset-slide", "undo", "Reset", "Reset: put the slide's placeholders back to the layout's position, size and formatting", { lbl: 1 })],
    // Section (#1433): sections group the slides in the rail; every row acts on the current slide's section.
    [
      {
        ...menu("section", "Section", [
          { ...it("home.section-add", "section", "Add Section", "Start a new section at the current slide"), dlg: "section-add" },
          { ...it("home.section-rename", "text", "Rename Section", "Rename the current slide's section"), dlg: "section" },
          it("home.section-remove", "trash", "Remove Section", "Remove the section; its slides join the one above"),
          it("home.section-move-up", "chevUp", "Move Section Up"),
          it("home.section-move-down", "chevDown", "Move Section Down"),
          it("home.section-remove-all", "trash", "Remove All Sections"),
        ], "Section: organize slides into sections"),
        tid: "home.section",
        lbl: 1,
      },
    ],
  ],
};
const pptxEditing = {
  g: "Editing",
  big: [find.big[0], menu("select", "Select", [it("home.select-all", "select", "Select All", "Select All (Ctrl+A)")], "Select")],
};

/** Indexed `colorId`s Excel's gridline colour picker writes (`view.gridcolor:<id>`). */
export const GRID_COLORS = [
  it("view.gridcolor:auto", "gridColor", "Automatic"),
  it("view.gridcolor:8", "gridColor", "Black"),
  it("view.gridcolor:23", "gridColor", "Gray"),
  it("view.gridcolor:10", "gridColor", "Red"),
  it("view.gridcolor:17", "gridColor", "Green"),
  it("view.gridcolor:12", "gridColor", "Blue"),
  it("view.gridcolor:20", "gridColor", "Purple"),
];

/** The View tab. PowerPoint's order is Presentation Views, Show, Zoom; Word and Excel keep Zoom before Show. */
const view = (format, edit) => {
  const zoom = {
    g: "Zoom",
    big: [
      { i: "zoomOut", l: "Zoom out", t: "Zoom out (Ctrl+-)", o: "zoom-out" },
      // The pptx status bar carries the live percent; repeating it here put "100%" on screen twice.
      ...(format === "pptx" ? [] : [{ r: "zoom" }]),
      { i: "zoomIn", l: "Zoom in", t: "Zoom in (Ctrl++)", o: "zoom-in" },
      { i: "zoom100", l: "100%", t: "Zoom to 100%", o: "zoom-set", a: "100" },
      ...(format === "pptx" ? [{ i: "fitPage", l: "Fit to Window", t: "Fit the slide to the window", o: "zoom-fit", p: 1, fit: 1 }] : []),
      ...(format === "docx"
        ? [
            { i: "fitWidth", l: "Page width", t: "Fit page width to the window", o: "zoom-fit-width" },
            { i: "fitPage", l: "Whole page", t: "Fit the whole page in the window", o: "zoom-fit-page" },
          ]
        : []),
    ],
  };
  const show = {
    g: "Show",
    big: [
      ...(format === "docx" ? [{ i: "navPane", l: "Navigation", t: "Show or hide the Navigation pane (Ctrl+F)", p: 1, nv: 1 }] : []),
      // `nt`: the speaker-notes pane the status bar's Notes button also toggles.
      // `gl`: PowerPoint's Gridlines, drawn over the slide every 1/6 inch (stronger every inch); a view setting, not saved.
      ...(format === "pptx"
        ? [
            { i: "notes", l: "Notes", t: "Show or hide the speaker notes pane", nt: 1, p: 1 },
            { i: "slides", l: "Slide pane", t: "Show or hide the slide pane", s: 1, p: 1 },
            { i: "gridColor", l: "Gridlines", t: "Show or hide gridlines over the slide", gl: 1, p: 1, tid: "view.gridlines-slide" },
          ]
        : []),
    ],
    // Excel's View > Show checkboxes: per-sheet `showGridLines` / `showRowColHeaders` (cb: checkbox,
    // vw: the data-* flag the engine's active tab carries when the box is cleared).
    ...(format === "xlsx" && edit
      ? {
          // Two rows of two: four stacked rows were taller than any other group and grew the ribbon on this tab.
          rows: [
            [
              it("view.gridlines", "accept", "Gridlines", "Show or hide the gridlines on this sheet", { cb: 1, vw: "vg" }),
              it("view.headings", "accept", "Headings", "Show or hide the row and column headings on this sheet", { cb: 1, vw: "vh" }),
            ],
            [
              it("view.formulas", "accept", "Formulas", "Show formulas in cells instead of their values on this sheet", { cb: 1, vw: "vf", on1: 1 }),
              menu("gridColor", "Gridline color", GRID_COLORS, "Gridline color of this sheet"),
            ],
          ],
        }
      : {}),
  };
  return [
    ...(format === "pptx"
      ? [
          {
            g: "Presentation Views",
            big: [
              { i: "normalView", l: "Normal", v: "normal", p: 1 },
              { i: "sorter", l: "Slide Sorter", v: "sorter", p: 1 },
            ],
          },
          show,
          zoom,
        ]
      : [zoom, show]),
    ...(format === "docx" ? [nav("Page")] : format === "pptx" ? [nav("Slide")] : []),
    // Excel's View > Window > Freeze Panes. The first entry flips to Unfreeze Panes while the sheet is frozen
    // (ribbon/index.js, from the active tab's data-vz); a read-only viewer has no ribbon, so it cannot change panes.
    ...(format === "xlsx" && edit
      ? [
          {
            g: "Window",
            big: [
              {
                ...menu("freeze", "Freeze Panes", [
                  it("view.freeze-panes", "freeze", "Freeze Panes", "Keep the rows above and the columns left of the selected cell visible while you scroll"),
                  it("view.freeze-top-row", "freeze", "Freeze Top Row", "Keep the top row visible while you scroll"),
                  it("view.freeze-first-column", "freeze", "Freeze First Column", "Keep the first column visible while you scroll"),
                ]),
                freeze: 1,
              },
            ],
          },
        ]
      : []),
  ];
};

/** Number formats the engine really applies (`home.format-*`). */
export const NUMBER_FORMATS = [
  it("home.format-general", "numFmt", "General"),
  it("home.format-number", "numFmtNumber", "Number", "Number (0.00)"),
  it("home.format-currency", "numFmtCurrency", "Currency", "Currency ($)"),
  it("home.accounting", "accounting", "Accounting"),
  it("home.percent", "percent", "Percentage", "Percentage (%)"),
  it("home.comma", "comma", "Comma", "Comma style"),
  it("home.format-scientific", "numFmtSci", "Scientific", "Scientific (0.00E+00)"),
  it("home.format-date", "numFmtDate", "Date", "Short date"),
  it("home.format-long-date", "numFmtDate", "Long Date", "Long Date (Thursday, March 12, 2026)"),
  it("home.format-time", "numFmtTime", "Time"),
  it("home.format-fraction", "numFmtNumber", "Fraction", "Fraction (# ?/?)"),
  it("home.format-text", "text", "Text", "Text (@): shown as typed"),
  it("format.cells", "numFmtNumber", "More Number Formats...", "Format Cells (Ctrl+1)"),
];

/** Quick-access bar (title bar), editable workbooks only. */
export const QAT = [
  it("file.save", "save", "Save", "Save (Ctrl+S): download the edited file"),
  it("edit.undo", "undo", "Undo", "Undo (Ctrl+Z)"),
  it("edit.redo", "redo", "Redo", "Redo (Ctrl+Y)"),
];

/** Every chart type the engine writes, by Office's names: the Insert Chart and Change Chart Type menus of both apps. */
export const CHART_TYPES = [
  ["column", "Column"],
  ["column-stacked", "Stacked Column"],
  ["column-percent", "100% Stacked Column"],
  ["bar", "Bar"],
  ["bar-stacked", "Stacked Bar"],
  ["bar-percent", "100% Stacked Bar"],
  ["line", "Line"],
  ["line-markers", "Line with Markers"],
  ["line-stacked", "Stacked Line"],
  ["area", "Area"],
  ["area-stacked", "Stacked Area"],
  ["area-percent", "100% Stacked Area"],
  ["pie", "Pie"],
  ["doughnut", "Doughnut"],
  ["scatter", "Scatter"],
  ["scatter-lines", "Scatter with Lines"],
  ["combo", "Column and Line"],
  ["combo-secondary", "Column and Line on Secondary Axis"],
];
/** Excel's Insert Chart gallery (#606). The four first types keep the ids they had before there were more. */
const XLSX_CHART_TYPES = CHART_TYPES.map(([k, l]) =>
  it(["column", "bar", "line", "pie"].includes(k) ? `insert.chart-${k}` : `insert.chart=${k}`, "chart", l, `${l} chart of the selected range`),
);
/** A Chart Design entry, ticked while the selected chart has that value; `need` greys it where it can't apply. */
const look = (key, value, i, l, t, need) => it(`chart.${key === "kind" ? "type" : key}=${value === true ? "on" : value === false ? "off" : value}`, i, l, t, { ct: [key, value], ...(need ? { need } : {}) });
// Functions, not constants: each app gets its own objects, since tabsFor writes every control's key on them.
const chartTypeMenu = () => menu("chart", "Change Chart Type", CHART_TYPES.map(([k, l]) => look("kind", k, "chart", l, `Change to: ${l}`)), "Change Chart Type");
const chartLayout = () => ({
  g: "Chart Layouts",
  big: [
    { i: "text", l: "Chart Titles", t: "Chart Titles: the chart's title and its axis titles", dlg: "charttitles" },
    menu("chartLegend", "Legend", [["none", "None"], ["right", "Right"], ["top", "Top"], ["left", "Left"], ["bottom", "Bottom"]].map(([k, l]) => look("legend", k, "chartLegend", l, k === "none" ? "Legend: none" : `Legend: ${l.toLowerCase()} of the chart`)), "Legend: where it goes, or none"),
    menu(
      "chartLabels",
      "Data Labels",
      [look("labels", "none", "chartLabels", "None", "No data labels"), look("labels", "value", "chartLabels", "Values", "Show each value"), look("labels", "percent", "chartLabels", "Percentages", "Show each slice's share", "round")],
      "Data Labels: show the values on the chart",
    ),
    menu("chartGridlines", "Gridlines", [look("gridlines", true, "chartGridlines", "Show Gridlines", "Show the value axis' gridlines", "axes"), look("gridlines", false, "chartGridlines", "Hide Gridlines", "Hide the value axis' gridlines", "axes")], "Gridlines: show or hide them"),
  ],
});

/** Office theme accents for the gallery swatches: black (Excel's "no accent" column), then accent 1 to 6. */
const TABLE_ACCENTS = ["#262626", "#4472C4", "#ED7D31", "#A5A5A5", "#FFC000", "#5B9BD5", "#70AD47"];
const tint = (hex, t) => "#" + [1, 3, 5].map((i) => Math.round(parseInt(hex.slice(i, i + 2), 16) * (1 - t) + 255 * t).toString(16).padStart(2, "0")).join("");
/** Home > Format as Table: the 60 built-in styles (Light 1-21, Medium 1-28, Dark 1-11) as swatch entries; the engine paints the real look. */
const tableStyles = () => [
  ...[["Light", 21], ["Medium", 28], ["Dark", 11]].flatMap(([family, count]) =>
    Array.from({ length: count }, (_, n) => {
      const c = TABLE_ACCENTS[n % 7];
      const solid = family !== "Light" || (n >= 7 && n < 14);
      const sw = family === "Dark" ? [tint(c, 0), tint(c, 0.35), tint(c, 0.2)] : [solid ? c : "#FFFFFF", tint(c, 0.8), "#FFFFFF"];
      return { c: `home.format-as-table=TableStyle${family}${n + 1}`, i: "table", tid: `home.format-as-table-${family.toLowerCase()}-${n + 1}`, l: `${family} ${n + 1}`, t: `Format as Table: ${family} ${n + 1}`, sw };
    }),
  ),
  it("table.convert-to-range", "table", "Convert to Range", "Convert the table under the active cell back to a plain range, keeping its formatting"),
];

const XLSX_INSERT = [
  {
    g: "Tables",
    big: [
      it("insert.pivot-table", "pivot", "PivotTable", "PivotTable: summarize a long list by dragging its columns around"),
      it("insert.table", "table", "Table", "Table (Ctrl+T): make the selected cells a table"),
    ],
  },
  { g: "Charts", big: [{ i: "chart", l: "Insert Chart", t: "Insert a chart from the selected range", m: XLSX_CHART_TYPES }] },
  {
    g: "Sparklines",
    big: [
      it("insert.sparkline-line", "sparkLine", "Line", "Line sparklines: a small line chart in each cell"),
      it("insert.sparkline-column", "sparkColumn", "Column", "Column sparklines: a small column chart in each cell"),
      it("insert.sparkline-winloss", "sparkWinLoss", "Win/Loss", "Win/Loss sparklines: up for a gain, down for a loss"),
    ],
  },
  { g: "Filters", big: [it("insert.slicer", "slicer", "Slicer", "Slicer: buttons that filter a table or a PivotTable")] },
  { g: "Links", big: [it("insert.link", "link", "Link", "Link (Ctrl+K): the cell opens a web page, an email or a place in this workbook")] },
];

/** Conditional Formatting presets (`home.cf-*`): each writes a real `cfRule` over the selection. */
export const CF_PRESETS = [
  // Highlight Cells Rules that prompt for their value. These are loader-handled
  // dialog openers, not engine commands: they carry `o` (like Find's `find-open`)
  // instead of `c`, so ribbon-edit.test.mjs correctly skips them in its
  // "every bound id is mapped in the engine" check; the click opens the dialog,
  // which then sends a mapped `home.cf-rule:<json>` id (Part of #618).
  { i: "condFormat", l: "Greater Than…", t: "Greater Than…", o: "cf-gt", cf: "greaterThan" },
  { i: "condFormat", l: "Less Than…", t: "Less Than…", o: "cf-lt", cf: "lessThan" },
  { i: "condFormat", l: "Between…", t: "Between…", o: "cf-between", cf: "between" },
  { i: "condFormat", l: "Equal To…", t: "Equal To…", o: "cf-eq", cf: "equal" },
  { i: "condFormat", l: "Text that Contains…", t: "Text that Contains…", o: "cf-text", cf: "containsText" },
  it("home.cf-top10-items", "condFormat", "Top 10 Items"),
  it("home.cf-top10-percent", "condFormat", "Top 10 %"),
  it("home.cf-bottom10-items", "condFormat", "Bottom 10 Items"),
  it("home.cf-bottom10-percent", "condFormat", "Bottom 10 %"),
  it("home.cf-above-average", "condFormat", "Above Average"),
  it("home.cf-below-average", "condFormat", "Below Average"),
  it("home.cf-duplicate", "condFormat", "Duplicate Values"),
  it("home.cf-unique", "condFormat", "Unique Values"),
  it("home.cf-bar-blue", "condFormatBar", "Data Bar: Blue"),
  it("home.cf-bar-green", "condFormatBar", "Data Bar: Green"),
  it("home.cf-bar-red", "condFormatBar", "Data Bar: Red"),
  it("home.cf-bar-orange", "condFormatBar", "Data Bar: Orange"),
  it("home.cf-bar-lightblue", "condFormatBar", "Data Bar: Light Blue"),
  it("home.cf-bar-purple", "condFormatBar", "Data Bar: Purple"),
  it("home.cf-scale-gyr", "condFormatScale", "Color Scale: Green - Yellow - Red"),
  it("home.cf-scale-ryg", "condFormatScale", "Color Scale: Red - Yellow - Green"),
  it("home.cf-scale-gwr", "condFormatScale", "Color Scale: Green - White - Red"),
  it("home.cf-scale-rwg", "condFormatScale", "Color Scale: Red - White - Green"),
  it("home.cf-scale-bwr", "condFormatScale", "Color Scale: Blue - White - Red"),
  it("home.cf-scale-rwb", "condFormatScale", "Color Scale: Red - White - Blue"),
  it("home.cf-scale-wr", "condFormatScale", "Color Scale: White - Red"),
  it("home.cf-scale-rw", "condFormatScale", "Color Scale: Red - White"),
  it("home.cf-scale-wg", "condFormatScale", "Color Scale: White - Green"),
  it("home.cf-scale-gw", "condFormatScale", "Color Scale: Green - White"),
  it("home.cf-scale-gy", "condFormatScale", "Color Scale: Green - Yellow"),
  it("home.cf-scale-yg", "condFormatScale", "Color Scale: Yellow - Green"),
  it("home.cf-icons-3arrows", "condFormatIcons", "Icon Set: 3 Arrows"),
  it("home.cf-icons-3lights", "condFormatIcons", "Icon Set: 3 Traffic Lights"),
  it("home.cf-icons-3symbols", "condFormatIcons", "Icon Set: 3 Symbols"),
  it("home.cf-icons-3flags", "condFormatIcons", "Icon Set: 3 Flags"),
  it("home.cf-icons-4arrows", "condFormatIcons", "Icon Set: 4 Arrows"),
  it("home.cf-icons-5arrows", "condFormatIcons", "Icon Set: 5 Arrows"),
  it("home.cf-icons-5rating", "condFormatIcons", "Icon Set: 5 Ratings"),
  it("home.cf-icons-5quarters", "condFormatIcons", "Icon Set: 5 Quarters"),
  it("home.cf-icons-3arrows-gray", "condFormatIcons", "Icon Set: 3 Arrows (Gray)"),
  it("home.cf-icons-3triangles", "condFormatIcons", "Icon Set: 3 Triangles"),
  it("home.cf-icons-4arrows-gray", "condFormatIcons", "Icon Set: 4 Arrows (Gray)"),
  it("home.cf-icons-5arrows-gray", "condFormatIcons", "Icon Set: 5 Arrows (Gray)"),
  it("home.cf-icons-3lights-rimmed", "condFormatIcons", "Icon Set: 3 Traffic Lights (Rimmed)"),
  it("home.cf-icons-3signs", "condFormatIcons", "Icon Set: 3 Signs"),
  it("home.cf-icons-4lights", "condFormatIcons", "Icon Set: 4 Traffic Lights"),
  it("home.cf-icons-redtoblack", "condFormatIcons", "Icon Set: Red to Black"),
  it("home.cf-icons-3symbols-plain", "condFormatIcons", "Icon Set: 3 Symbols (Uncircled)"),
  it("home.cf-icons-3stars", "condFormatIcons", "Icon Set: 3 Stars"),
  it("home.cf-icons-4rating", "condFormatIcons", "Icon Set: 4 Ratings"),
  it("home.cf-icons-5boxes", "condFormatIcons", "Icon Set: 5 Boxes"),
  { i: "condFormat", l: "New Rule…", t: "New Rule…", o: "cf-new-rule", cf: "new" },
  it("home.cf-clear-selection", "condFormatClear", "Clear Rules from Selected Cells"),
  it("home.cf-clear-sheet", "condFormatClear", "Clear Rules from Entire Sheet"),
  it("home.cf-manage", "condFormat", "Manage Rules…"),
];

/**
 * Home > Conditional Formatting, laid out as Excel does (cf-menu.js draws it): a row with `m` opens a submenu, and one
 * whose entries are `bar-`, `scale-` or `icons-` presets is a gallery of preview tiles (`h` is a section heading, `sepBefore` a
 * rule above the entry). Every leaf is an entry of CF_PRESETS, so ids, labels and the engine commands are the ones the flat list had.
 * Left out because the engine cannot do them: A Date Occurring (no `timePeriod` rule), Solid Fill data bars (no x14
 * `gradient="0"`), and Clear Rules from this Table / PivotTable (no table or pivot scoped rules).
 */
const cfLeaf = (key) => {
  const x = CF_PRESETS.find((p) => p.c === key || p.o === key);
  if (!x) throw new Error(`Conditional Formatting menu: no preset ${key}`);
  return x;
};
const cfMore = (kind) => ({ i: "condFormat", l: "More Rules…", t: "More Rules…: build a rule in the New Formatting Rule dialog", o: "cf-new-rule", cf: "new", tid: `cf-more-${kind}` });
const cfTiles = (...ids) => ids.map((id) => cfLeaf(`home.cf-${id}`));
const cfGroups = (groups) => groups.flatMap(([h, ...ids]) => [{ h }, ...cfTiles(...ids)]);
export const CF_MENU = [
  { i: "condFormat", l: "Highlight Cells Rules", t: "Highlight Cells Rules: greater than, less than, between, equal to, text, duplicates", tid: "cf-highlight", m: [
    ...["cf-gt", "cf-lt", "cf-between", "cf-eq", "cf-text"].map(cfLeaf),
    ...cfTiles("duplicate", "unique"),
    cfMore("highlight"),
  ] },
  { i: "condFormat", l: "Top/Bottom Rules", t: "Top/Bottom Rules: top and bottom items and percent, above and below average", tid: "cf-topbottom", m: [
    ...cfTiles("top10-items", "top10-percent", "bottom10-items", "bottom10-percent", "above-average", "below-average"),
    cfMore("topbottom"),
  ] },
  { i: "condFormatBar", l: "Data Bars", t: "Data Bars: a bar in each cell, as long as its value", tid: "cf-databars", m: [
    ...cfGroups([["Gradient Fill", "bar-blue", "bar-green", "bar-red", "bar-orange", "bar-lightblue", "bar-purple"]]),
    cfMore("databars"),
  ] },
  { i: "condFormatScale", l: "Color Scales", t: "Color Scales: a colour in each cell, by its value", tid: "cf-colorscales", m: [
    ...cfTiles("scale-gyr", "scale-ryg", "scale-gwr", "scale-rwg", "scale-bwr", "scale-rwb", "scale-wr", "scale-rw", "scale-wg", "scale-gw", "scale-gy", "scale-yg"),
    cfMore("colorscales"),
  ] },
  { i: "condFormatIcons", l: "Icon Sets", t: "Icon Sets: an icon in each cell, by its value", tid: "cf-iconsets", m: [
    ...cfGroups([
      ["Directional", "icons-3arrows", "icons-3arrows-gray", "icons-3triangles", "icons-4arrows-gray", "icons-4arrows", "icons-5arrows-gray", "icons-5arrows"],
      ["Shapes", "icons-3lights", "icons-3lights-rimmed", "icons-3signs", "icons-4lights", "icons-redtoblack"],
      ["Indicators", "icons-3symbols", "icons-3symbols-plain", "icons-3flags"],
      ["Ratings", "icons-3stars", "icons-4rating", "icons-5quarters", "icons-5rating", "icons-5boxes"],
    ]),
    cfMore("iconsets"),
  ] },
  { ...cfLeaf("cf-new-rule"), sepBefore: 1 },
  { i: "condFormatClear", l: "Clear Rules", t: "Clear Rules: from the selected cells or from the entire sheet", tid: "cf-clear", m: cfTiles("clear-selection", "clear-sheet") },
  cfLeaf("home.cf-manage"),
];

/** Home > Borders: the face button repeats the last preset (Excel starts at Bottom Border); the caret lists the presets and the pen colour. */
export const BORDER_MENU = [
  it("home.border-bottom", "borderBottom", "Bottom Border"),
  it("home.border-top", "borderTop", "Top Border"),
  it("home.border-left", "borderLeft", "Left Border"),
  it("home.border-right", "borderRight", "Right Border"),
  it("home.border-none", "borderNone", "No Border"),
  it("home.border-all", "borderAll", "All Borders"),
  it("home.border-outside", "borderOutside", "Outside Borders"),
  it("home.border-thick-outside", "borderThick", "Thick Outside Borders"),
  it("home.border-bottom-double", "borderDouble", "Bottom Double Border"),
  it("home.border-thick-bottom", "borderThickBottom", "Thick Bottom Border"),
  it("home.border-top-bottom", "borderTopBottom", "Top and Bottom Border"),
  // Line Color and Line Style open the shared colour menu (color-menu.js) under the Borders button; the pen they set is
  // what the presets above draw with. They are menu-only entries, not engine commands.
  { i: "borderAll", l: "Line Color", t: "Line Color: the colour of borders drawn next", o: "border-line-color", pick: "border", sub: 1 },
  { i: "borderAll", l: "Line Style", t: "Line Style: the style of borders drawn next", o: "border-line-style", pick: "borderstyle", sub: 1 },
];

const BORDERS = [it("home.borders", "borderAll", "Borders", "Borders: repeat the last border applied to the selection"), { i: "chevDown", l: "", o: "borders-menu", t: "Borders options: all, outside, thick outside, bottom, top, left, right, double, thick bottom, top and bottom, none, line color, line style", m: BORDER_MENU }];

/** Excel's size list, in points. */
const XLSX_FONT_SIZES = [8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72];
/**
 * Excel's Paste options the editor can do (xlsx-paste-modes.js). Paste Special and Paste Link are not here: the editor has
 * no dialog for the first and the model no link for the second.
 */
const XLSX_PASTE_MENU = [
  it("home.paste", "paste", "Paste", "Paste (Ctrl+V)"),
  it("home.paste-values", "paste", "Values", "Paste Values: the displayed text, never a formula"),
  it("home.paste-formulas", "paste", "Formulas", "Paste Formulas: the copied formulas without a cut's move"),
  it("home.paste-formatting", "paste", "Formatting", "Paste Formatting: only the formats, merges and conditional formats of the cells copied here"),
  it("home.paste-transpose", "paste", "Transpose", "Paste Transpose: swap rows and columns of values"),
];
/** Excel's Clipboard: a big split Paste, then Cut, Copy and Format Painter as small labelled buttons. */
const XLSX_CLIP = {
  g: "Clipboard",
  big: [it("home.paste", "paste", "Paste", "Paste (Ctrl+V)"), splitBig("paste", "Paste", XLSX_PASTE_MENU)],
  rows: [[it("home.cut", "cut", "Cut", "Cut (Ctrl+X)", { lbl: 1 })], [{ ...copy, lbl: 1 }], [{ ...formatPainter, lbl: 1 }]],
};
/** Home > Editing > Fill: the editor's own Fill commands (Ctrl+D and Ctrl+R are two of them). */
const FILL_MENU = [
  it("home.fill-down", "fillDown", "Down", "Fill Down (Ctrl+D)"),
  it("home.fill-right", "fillRight", "Right", "Fill Right (Ctrl+R)"),
  it("home.fill-up", "fillUp", "Up", "Fill Up: copy the bottom cells of the selection upward"),
  it("home.fill-left", "fillLeft", "Left", "Fill Left: copy the rightmost cells of the selection leftward"),
  it("home.fill-series", "fillDown", "Series...", "Fill Series: linear, growth or date"),
];

/** Merge & Center's menu: the face is the first entry; the other three are the ones the engine runs. */
const MERGE_MENU = [
  it("home.merge-center", "mergeCenter", "Merge & Center", "Merge & Center: join the selected cells and center their value"),
  it("home.merge-across", "mergeCenter", "Merge Across", "Merge Across: join the cells of each row"),
  it("home.merge-cells", "mergeCenter", "Merge Cells", "Merge Cells: join the selected cells"),
  it("home.unmerge", "mergeCenter", "Unmerge Cells", "Unmerge Cells: split the merged cells"),
];
const MERGE = [it("home.merge-center", "mergeCenter", "Merge & Center", "Merge & Center"), { i: "chevDown", l: "", o: "merge-menu", t: "Merge options: Merge & Center, Merge Across, Merge Cells, Unmerge Cells", m: MERGE_MENU }];
/** Insert and Delete: the face acts on the selection (whole rows or columns directly, any other cells ask which way to shift). */
const INSERT_MENU = [
  it("cells.insert", "rowAdd", "Insert Cells...", "Insert cells and shift the others, or the selected rows or columns"),
  it("cells.insert-rows", "rowAdd", "Insert Sheet Rows", "Insert sheet rows above the selection"),
  it("cells.insert-columns", "colAdd", "Insert Sheet Columns", "Insert sheet columns left of the selection"),
  it("sheet.insert", "sheetAdd", "Insert Sheet", "Insert Sheet (Shift+F11): a new sheet before the active one"),
];
const DELETE_MENU = [
  it("cells.delete", "rowDel", "Delete Cells...", "Delete cells and shift the others, or the selected rows or columns"),
  it("cells.delete-rows", "rowDel", "Delete Sheet Rows", "Delete the selected sheet rows"),
  it("cells.delete-columns", "colDel", "Delete Sheet Columns", "Delete the selected sheet columns"),
  it("sheet.delete", "sheetDel", "Delete Sheet", "Delete the active sheet"),
];
/** Format > Hide & Unhide: a submenu of the Format menu. */
const HIDE_MENU = [
  it("format.hide-rows", "hidden", "Hide Rows", "Hide Rows (Ctrl+9)"),
  it("format.hide-columns", "hidden", "Hide Columns", "Hide Columns (Ctrl+0)"),
  it("sheet.hide", "hidden", "Hide Sheet", "Hide the active sheet"),
  it("format.unhide-rows", "hidden", "Unhide Rows", "Unhide Rows (Ctrl+Shift+9)"),
  it("format.unhide-columns", "hidden", "Unhide Columns", "Unhide Columns (Ctrl+Shift+0)"),
  it("sheet.unhide", "hidden", "Unhide Sheet...", "Unhide a hidden sheet"),
];
const PROTECT_TIP = "Protect Sheet: keep people from changing the locked cells";
/** Home > Cells > Format. Lock Cell is checked while the active cell is locked, which only a protected sheet acts on. */
const FORMAT_MENU = [
  it("format.row-height", "spacing", "Row Height...", "Row Height: set the height of the selected rows"),
  it("format.autofit-rows", "fitPage", "AutoFit Row Height", "AutoFit Row Height: fit the selected rows to their content"),
  it("format.column-width", "expandSpacing", "Column Width...", "Column Width: set the width of the selected columns"),
  it("format.autofit-columns", "fitWidth", "AutoFit Column Width", "AutoFit Column Width: fit the widest text of the selected columns"),
  it("format.default-width", "scaleUp", "Default Width...", "Default Width: the standard column width of this sheet"),
  { i: "hidden", l: "Hide & Unhide", t: "Hide & Unhide: rows, columns and sheets", tid: "format.hide-unhide", m: HIDE_MENU },
  it("sheet.rename", "text", "Rename Sheet", "Rename the active sheet"),
  it("sheet.move-copy", "duplicate", "Move or Copy Sheet...", "Move or copy the active sheet"),
  it("sheet.tab-color", "color", "Tab Color", "Tab Color: colour the active sheet's tab"),
  it("review.protect-sheet", "protect", "Protect Sheet...", PROTECT_TIP, { prot: 1 }),
  it("format.lock-cell", "protect", "Lock Cell", "Lock Cell: whether the selected cells can be changed while the sheet is protected"),
  it("format.cells", "numFmtNumber", "Format Cells...", "Format Cells (Ctrl+1)"),
];

/** Home > Alignment > Orientation: Excel's five angles (a second pick of the same one turns the text level) and the dialog. */
const ORIENTATION = {
  i: "orientation",
  l: "",
  t: "Orientation: turn the text to an angle or stack its letters",
  tid: "home.orientation",
  m: [
    it("home.orientation=counterclockwise", "orientation", "Angle Counterclockwise"),
    it("home.orientation=clockwise", "orientation", "Angle Clockwise"),
    it("home.orientation=vertical", "orientation", "Vertical Text"),
    it("home.orientation=up", "orientation", "Rotate Text Up"),
    it("home.orientation=down", "orientation", "Rotate Text Down"),
    it("home.alignment-settings", "cellText", "Format Cell Alignment...", "Format Cells, Alignment tab"),
  ],
};

const XLSX_HOME = [
  XLSX_CLIP,
  {
    g: "Font",
    rows: [
      [
        fontBox("home.font-name", "font", "Font", "Font", "font", "Font name list", FONT_NAMES),
        fontBox("home.font-size", "fontSize", "Font size", "Font size", "size", "Font size list", XLSX_FONT_SIZES),
        it("home.grow-font", "grow", "Increase font size"),
        it("home.shrink-font", "shrink", "Decrease font size"),
      ],
      [
        it("home.bold", "bold", "Bold", "Bold (Ctrl+B)", { p: 1 }),
        it("home.italic", "italic", "Italic", "Italic (Ctrl+I)", { p: 1 }),
        it("home.underline", "underline", "Underline", "Underline (Ctrl+U)", { p: 1 }),
        it("home.strikethrough", "strike", "Strikethrough", "Strikethrough (Ctrl+5)", { p: 1 }),
        ...BORDERS,
        ...colorSplit("home.fill-color", "fillColor", "Fill color", "fill"),
        ...colorSplit("home.font-color", "fontColor", "Font color", "font"),
      ],
    ],
  },
  {
    g: "Alignment",
    rows: [
      [it("home.align-top", "top", "Top align"), it("home.align-middle", "middle", "Middle align"), it("home.align-bottom", "bottom", "Bottom align"), ORIENTATION, it("home.wrap-text", "wrap", "Wrap text")],
      [it("home.align-left", "left", "Align left"), it("home.align-center", "center", "Center"), it("home.align-right", "right", "Align right"), it("home.indent-decrease", "outdent", "Decrease Indent"), it("home.indent-increase", "indent", "Increase Indent"), ...MERGE],
    ],
  },
  {
    g: "Number",
    rows: [
      [{ i: "numFmt", l: "Number format", t: "Number format", m: NUMBER_FORMATS, wide: 1, sm: 1, nf: 1 }],
      [it("home.accounting", "accounting", "Accounting number format"), it("home.percent", "percent", "Percent style"), it("home.comma", "comma", "Comma style"), it("home.decimal-increase", "decimalIncrease", "Increase Decimal"), it("home.decimal-decrease", "decimalDecrease", "Decrease Decimal")],
    ],
  },
  {
    g: "Styles",
    big: [
      { i: "condFormat", l: "Conditional Formatting", t: "Conditional Formatting: highlight, data bars, color scales and icon sets", m: CF_MENU, cfm: 1 },
      { i: "table", l: "Format as Table", t: "Format as Table: pick a style for the selected cells", tid: "home.format-as-table", tbl: 1, m: tableStyles() },
    ],
  },
  {
    g: "Cells",
    big: [
      it("cells.insert", "rowAdd", "Insert", "Insert cells, or the selected rows or columns"),
      splitBig("insert", "Insert", INSERT_MENU),
      it("cells.delete", "rowDel", "Delete", "Delete cells, or the selected rows or columns"),
      splitBig("delete", "Delete", DELETE_MENU),
      { ...menu("cellText", "Format", FORMAT_MENU, "Format: row height, column width, hide and unhide, sheet tabs and Format Cells"), tid: "cells.format" },
    ],
  },
  {
    g: "Editing",
    big: [
      menu("sum", "AutoSum", [
        it("home.autosum", "sum", "Sum", "Sum (Alt+=)"),
        it("home.autosum-average", "sum", "Average"),
        it("home.autosum-count", "sum", "Count Numbers"),
        it("home.autosum-max", "sum", "Max"),
        it("home.autosum-min", "sum", "Min"),
      ], "AutoSum (Alt+=)"),
      menu("fillDown", "Fill", FILL_MENU, "Fill: copy the selection down, right, up or left, or fill a series"),
      it("home.clear-contents", "clear", "Clear", "Clear contents"),
      menu("filter", "Sort & Filter", [
        it("data.sort-asc", "sortAsc", "Sort A to Z"),
        it("data.sort-desc", "sortDesc", "Sort Z to A"),
        it("data.sort-custom", "sortCustom", "Custom Sort...", "Sort by several columns"),
        it("data.filter", "filter", "Filter", "Filter (Ctrl+Shift+L)"),
        it("data.filter-clear", "filterClear", "Clear", "Clear filter"),
        it("data.filter-reapply", "filterReapply", "Reapply", "Reapply filter"),
      ], "Sort & Filter"),
      find.big[0],
    ],
  },
];

/** AutoSum's menu, as Home lists it; a fresh object each time because every control carries its own key. */
const autosumMenu = () =>
  menu("sum", "AutoSum", [
    it("home.autosum", "sum", "Sum", "Sum (Alt+=)"),
    it("home.autosum-average", "sum", "Average"),
    it("home.autosum-count", "sum", "Count Numbers"),
    it("home.autosum-max", "sum", "Max"),
    it("home.autosum-min", "sum", "Min"),
  ], "AutoSum (Alt+=)");

/**
 * Excel's Formulas tab, with the controls that work. Insert Function, Name Manager and Define Name open dialogs
 * (`xlsx-formulas.js`); the traces select the cells a formula reads or that read it (Ctrl+[ and Ctrl+]; no arrows are
 * drawn); Show Formulas is View's switch; Calculate Now is F9. Calculation Options, Calculate Sheet, Recently Used,
 * Error Checking and Remove Arrows have no engine behind them yet, so they are not listed.
 */
const XLSX_FORMULAS = [
  {
    g: "Function Library",
    big: [it("formulas.insert-function", "insertFunction", "Insert Function", "Insert Function (Shift+F3): pick a function from the list"), autosumMenu()],
  },
  {
    g: "Defined Names",
    big: [
      it("formulas.name-manager", "nameManager", "Name Manager", "Name Manager (Ctrl+F3): the names defined in this workbook"),
      it("formulas.define-name", "defineName", "Define Name", "Define Name: give the selected cells a name"),
    ],
  },
  {
    g: "Formula Auditing",
    big: [
      it("formulas.trace-precedents", "tracePrecedents", "Trace Precedents", "Trace Precedents: draw arrows from the cells the active cell's formula reads. Press again to go a level further"),
      it("formulas.trace-dependents", "traceDependents", "Trace Dependents", "Trace Dependents: draw arrows to the cells whose formulas read the active cell. Press again to go a level further"),
      it("formulas.remove-arrows", "removeArrows", "Remove Arrows", "Remove Arrows: take away the arrows Trace Precedents and Trace Dependents drew"),
      it("formulas.evaluate", "evaluateFormula", "Evaluate Formula", "Evaluate Formula: work out the active cell's formula one part at a time"),
      it("formulas.show-formulas", "showFormulas", "Show Formulas", "Show Formulas (Ctrl+`): show the formulas in the cells instead of their values", { p: 1, vw: "vf" }),
    ],
  },
  {
    g: "Calculation",
    big: [it("formulas.calculate-now", "calcNow", "Calculate Now", "Calculate Now (F9): recalculate volatile formulas such as NOW and TODAY")],
  },
];

/**
 * Excel's Page Layout tab, for the settings the engine writes (`page.*` commands: one undo step each, refused with a
 * code when the value is not valid). Each control follows the active sheet's own setup, which the engine hands the
 * frame as `data-pl` on the active sheet tab; `pg` names the key a menu entry is checked against, `pgNeed` the key
 * that must be set for the entry to be enabled. Print Titles opens a small dialog (`xlsx-page-layout.js`). Header and
 * Footer, Background, Breaks and Themes are not listed: nothing behind them yet. Print Titles are saved but the
 * viewer's own print does not repeat them on every page yet, and says so.
 */
const pageChoice = (c, l, t, pg, i) => it(c, i, l, t, { pg });
const XLSX_PAGE_LAYOUT = [
  {
    g: "Page Setup",
    big: [
      menu("moderateMargins", "Margins", [
        pageChoice("page.margins:normal", "Normal", "Normal margins: 0.75 in top and bottom, 0.7 in left and right", ["m", "normal"], "moderateMargins"),
        pageChoice("page.margins:wide", "Wide", "Wide margins: 1 in on every side", ["m", "wide"], "wideMargins"),
        pageChoice("page.margins:narrow", "Narrow", "Narrow margins: 0.75 in top and bottom, 0.25 in left and right", ["m", "narrow"], "narrowMargins"),
        // Shown only while the sheet holds margins that are none of the three; it reports them and cannot be picked.
        { ...pageChoice(undefined, "Custom", "This sheet's own margins", ["m", "custom"], "moderateMargins"), tid: "page.margins-custom", pgOnly: "custom" },
      ],"Margins: how much blank space the printed page keeps around the sheet"),
      menu("landscape", "Orientation", [pageChoice("page.orientation:portrait", "Portrait", "Print the page upright", ["o", "p"], "landscape"), pageChoice("page.orientation:landscape", "Landscape", "Print the page on its side", ["o", "l"], "landscape")], "Orientation: print upright or on the side"),
      menu("pageBreak", "Size", [
        pageChoice("page.size:1", "Letter", "Letter: 8.5 x 11 in", ["p", 1], "pageBreak"),
        pageChoice("page.size:5", "Legal", "Legal: 8.5 x 14 in", ["p", 5], "pageBreak"),
        pageChoice("page.size:9", "A4", "A4: 210 x 297 mm", ["p", 9], "pageBreak"),
        pageChoice("page.size:8", "A3", "A3: 297 x 420 mm", ["p", 8], "pageBreak"),
        pageChoice("page.size:3", "Tabloid", "Tabloid: 11 x 17 in", ["p", 3], "pageBreak"),
      ], "Size: the paper this sheet is printed on"),
      menu("table", "Print Area", [
        it("page.print-area-set", "table", "Set Print Area", "Print only the selected cells"),
        it("page.print-area-clear", "table", "Clear Print Area", "Print the whole sheet again", { pgNeed: "pa" }),
      ], "Print Area: the cells of this sheet that are printed"),
      it("page.print-titles-dialog", "pageBreak", "Print Titles", "Print Titles: choose the rows that repeat at the top of every printed page"),
    ],
  },
  {
    g: "Scale to Fit",
    rows: [
      [menu("fitWidth", "Width", [pageChoice("page.fit-width:0", "Automatic", "Do not shrink the printout to a number of pages wide", ["fw", 0], "fitWidth"), pageChoice("page.fit-width:1", "1 page", "Shrink the printout to one page wide", ["fw", 1], "fitWidth"), pageChoice("page.fit-width:2", "2 pages", "Shrink the printout to two pages wide", ["fw", 2], "fitWidth")], "Width: shrink the printout to fit this many pages wide")],
      [menu("fitPage", "Height", [pageChoice("page.fit-height:0", "Automatic", "Do not shrink the printout to a number of pages tall", ["fh", 0], "fitPage"), pageChoice("page.fit-height:1", "1 page", "Shrink the printout to one page tall", ["fh", 1], "fitPage"), pageChoice("page.fit-height:2", "2 pages", "Shrink the printout to two pages tall", ["fh", 2], "fitPage")], "Height: shrink the printout to fit this many pages tall")],
      [it("page.scale", "zoom100", "Scale", "Scale: stretch or shrink the printout to a percentage of its normal size (10 to 400). Off while Width or Height is set.", { sz: "scale" })],
    ],
  },
  {
    g: "Sheet Options",
    rows: [
      [
        it("view.gridlines", "accept", "View Gridlines", "Show or hide the gridlines on this sheet", { cb: 1, vw: "vg", tid: "page.gridlines-view" }),
        it("view.headings", "accept", "View Headings", "Show or hide the row and column headings on this sheet", { cb: 1, vw: "vh", tid: "page.headings-view" }),
      ],
      [
        it("page.gridlines-print", "accept", "Print Gridlines", "Print the gridlines of this sheet", { cb: 1, pg: "gp" }),
        it("page.headings-print", "accept", "Print Headings", "Print the row and column headings of this sheet", { cb: 1, pg: "hp" }),
      ],
    ],
  },
  // The frame's own print (`print.js`, also File > Print and Ctrl+P): a shell command, not an engine edit, so `o`/`a` and not `c`.
  { g: "Print", big: [{ i: "print", l: "Print", t: "Print (Ctrl+P): open the print preview", o: "cmd", a: "file.print", tid: "page.print" }] },
];

const XLSX_DATA = [
  { g: "Refresh", big: [it("data.refresh-all", "refresh", "Refresh All", "Refresh All: work every PivotTable out again from its data as it is now")] },
  {
    g: "Sort & Filter",
    big: [
      it("data.sort-asc", "sortAsc", "Sort A to Z"),
      it("data.sort-desc", "sortDesc", "Sort Z to A"),
      it("data.sort-custom", "sortCustom", "Custom Sort", "Custom Sort: sort by several columns"),
      it("data.filter", "filter", "Filter", "Filter (Ctrl+Shift+L)", { p: 1 }),
    ],
    rows: [
      [it("data.filter-clear", "filterClear", "Clear", "Clear filter", { lbl: 1 })],
      [it("data.filter-reapply", "filterReapply", "Reapply", "Reapply filter", { lbl: 1 })],
    ],
  },
  {
    g: "Data Tools",
    big: [
      it("data.text-to-columns", "textToColumns", "Text to Columns", "Text to Columns: split one column of text into several"),
      it("data.flash-fill", "flashFill", "Flash Fill", "Flash Fill (Ctrl+E): fill the column from one or two examples you typed beside your data"),
      it("data.remove-duplicates", "removeDuplicates", "Remove Duplicates", "Remove Duplicates: delete rows that repeat an earlier row"),
      it("data.validation", "validation", "Data Validation", "Data Validation: restrict what can be typed"),
    ],
  },
  {
    g: "Forecast",
    big: [
      { ...menu("whatIf", "What-If Analysis", [
        it("data.goal-seek", "whatIf", "Goal Seek...", "Goal Seek: find the input that gives a formula the result you want"),
        it("data.data-table", "table", "Data Table...", "Data Table: a formula's results for a range of inputs"),
      ], "What-If Analysis: Goal Seek and Data Table"), tid: "what-if" },
    ],
  },
  {
    g: "Outline",
    big: [
      it("data.group", "groupLines", "Group", "Group rows or columns so they can be hidden together (Alt+Shift+Right)"),
      {
        ...menu("ungroupLines", "Ungroup", [
          it("data.ungroup", "ungroupLines", "Ungroup...", "Ungroup rows or columns (Alt+Shift+Left)"),
          it("data.clear-outline", "ungroupLines", "Clear Outline", "Clear Outline: remove every group on this sheet"),
        ], "Ungroup rows or columns"),
        tid: "ungroup-menu",
      },
      it("data.subtotal", "subtotal", "Subtotal", "Subtotal: add a total row under each group of equal values, and group the rows"),
    ],
    rows: [
      [it("data.show-detail", "showDetail", "Show Detail", "Show Detail: open the group at the active cell", { lbl: 1 })],
      [it("data.hide-detail", "hideDetail", "Hide Detail", "Hide Detail: close the group at the active cell", { lbl: 1 })],
    ],
  },
];

/** Review > Comments: the pane toggle and Previous / Next Comment (read-only viewers get these too). */
const COMMENT_NAV = [
  { i: "prevComment", l: "Previous", t: "Go to the previous comment", cs: -1 },
  { i: "nextComment", l: "Next", t: "Go to the next comment", cs: 1 },
  { i: "commentPane", l: "Comments", t: "Show or hide the comments pane", cp: 1, p: 1 },
];

/**
 * Review > Comments and Notes. New Comment opens a draft for the active cell in the comments pane, or answers the comment
 * it has (lazy/xlsx-comments.js). Notes are Excel's legacy comments: New and Edit open the inline editor in
 * `xlsx-notes.js`; the others are engine commands.
 */
const XLSX_REVIEW = [
  {
    g: "Comments",
    big: [
      { i: "commentNew", l: "New Comment", t: "New Comment (Ctrl+Shift+F2): on the active cell", cm: "new" },
      { i: "commentDel", l: "Delete", t: "Delete the comment of the active cell and its replies", cm: "delete" },
      ...COMMENT_NAV,
    ],
  },
  {
    g: "Notes",
    big: [
      it("review.new-note", "noteAdd", "New Note", "New Note (Shift+F2)"),
      it("review.edit-note", "noteEdit", "Edit Note", "Edit Note (Shift+F2)"),
      it("review.delete-note", "noteDel", "Delete Note"),
      it("review.toggle-note", "noteShow", "Show/Hide Note"),
      it("review.show-all-notes", "noteShowAll", "Show All Notes"),
    ],
  },
  {
    g: "Protect",
    big: [it("review.protect-sheet", "protect", "Protect Sheet", PROTECT_TIP, { prot: 1 })],
  },
];

/** PowerPoint's Slide Show groups for the controls the viewer has: Start Slide Show, then Monitors (Presenter View). */
const slideShow = [
  {
    g: "Start Slide Show",
    big: [
      { i: "slideShowStart", l: "From Beginning", t: "Start the slide show from the first slide (F5)", ss: "begin" },
      { i: "slideShowCurrent", l: "From Current Slide", t: "Start the slide show from the current slide (Shift+F5)", ss: "current" },
    ],
  },
  {
    g: "Monitors",
    big: [{ i: "slideShowPresenter", l: "Use Presenter View", t: "Start the slide show with Presenter View: notes, next slide and a timer in a second window (Alt+F5: in this window)", tid: "presenter-view", ss: "presenter" }],
  },
  {
    // Set Up Slide Show (#1443): the show type, looping, timings, animations and the slides to play, saved in the file.
    g: "Set Up",
    big: [
      it("slideshow.setup", "slideShowSetup", "Set Up Slide Show", "Set up the slide show: presented by a speaker, browsed in a window or a kiosk; looping, timings and which slides", { dlg: "showsetup" }),
      it("home.hide-slide", "hideSlide", "Hide Slide", "Hide the current slide from the slide show"),
    ],
    rows: [[it("slideshow.use-timings", "accept", "Use Timings", "Advance slides by their saved timings during the show", { cb: 1, pck: "pstime" })]],
  },
];
/**
 * @param {'xlsx'|'docx'|'pptx'} format
 * @param {string} unit  Sheet | Page | Slide
 * @param {boolean} edit editor commands are wired for this format and the element is writable
 */
/**
 * Hide a Pages command once the WASM strip is up and does not emit it.
 * PowerPoint and Word only. Excel keeps its own controls. Before chrome
 * HTML arrives the button stays (the caller disables it) so the ribbon
 * does not flash empty on open.
 */
export function officeCommandHidden(format, chromeReady, present) {
  if (format !== "pptx" && format !== "docx") return false;
  if (!chromeReady) return false;
  return !present;
}

/** Word's Table Layout tab: rows and columns at the caret's cell. Ids are engine `tablelayout.*` commands. */
const TABLE_LAYOUT = [
  {
    g: "Rows & Columns",
    big: [
      it("tablelayout.row-above", "rowAdd", "Insert Above", "Insert a row above the caret's row"),
      it("tablelayout.row-below", "rowAdd", "Insert Below", "Insert a row below the caret's row"),
      it("tablelayout.col-left", "colAdd", "Insert Left", "Insert a column to the left of the caret's column"),
      it("tablelayout.col-right", "colAdd", "Insert Right", "Insert a column to the right of the caret's column"),
    ],
  },
  {
    g: "Delete",
    big: [
      it("tablelayout.delete-row", "rowDel", "Delete Row", "Delete the caret's row"),
      it("tablelayout.delete-column", "colDel", "Delete Column", "Delete the caret's column"),
      it("tablelayout.delete-table", "tableDel", "Delete Table", "Delete the whole table"),
    ],
  },
];

/** Design > Variants > Colors: a built-in scheme (checked against the chrome's `pthc`) with its swatch strip. */
const slug = (name) => name.toLowerCase().replace(/[^a-z0-9]+/g, "-");
const THEME_COLORS_MENU = [
  ...COLOR_SCHEMES.map(([name, ...hex]) =>
    it(`design.colors=${JSON.stringify({ scheme: name })}`, "fontColor", name, `Theme colours: ${name}`, { chk: "pthc", v: name, cs: hex, tid: `design.colors-${slug(name)}` }),
  ),
  it("design.colors", "fontColor", "Customize Colors…", "Pick each theme colour", { dlg: "themecolors", tid: "design.colors-custom" }),
];
/** Design > Variants > Fonts: a built-in heading and body pair (checked against the chrome's `pthf`). */
const THEME_FONTS_MENU = [
  ...FONT_SCHEMES.map(([name, major, minor]) =>
    it(`design.fonts=${JSON.stringify({ scheme: name })}`, "font", name, `Headings: ${major}. Body: ${minor}`, { chk: "pthf", v: name, tid: `design.fonts-${slug(name)}` }),
  ),
  it("design.fonts", "font", "Customize Fonts…", "Pick the heading and body fonts", { dlg: "themefonts", tid: "design.fonts-custom" }),
];
/** Design > Themes (#1429): a colour set and a font set applied together; mirrors the engine's BUILTIN_THEMES. */
const THEMES = [
  ["Office", "Office", "Office"],
  ["Office 2013 - 2022", "Office 2013 - 2022", "Office 2013 - 2022"],
  ["Office 2007 - 2010", "Office 2007 - 2010", "Office 2007 - 2010"],
  ["Slate", "Grayscale", "Arial"],
  ["Ocean", "Blue", "Century Gothic"],
  ["Harbor", "Blue Green", "Tw Cen MT"],
  ["Forest", "Green", "Gill Sans MT"],
  ["Meadow", "Green Yellow", "Candara"],
  ["Sunset", "Orange Red", "Trebuchet MS"],
  ["Berry", "Red Violet", "Georgia"],
  ["Dusk", "Violet II", "Corbel"],
  ["Median", "Median", "Tw Cen MT"],
  ["Paper", "Paper", "Garamond"],
  ["Marquee", "Marquee", "Franklin Gothic"],
  ["Slipstream", "Slipstream", "Verdana"],
  ["Aspect", "Aspect", "Cambria"],
];
const THEMES_MENU = THEMES.map(([name, colors, fonts]) =>
  it(`design.theme=${JSON.stringify({ theme: name })}`, "fontColor", name, `Theme ${name}: ${colors} colours, ${fonts} fonts`, {
    cs: (COLOR_SCHEMES.find(([n]) => n === colors) || []).slice(1),
    tid: `design.theme-${slug(name)}`,
  }),
);
/** A Table Design style item: the engine takes the built-in style by name and the chrome reports the current one (`ptstyle`). */
const tableStyle = (name, label) => it(`tabledesign.style=${name}`, "table", label || name, `Table style: ${name}`, { chk: "ptstyle", v: name });
/** PowerPoint's Table Styles gallery, one submenu per family: the plain style (where there is one), then each accent. */
const TABLE_STYLES_MENU = [
  tableStyle("No Style, No Grid"),
  tableStyle("No Style, Table Grid"),
  ...["Themed Style 1", "Themed Style 2", "Light Style 1", "Light Style 2", "Light Style 3", "Medium Style 1", "Medium Style 2", "Medium Style 3", "Medium Style 4", "Dark Style 1"].map((f) => ({
    i: "table",
    l: f,
    t: `${f} styles`,
    tid: `tabledesign.style-${f.toLowerCase().replace(/\s+/g, "-")}`,
    m: [...(f.startsWith("Themed") ? [] : [tableStyle(f)]), ...[1, 2, 3, 4, 5, 6].map((a) => tableStyle(`${f} - Accent ${a}`, `Accent ${a}`))],
  })),
  {
    i: "table",
    l: "Dark Style 2",
    t: "Dark Style 2 styles",
    tid: "tabledesign.style-dark-style-2",
    m: [tableStyle("Dark Style 2"), ...["1/Accent 2", "3/Accent 4", "5/Accent 6"].map((a) => tableStyle(`Dark Style 2 - Accent ${a}`, `Accent ${a}`))],
  },
  it("tabledesign.style=clear", "tableDel", "Clear Table", "Clear the table style (No Style, No Grid)"),
];

/** Table Design > Borders: the edges PowerPoint's menu sets on the selected cells, drawn with a 1 pt black pen. */
const TABLE_BORDERS_MENU = [
  ["none", "borderNone", "No Border"],
  ["all", "borderAll", "All Borders"],
  ["outside", "borderOutside", "Outside Borders"],
  ["inside", "borderAll", "Inside Borders"],
  ["top", "borderTop", "Top Border"],
  ["bottom", "borderBottom", "Bottom Border"],
  ["left", "borderLeft", "Left Border"],
  ["right", "borderRight", "Right Border"],
  ["inside-horizontal", "borderTopBottom", "Inside Horizontal Border"],
  ["inside-vertical", "borderAll", "Inside Vertical Border"],
].map(([v, i, l]) => it(`tabledesign.borders=${v}`, i, l, `${l} on the selected cells`));

/**
 * PowerPoint's Table Design tab (#1427): the Table Style Options checks (`pck` reads each off the engine's chrome), the
 * Table Styles gallery, and Shading and Borders for the cells selected (the caret's cell, else the whole table).
 */
const PPTX_TABLE_DESIGN = [
  {
    g: "Table Style Options",
    rows: [
      [
        it("tabledesign.header-row", "accept", "Header Row", "Format the first row of the table specially", { cb: 1, pck: "pthr" }),
        it("tabledesign.total-row", "accept", "Total Row", "Format the last row of the table specially", { cb: 1, pck: "pttr" }),
        it("tabledesign.banded-rows", "accept", "Banded Rows", "Shade even and odd rows differently", { cb: 1, pck: "ptbr" }),
      ],
      [
        it("tabledesign.first-column", "accept", "First Column", "Format the first column of the table specially", { cb: 1, pck: "ptfc" }),
        it("tabledesign.last-column", "accept", "Last Column", "Format the last column of the table specially", { cb: 1, pck: "ptlc" }),
        it("tabledesign.banded-columns", "accept", "Banded Columns", "Shade even and odd columns differently", { cb: 1, pck: "ptbc" }),
      ],
    ],
  },
  {
    g: "Table Styles",
    big: [{ ...menu("table", "Table Styles", TABLE_STYLES_MENU, "Pick a style for the table"), tid: "tabledesign.styles" }],
    rows: [
      colorSplit("tabledesign.shading", "fill", "Shading", "shading", { lbl: 1 }),
      [{ ...menu("borderAll", "Borders", TABLE_BORDERS_MENU, "Borders on the selected cells"), tid: "tabledesign.borders", lbl: 1 }],
    ],
  },
];

/**
 * PowerPoint's Transitions tab (#1431): the gallery sets this slide's transition (`transitions.effect`), Effect Options
 * its direction, and Timing its duration, how it advances (on a click and/or after a time) and Apply To All. The checks
 * follow the slide's transition from the chrome (`data-ptr…`). The engine refuses an option the effect does not take.
 */
const TRANSITION_EFFECTS = [
  ["none", "None"],
  ["cut", "Cut"],
  ["fade", "Fade"],
  ["push", "Push"],
  ["wipe", "Wipe"],
  ["split", "Split"],
  ["pull", "Uncover"],
  ["cover", "Cover"],
  ["randomBar", "Random Bars"],
  ["circle", "Shape"],
  ["zoom", "Zoom"],
  ["dissolve", "Dissolve"],
];
const TRANSITION_OPTIONS = [
  ["l", "From Right"],
  ["r", "From Left"],
  ["u", "From Bottom"],
  ["d", "From Top"],
  ["lu", "From Bottom-Right"],
  ["ru", "From Bottom-Left"],
  ["ld", "From Top-Right"],
  ["rd", "From Top-Left"],
  ["horz", "Horizontal"],
  ["vert", "Vertical"],
  ["in", "In"],
  ["out", "Out"],
];
const PPTX_TRANSITIONS = [
  {
    g: "Transition to This Slide",
    big: [
      { ...menu("transition", "Transitions", TRANSITION_EFFECTS.map(([v, l]) => it(`transitions.effect=${v}`, "transition", l, `Transition: ${l}`, { chk: "ptreffect", v }))), tid: "transitions.gallery" },
      { ...menu("effectOptions", "Effect Options", TRANSITION_OPTIONS.map(([v, l]) => it(`transitions.options=${v}`, "effectOptions", l, `Effect option: ${l}`, { chk: "ptrdir", v }))), tid: "transitions.effect-options" },
    ],
  },
  {
    g: "Timing",
    rows: [
      [
        { ...menu("timer", "Duration", ["0.5", "0.75", "1", "1.5", "2", "3"].map((v) => it(`transitions.duration=${v}`, "timer", `${v} s`, `Duration: ${v} seconds`, { chk: "ptrdur", v }))), tid: "transitions.duration" },
        it("transitions.apply-all", "duplicate", "Apply To All", "Use this slide's transition and timing on every slide"),
      ],
      [
        it("transitions.on-click", "accept", "On Mouse Click", "Advance to the next slide on a click", { cb: 1, pck: "ptrclick" }),
        { ...menu("timer", "After", [it("transitions.after=off", "timer", "Off", "Do not advance by itself"), ...["1", "2", "3", "5", "10"].map((v) => it(`transitions.after=${v}`, "timer", `${v} s`, `Advance after ${v} seconds`, { chk: "ptrafter", v }))]), tid: "transitions.after" },
      ],
    ],
  },
];

/**
 * PowerPoint's Animations tab (#1431): Entrance, Emphasis and Exit set the selected shapes' effect in place of what they
 * had (`animations.effect=<class>:<name>`), Add Animation adds one more, Effect Options sets a Fly or Wipe direction, and
 * Timing sets how the effect starts, its duration and delay and its place in the play order. The checks follow the
 * first selected shape's effect from the chrome (`data-pan…`). The Slide Show plays what is saved.
 */
const ANIMATION_EFFECTS = {
  entr: [["appear", "Appear"], ["fade", "Fade"], ["fly", "Fly In"], ["wipe", "Wipe"], ["zoom", "Zoom"], ["float", "Float In"]],
  emph: [["pulse", "Pulse"], ["spin", "Spin"], ["grow", "Grow/Shrink"]],
  exit: [["appear", "Disappear"], ["fade", "Fade"], ["fly", "Fly Out"], ["wipe", "Wipe"], ["zoom", "Zoom"], ["float", "Float Out"]],
};
const ANIMATION_CLASSES = [
  ["entr", "Entrance"],
  ["emph", "Emphasis"],
  ["exit", "Exit"],
];
const ANIMATION_DIRECTIONS = [
  ["bottom", "From Bottom"],
  ["left", "From Left"],
  ["right", "From Right"],
  ["top", "From Top"],
];
const ANIMATION_STARTS = [
  ["click", "On Click"],
  ["with", "With Previous"],
  ["after", "After Previous"],
];
const animationMenu = (cls, label, cmd) =>
  ANIMATION_EFFECTS[cls].map(([v, l]) =>
    it(`${cmd}=${cls}:${v}`, "animation", cmd === "animations.add" ? `${label}: ${l}` : l, `${label} effect: ${l}`, cmd === "animations.effect" ? { chk: "paneff", v: `${cls}:${v}` } : undefined),
  );
const PPTX_ANIMATIONS = [
  {
    g: "Animation",
    big: [
      it("animations.effect=none", "trash", "None", "Remove the selected shapes' animations"),
      ...ANIMATION_CLASSES.map(([cls, l]) => ({ ...menu("animation", l, animationMenu(cls, l, "animations.effect"), `${l} effects for the selected shapes`), tid: `animations.${cls}` })),
      { ...menu("effectOptions", "Effect Options", ANIMATION_DIRECTIONS.map(([v, l]) => it(`animations.options=${v}`, "effectOptions", l, `Direction: ${l}`, { chk: "pandir", v }))), tid: "animations.effect-options" },
    ],
  },
  {
    g: "Advanced Animation",
    big: [
      { ...menu("animation", "Add Animation", ANIMATION_CLASSES.flatMap(([cls, l]) => animationMenu(cls, l, "animations.add")), "Add another effect to the selected shapes"), tid: "animations.add" },
      // The slide's effects in play order, to pick, retime, reorder or remove one (lazy/pptx-animation-pane.js).
      { i: "animPane", l: "Animation Pane", t: "Animation Pane: list the slide's effects in play order to reorder, retime or remove one", ap: 1, p: 1, tid: "animation-pane" },
    ],
  },
  {
    g: "Timing",
    rows: [
      [
        { ...menu("timer", "Start", ANIMATION_STARTS.map(([v, l]) => it(`animations.start=${v}`, "timer", l, `Start: ${l}`, { chk: "panstart", v }))), tid: "animations.start" },
        it("animations.move-earlier", "moveEarlier", "Move Earlier", "Play the selected shapes' effects one place earlier"),
      ],
      [
        { ...menu("timer", "Duration", ["0.25", "0.5", "0.75", "1", "1.5", "2", "3"].map((v) => it(`animations.duration=${v}`, "timer", `${v} s`, `Duration: ${v} seconds`, { chk: "pandur", v }))), tid: "animations.duration" },
        it("animations.move-later", "moveLater", "Move Later", "Play the selected shapes' effects one place later"),
      ],
      [{ ...menu("timer", "Delay", ["0", "0.25", "0.5", "1", "2"].map((v) => it(`animations.delay=${v}`, "timer", `${v} s`, `Delay: ${v} seconds`, { chk: "pandelay", v }))), tid: "animations.delay" }],
    ],
  },
];

/**
 * PowerPoint's Table Layout tab, for what the engine does: Rows & Columns at the cell with the caret (`tablelayout.*`),
 * Delete, Merge (Merge Cells on the cells selected as a range, Split Cells from the cell with the caret, which opens a
 * small dialog: `spl`) and Alignment (where the text of the selected cells sits in them). Cell Size, Table Size, Arrange and
 * Text Direction are not here: the engine has no cell sizes to set, and the painter draws no vertical text.
 */
const PPTX_TABLE_LAYOUT = [
  {
    g: "Rows & Columns",
    big: [
      it("tablelayout.row-above", "rowAdd", "Insert Above"),
      it("tablelayout.row-below", "rowAdd", "Insert Below"),
      it("tablelayout.col-left", "colAdd", "Insert Left"),
      it("tablelayout.col-right", "colAdd", "Insert Right"),
    ],
  },
  {
    g: "Delete",
    big: [
      it("tablelayout.delete-column", "colDel", "Delete Columns"),
      it("tablelayout.delete-row", "rowDel", "Delete Rows"),
      it("table.delete", "tableDel", "Delete Table"),
    ],
  },
  {
    g: "Merge",
    big: [
      it("tablelayout.merge", "mergeCenter", "Merge Cells", "Merge the selected cells into one cell"),
      it("tablelayout.split", "splitCells", "Split Cells", "Split the merged cell back into its cells", { spl: 1 }),
    ],
  },
  {
    // Cell Size (#1427): the boxes show the picked cell's row height and column width (`data-ptch` / `data-ptcw`).
    g: "Cell Size",
    rows: [
      [it("tablelayout.height", "sizeHeight", "Height", "Table Row Height: the height of the selected rows", { sz: "cellh" }), it("tablelayout.distribute-rows", "distributeV", "Distribute Rows", "Make the selected rows (all rows with only one picked) the same height", { lbl: 1 })],
      [it("tablelayout.width", "sizeWidth", "Width", "Table Column Width: the width of the selected columns", { sz: "cellw" }), it("tablelayout.distribute-columns", "distributeH", "Distribute Columns", "Make the selected columns (all columns with only one picked) the same width", { lbl: 1 })],
    ],
  },
  {
    g: "Alignment",
    big: [
      it("tablelayout.anchor-top", "alignTop", "Align Top", "Align the text to the top of the cell", { p: 1 }),
      it("tablelayout.anchor-middle", "alignMiddle", "Center Vertically", "Center the text between the top and bottom of the cell", { p: 1 }),
      it("tablelayout.anchor-bottom", "alignBottom", "Align Bottom", "Align the text to the bottom of the cell", { p: 1 }),
      {
        ...menu("moderateMargins", "Cell Margins", [
          it("tablelayout.margins=normal", "moderateMargins", "Normal", "Cell margins: 0.1\" left and right, 0.05\" top and bottom"),
          it("tablelayout.margins=none", "narrowMargins", "None", "Cell margins: none"),
          it("tablelayout.margins=narrow", "narrowMargins", "Narrow", "Cell margins: 0.05\" on every side"),
          it("tablelayout.margins=wide", "moderateMargins", "Wide", "Cell margins: 0.15\" on every side"),
        ], "Cell Margins: the space between the cell's border and its text"),
        tid: "tablelayout.margins",
      },
    ],
  },
];

/** An entry of the Arrange menu, for another menu to list too (a copy: each menu numbers its own entries). */
const arrangeEntry = (c) => ({ ...ARRANGE_MENU.find((x) => x.c === c) });
/**
 * A number box of the Size group: a typed value with spinner buttons (ribbon/size-box.js). `sz` names the box:
 * `height`, `width` (inches by default; "5 cm", "72 pt" and the like are read by the engine) or `rotation` (degrees).
 * The box shows the value the engine reports for the selected shapes and is blank when they differ.
 */
const sizeBox = (c, i, l, t, sz) => it(c, i, l, t, { sz });
/**
 * Shape Format > Text: PowerPoint's Format Shape > Text Box settings (#1423). AutoFit writes `a:noAutofit`,
 * `a:normAutofit` (shrink text on overflow) or `a:spAutoFit` (resize shape to fit text); Wrap text in shape `@wrap`;
 * the margin presets `@lIns`/`@tIns`/`@rIns`/`@bIns` (Normal is PowerPoint's 0.1" / 0.05"). Exact margins in points go
 * through `format.text-margins` with `left`/`top`/`right`/`bottom` from code.
 */
const TEXT_BOX_MENU = [
  it("format.autofit=none", "text", "Do Not Autofit", "Do not autofit", { chk: "pautofit", v: "none" }),
  it("format.autofit=shrink-text", "shrink", "Shrink Text on Overflow", "Shrink text on overflow", { chk: "pautofit", v: "shrink-text" }),
  it("format.autofit=resize-shape", "sizeHeight", "Resize Shape to Fit Text", "Resize shape to fit text", { chk: "pautofit", v: "resize-shape" }),
  it("format.wrap-text=on", "wrap", "Wrap Text in Shape", "Wrap text in shape", { chk: "pwrap", v: "on" }),
  it("format.wrap-text=off", "text", "Do Not Wrap Text", "Do not wrap text in shape", { chk: "pwrap", v: "off" }),
  it("format.text-margins=normal", "moderateMargins", "Normal Margins", "Text box margins: normal (0.1\" left and right, 0.05\" top and bottom)"),
  it("format.text-margins=narrow", "narrowMargins", "Narrow Margins", "Text box margins: narrow (0.05\")"),
  it("format.text-margins=none", "narrowMargins", "No Margins", "Text box margins: none"),
];
/**
 * Picture Format (#1424): Crop to an aspect ratio trims the whole image equally from both sides (`a:srcRect`), keeping
 * its scale; exact sides in percent go through `picture.crop` with `left`/`top`/`right`/`bottom` from code. Reset Picture
 * removes the crop and brings the whole image back.
 */
const CROP_MENU = [
  ["1:1", "Square 1:1"],
  ["4:3", "Landscape 4:3"],
  ["3:2", "Landscape 3:2"],
  ["16:9", "Landscape 16:9"],
  ["3:4", "Portrait 3:4"],
  ["2:3", "Portrait 2:3"],
  ["9:16", "Portrait 9:16"],
].map(([v, l]) => it("picture.crop-aspect=" + v, "crop", l, "Crop to aspect ratio " + v));
/**
 * Picture Format > Adjust: Corrections (brightness and contrast, PowerPoint's -40% to +40% steps), Color (No Recolor,
 * Grayscale, Washout, Black and White) and Transparency. Each acts on every selected picture, one undo step.
 */
const STEPS = [-40, -20, 0, 20, 40];
const sign = (p) => (p > 0 ? `+${p}%` : `${p}%`);
const CORRECTIONS_MENU = [
  ...STEPS.map((p) => it(`picture.corrections={"brightness":${p}}`, "sun", `Brightness: ${sign(p)}`, `Brightness ${sign(p)}`, { grp: "brightness" })),
  ...STEPS.map((p) => it(`picture.corrections={"contrast":${p}}`, "sun", `Contrast: ${sign(p)}`, `Contrast ${sign(p)}`, { grp: "contrast" })),
];
const COLOR_MENU = [
  ["color", "No Recolor"],
  ["grayscale", "Grayscale"],
  ["washout", "Washout"],
  ["blackwhite", "Black and White: 50%"],
].map(([v, l]) => it(`picture.color=${v}`, "picColor", l, `Recolor: ${l}`));
const PICTURE_TRANSPARENCY = [0, 15, 30, 50, 65, 80, 95].map((p) => it(`picture.transparency=${p}`, "picTransp", `${p}%`, `Picture transparency: ${p}%`));
const ADJUST_GROUP = {
  g: "Adjust",
  rows: [
    [{ ...menu("sun", "Corrections", CORRECTIONS_MENU, "Corrections: brightness and contrast of the picture"), tid: "picture-corrections", lbl: 1 }],
    [{ ...menu("picColor", "Color", COLOR_MENU, "Color: show the picture in grayscale, washed out or black and white"), tid: "picture-color", lbl: 1 }],
    [{ ...menu("picTransp", "Transparency", PICTURE_TRANSPARENCY, "Transparency: how much of what is behind the picture shows through"), tid: "picture-transparency", lbl: 1 }],
  ],
};
const PICTURE_GROUP = {
  g: "Picture",
  big: [
    it("picture.change", "picture", "Change Picture", "Change Picture: replace it with another image file, keeping its place and size"),
    it("picture.crop", "crop", "Crop", "Crop: drag the edges of the picture, or the picture behind them"),
    { ...splitBig("crop", "Crop", CROP_MENU), tid: "format-crop" },
    it("picture.reset", "undo", "Reset Picture", "Reset Picture: remove the crop and the color and brightness changes"),
  ],
};
/**
 * PowerPoint's Shape Format tab, for what the engine does: Arrange (z-order, Group, Align, Rotate) and Size (Height,
 * Width, Lock Aspect Ratio, Rotation). It shows while shapes, lines, charts or groups are selected (a table has
 * Table Layout, a picture Picture Format). Typed sizes act on every selected shape as one undo step.
 */
/** Insert > Illustrations > Chart: each type goes in with PowerPoint's sample data, ready for Edit Data. */
const chartMenu = menu(
  "chart",
  "Chart",
  CHART_TYPES.map(([k, l]) => it("insert.chart=" + k, "chart", l, `${l} chart`)),
  "Chart: insert a chart with sample data, then change it with Edit Data",
);
/** PowerPoint's Chart Design tab (contextual), for any chart on the slide. */
const PPTX_CHART_DESIGN = [
  chartLayout(),
  {
    g: "Data",
    big: [
      it("chart.switch", "wrap", "Switch Row/Column", "Switch Row/Column: turn the chart's series into its categories"),
      { ...it("chart.edit-data", "table", "Edit Data", "Edit Data: the chart's categories, series and values"), dlg: "chartdata" },
    ],
  },
  { g: "Type", big: [chartTypeMenu()] },
];
/**
 * Excel's Table Design tab: the table's name and size, what it can become, its options (`xt` names each in the state the
 * grid carries for the table under the active cell) and the styles gallery.
 */
const xlsxTableDesign = () => [
  {
    g: "Properties",
    rows: [
      [it("table.name", "table", "Table Name", "Table Name: what formulas call this table", { sz: "tname", txt: 1 })],
      [{ i: "sizeWidth", l: "Resize Table", t: "Resize Table: add or remove rows and columns", tid: "table.resize", dlg: "tablesize", lbl: 1 }],
    ],
  },
  {
    g: "Tools",
    big: [
      it("data.remove-duplicates", "removeDuplicates", "Remove Duplicates", "Remove Duplicates: delete rows that repeat an earlier row", { tid: "table.remove-duplicates" }),
      it("table.convert-to-range", "table", "Convert to Range", "Convert to Range: plain cells that keep their look", { tid: "table.to-range" }),
      it("insert.slicer", "slicer", "Insert Slicer", "Insert Slicer: buttons that filter this table", { tid: "table.insert-slicer" }),
    ],
  },
  {
    g: "Table Style Options",
    rows: [
      [
        it("table.header-row", "accept", "Header Row", "Header Row: show the column names over the table", { cb: 1, xt: "headerRow" }),
        it("table.total-row", "accept", "Total Row", "Total Row: add up the table in a row under it", { cb: 1, xt: "totalsRow" }),
        it("table.banded-rows", "accept", "Banded Rows", "Shade even and odd rows differently", { cb: 1, xt: "bandedRows" }),
      ],
      [
        it("table.first-column", "accept", "First Column", "Format the first column of the table specially", { cb: 1, xt: "firstColumn" }),
        it("table.last-column", "accept", "Last Column", "Format the last column of the table specially", { cb: 1, xt: "lastColumn" }),
        it("table.banded-columns", "accept", "Banded Columns", "Shade even and odd columns differently", { cb: 1, xt: "bandedColumns" }),
      ],
      [it("table.filter-button", "accept", "Filter Button", "Show filter buttons in the header row", { cb: 1, xt: "filterButton" })],
    ],
  },
  { g: "Table Styles", big: [{ i: "table", l: "Table Styles", t: "Table Styles: pick a look for this table", tid: "table.styles", tbl: 1, m: tableStyles().slice(0, -1) }] },
];
/** Excel's Sparkline tab: shown while the active cell has one; it changes the whole group. */
const spk = (id, l, t, st) => it(`sparkline.${id}`, "accept", l, t, { cb: 1, st });
const XLSX_SPARKLINE = [
  { g: "Sparkline", big: [it("sparkline.edit-data", "table", "Edit Data", "Edit Data: the cells these sparklines read, and where they go")] },
  {
    g: "Type",
    big: [
      it("sparkline.kind=line", "sparkLine", "Line", "Show these sparklines as lines", { p: 1, kd: "line" }),
      it("sparkline.kind=column", "sparkColumn", "Column", "Show these sparklines as columns", { p: 1, kd: "column" }),
      it("sparkline.kind=winloss", "sparkWinLoss", "Win/Loss", "Show these sparklines as wins and losses", { p: 1, kd: "winloss" }),
    ],
  },
  {
    g: "Show",
    rows: [
      [spk("high", "High Point", "Mark the highest value", "high"), spk("low", "Low Point", "Mark the lowest value", "low"), spk("negative", "Negative Points", "Mark the values below zero", "negative")],
      [spk("first", "First Point", "Mark the first value", "first"), spk("last", "Last Point", "Mark the last value", "last"), spk("markers", "Markers", "Mark every value of a line", "markers")],
    ],
  },
  {
    g: "Style",
    big: [
      menu(
        "color",
        "Sparkline Color",
        [["dark1", "Text", "#000000"], ["accent1", "Accent 1", "#4472C4"], ["accent2", "Accent 2", "#ED7D31"], ["accent3", "Accent 3", "#A5A5A5"], ["accent4", "Accent 4", "#FFC000"], ["accent5", "Accent 5", "#5B9BD5"], ["accent6", "Accent 6", "#70AD47"]].map(([k, l, c]) =>
          it(`sparkline.color=${k}`, "color", l, `Sparkline Color: ${l}`, { ss: [c, c, "#FFFFFF"] }),
        ),
        "Sparkline Color: a colour of the workbook's theme",
      ),
    ],
  },
  { g: "Axis", rows: [[spk("axis", "Show Axis", "A line at zero, where the values cross it", "axis")], [spk("same-scale", "Same Scale for All", "One scale for the whole group, so that the cells compare", "sameScale")]] },
  {
    g: "Group",
    big: [
      menu("clear", "Clear", [it("sparkline.clear", "clear", "Clear Selected Sparklines"), it("sparkline.clear-group", "clear", "Clear Sparkline Group")], "Clear: take the sparklines out of the cells"),
    ],
  },
];
/** Excel's Slicer tab: shown while a slicer is selected. `slc` reads what is picked off the grid's slicer state. */
const slicerStyles = () =>
  [["Light", 0], ["Dark", 1]].flatMap(([family, dark]) =>
    TABLE_ACCENTS.slice(1).map((c, n) => it(`slicer.style=SlicerStyle${family}${n + 1}`, "slicer", `${family} ${n + 1}`, `Slicer Style ${family} ${n + 1}`, { ss: dark ? [c, c, "#FFFFFF"] : [tint(c, 0.6), c, "#262626"], slc: ["style", `SlicerStyle${family}${n + 1}`] })),
  );
const XLSX_SLICER = [
  { g: "Slicer", big: [it("slicer.settings", "slicerSettings", "Slicer Settings", "Slicer Settings: caption, order and buttons with no rows left"), it("slicer.clear", "clear", "Clear Filter", "Clear Filter: press every button of this slicer (Alt+C)")] },
  { g: "Slicer Styles", big: [{ i: "slicer", l: "Slicer Styles", t: "Slicer Styles: pick a look for this slicer", tid: "slicer.styles", tbl: 1, m: slicerStyles() }] },
  {
    g: "Buttons",
    big: [
      menu("columns", "Columns", [1, 2, 3, 4, 5, 6].map((n) => it(`slicer.columns=${n}`, "columns", String(n), `Buttons in ${n} ${n === 1 ? "column" : "columns"}`, { slc: ["columns", n] })), "Columns: how many buttons side by side"),
      menu("sortAsc", "Sort", [it("slicer.sort=ascending", "sortAsc", "Sort A to Z", "Buttons from A to Z", { slc: ["descending", false] }), it("slicer.sort=descending", "sortDesc", "Sort Z to A", "Buttons from Z to A", { slc: ["descending", true] })], "Sort the buttons"),
    ],
    rows: [[it("slicer.header", "accept", "Header", "Show the caption and its two buttons", { cb: 1, slc: ["showCaption", true] })]],
  },
  { g: "Arrange", big: [it("slicer.delete", "tableDel", "Delete", "Delete this slicer (Delete); the filter stays")] },
];
/** Excel's two PivotTable tabs: shown while the active cell is in one. `pv` reads a check off the grid's PivotTable state. */
const XLSX_PIVOT_ANALYZE = [
  {
    g: "Active Field",
    big: [
      it("pivot.expand", "pivotExpand", "Expand Field", "Expand Field: show the items under every item of this field"),
      it("pivot.collapse", "pivotCollapse", "Collapse Field", "Collapse Field: hide the items under every item of this field"),
    ],
  },
  {
    g: "Group",
    big: [
      it("pivot.group", "group", "Group Field", "Group Field (Alt+Shift+Right): show a column of dates by days, months, quarters or years"),
      it("pivot.ungroup", "ungroup", "Ungroup", "Ungroup (Alt+Shift+Left): show every date of the column again"),
    ],
  },
  { g: "Filter", big: [it("insert.slicer", "slicer", "Insert Slicer", "Insert Slicer: buttons that filter this PivotTable by a field", { tid: "pivot.insert-slicer" })] },
  {
    g: "Data",
    big: [
      it("pivot.refresh", "refresh", "Refresh", "Refresh: work this PivotTable out again from its data as it is now"),
      it("pivot.change-source", "pivotSource", "Change Data Source", "Change Data Source: pick other cells or another table for this PivotTable"),
    ],
  },
  {
    g: "Actions",
    big: [
      it("pivot.clear", "clear", "Clear", "Clear: take every field out of this PivotTable"),
      it("pivot.remove", "tableDel", "Delete", "Delete this PivotTable and its cells; the data it reads stays"),
    ],
  },
  { g: "Show", big: [it("pivot.field-list", "pivotFields", "Field List", "Field List: show or hide the PivotTable Fields pane", { p: 1, pvf: 1 })] },
];
const pvc = (id, l, t, pv) => it(`pivot.${id}`, "accept", l, t, { cb: 1, pv });
const pivotStyles = () => [
  ...["Light", "Medium", "Dark"].flatMap((family) =>
    Array.from({ length: 28 }, (_, n) => ({ c: `pivot.style=PivotStyle${family}${n + 1}`, i: "table", tid: `pivot.style-${family.toLowerCase()}-${n + 1}`, l: `${family} ${n + 1}`, t: `PivotTable Style: ${family} ${n + 1}` })),
  ),
  it("pivot.style=none", "clear", "Clear", "Clear: take the style off this PivotTable"),
];
const xlsxPivotDesign = () => [
  {
    g: "Layout",
    big: [
      { ...menu("pivotSubtotals", "Subtotals", [
        it("pivot.subtotals=off", "pivotSubtotals", "Do Not Show Subtotals"),
        it("pivot.subtotals=on", "pivotSubtotals", "Show Subtotals"),
      ], "Subtotals: a total for each item of the outer fields"), tid: "pivot.subtotals" },
      { ...menu("sum", "Grand Totals", [
        it("pivot.grand-totals=off", "sum", "Off for Rows and Columns"),
        it("pivot.grand-totals=both", "sum", "On for Rows and Columns"),
        it("pivot.grand-totals=rows", "sum", "On for Rows Only"),
        it("pivot.grand-totals=columns", "sum", "On for Columns Only"),
      ], "Grand Totals: the totals at the end of the rows and the columns"), tid: "pivot.grand-totals" },
      { ...menu("pivot", "Report Layout", [
        it("pivot.layout=compact", "pivot", "Show in Compact Form", "Compact form: all row fields in one column"),
        it("pivot.layout=outline", "pivot", "Show in Outline Form", "Outline form: a column for each row field"),
        it("pivot.layout=tabular", "pivot", "Show in Tabular Form", "Tabular form: a column for each row field, items beside each other"),
      ], "Report Layout: how the row fields are laid out"), tid: "pivot.layout" },
    ],
  },
  {
    g: "PivotTable Style Options",
    rows: [
      [pvc("row-headers", "Row Headers", "Set off the row labels", "rowHeaders"), pvc("banded-rows", "Banded Rows", "Shade every other row", "bandedRows")],
      [pvc("column-headers", "Column Headers", "Set off the column labels", "columnHeaders"), pvc("banded-columns", "Banded Columns", "Shade every other column", "bandedColumns")],
    ],
  },
  { g: "PivotTable Styles", big: [{ i: "table", l: "PivotTable Styles", t: "PivotTable Styles: pick a look for this PivotTable", tid: "pivot.styles", tbl: 1, drawn: "pivot", m: pivotStyles() }] },
];
/** Excel's Chart Design tab: the same, with the chart's cells picked by Select Data. */
const XLSX_CHART_DESIGN = [
  chartLayout(),
  {
    g: "Data",
    big: [
      it("chart.switch", "wrap", "Switch Row/Column", "Switch Row/Column: turn the chart's series into its categories"),
      { i: "table", l: "Select Data", t: "Select Data: the cells the chart reads", dlg: "chartrange" },
    ],
  },
  { g: "Type", big: [chartTypeMenu()] },
];
/**
 * Shape Format > Shape Styles (#1285): PowerPoint's Theme Styles gallery, six rows by seven theme colours. A pick sets
 * fill, outline, text colour and shadow in theme colours (so they follow a theme change), one undo step. `ss` is the
 * cell's look with the Office theme: fill, outline, text, shadow.
 */
const SHAPE_STYLE_COLOURS = [["dark", "Black, Dark 1"], ...[1, 2, 3, 4, 5, 6].map((n) => [`accent${n}`, `Accent ${n}`])];
const shade = (hex, s) => "#" + [1, 3, 5].map((i) => Math.round(parseInt(hex.slice(i, i + 2), 16) * (1 - s)).toString(16).padStart(2, "0")).join("");
const SHAPE_STYLE_ROWS = [
  ["outline", "Colored Outline", (c) => ["#FFFFFF", c, "#000000", 0]],
  ["fill", "Colored Fill", (c) => [c, shade(c, 0.5), "#FFFFFF", 0]],
  ["light-outline", "Light 1 Outline, Colored Fill", (c) => [c, "#FFFFFF", "#FFFFFF", 0]],
  ["subtle", "Subtle Effect", (c) => [tint(c, 0.8), c, shade(c, 0.25), 0]],
  ["moderate", "Moderate Effect", (c) => [c, "transparent", "#FFFFFF", 1]],
  ["intense", "Intense Effect", (c) => [shade(c, 0.25), "transparent", "#FFFFFF", 1]],
];
const SHAPE_STYLES = SHAPE_STYLE_ROWS.flatMap(([row, rl, look]) =>
  SHAPE_STYLE_COLOURS.map(([col, cl], n) =>
    it(`format.shape-style=${row}:${col}`, "fill", `${rl} - ${cl}`, `Shape style: ${rl} - ${cl}`, { grp: row, ss: look(TABLE_ACCENTS[n]) }),
  ),
);
/** Shape Effects > Shadow (#1285): No Shadow, then PowerPoint's Outer and Inner presets. */
const SHADOW_PRESETS = [
  ["none", "No Shadow", ""],
  ...[
    ["bottom-right", "Bottom Right"],
    ["bottom", "Bottom"],
    ["bottom-left", "Bottom Left"],
    ["right", "Right"],
    ["center", "Center"],
    ["left", "Left"],
    ["top-right", "Top Right"],
    ["top", "Top"],
    ["top-left", "Top Left"],
  ].map(([v, l]) => [`outer-${v}`, `Offset: ${l}`, "outer"]),
  ...[
    ["top-left", "Top Left"],
    ["top", "Top"],
    ["top-right", "Top Right"],
    ["left", "Left"],
    ["center", "Center"],
    ["right", "Right"],
    ["bottom-left", "Bottom Left"],
    ["bottom", "Bottom"],
    ["bottom-right", "Bottom Right"],
  ].map(([v, l]) => [`inner-${v}`, `Inside: ${l}`, "inner"]),
].map(([v, l, grp]) => it(`format.shadow=${v}`, "shadow", l, `Shadow: ${l}`, grp ? { grp } : {}));
/**
 * WordArt (#1434): the engine's ten styles (nitro_xml_pptx::edit::effects::WORDART_STYLES), each a text fill, outline
 * and shadow in theme colours. `wa` is the swatch with the Office theme: fill, outline (or ""), shadow.
 */
const WORDART = [
  ["text1-shadow", "Fill: Black, Text color 1; Shadow", ["#000000", "", 1]],
  ["accent1-shadow", "Fill: Blue, Accent color 1; Shadow", ["#4472C4", "", 1]],
  ["accent2-shadow", "Fill: Orange, Accent color 2; Shadow", ["#ED7D31", "", 1]],
  ["accent4-shadow", "Fill: Gold, Accent color 4; Shadow", ["#FFC000", "", 1]],
  ["white-outline-accent1", "Fill: White; Outline: Blue, Accent color 1", ["#FFFFFF", "#4472C4", 0]],
  ["white-outline-accent2-shadow", "Fill: White; Outline: Orange, Accent color 2; Shadow", ["#FFFFFF", "#ED7D31", 1]],
  ["accent1-outline-white", "Fill: Blue, Accent color 1; Outline: White", ["#4472C4", "#FFFFFF", 1]],
  ["accent6-outline-dark", "Fill: Green, Accent color 6; Outline: Dark Green", ["#70AD47", "#385723", 0]],
  ["gray-inner-shadow", "Fill: Gray, Background color 2; Inner Shadow", ["#AEABAB", "", 0]],
  ["white-outline-text1", "Fill: White; Outline: Black, Text color 1", ["#FFFFFF", "#000000", 0]],
];
const wordartItems = (cmd, how) => WORDART.map(([v, l, wa]) => it(`${cmd}=${v}`, "wordart", l, `${how}: ${l}`, { wa }));
/** Insert > Text > WordArt: a pick adds a text box in that style on the slide, selected with its text ready to replace. */
const WORDART_INSERT = { ...menu("wordart", "WordArt", wordartItems("insert.wordart", "Insert WordArt"), "WordArt: add decorative text"), tid: "insert-wordart" };
/** Text Effects > Shadow: the shape shadow presets, put on the letters (`a:effectLst` in each run). */
const TEXT_SHADOW_PRESETS = SHADOW_PRESETS.map((m) => ({ ...m, c: m.c.replace("format.shadow=", "format.text-shadow="), t: `Text ${m.t}` }));
const TEXT_OUTLINE_WEIGHTS = OUTLINE_WEIGHTS.map((m) => ({ ...m, c: m.c.replace("home.shape-outline=", "format.text-outline=") }));
/** Shape Format > WordArt Styles (#1434): Quick Styles, Text Fill, Text Outline and Text Effects > Shadow on the selected text. */
const WORDART_GROUP = {
  g: "WordArt Styles",
  big: [{ ...menu("wordart", "Quick Styles", wordartItems("format.wordart-style", "WordArt style"), "Quick Styles: text fill, outline and shadow in theme colours"), tid: "format-wordart-styles" }],
  rows: [
    // The same command as Font Color, so the test ids say which tab's button it is.
    colorSplit("home.font-color", "textFill", "Text Fill", "font", { lbl: 1, tid: "format-text-fill" }).map((b, n) => (n ? { ...b, tid: "format-text-fill-options" } : b)),
    colorSplit("format.text-outline", "textOutline", "Text Outline", "textOutline", { lbl: 1 }, TEXT_OUTLINE_WEIGHTS),
    [
      {
        ...menu("textEffects", "Text Effects", [{ ...menu("shadow", "Shadow", TEXT_SHADOW_PRESETS, "Text shadow"), tid: "format-text-shadow" }], "Text Effects: shadow"),
        tid: "format-text-effects",
        lbl: 1,
      },
    ],
  ],
};
const SHAPE_STYLES_GROUP = {
  g: "Shape Styles",
  big: [{ ...menu("shapeStyle", "Shape Styles", SHAPE_STYLES, "Shape Styles: fill, outline, text colour and shadow in theme colours"), tid: "format-shape-styles" }],
  rows: [
    colorSplit("home.shape-fill", "fill", "Shape Fill", "fill", { lbl: 1 }, FILL_SUBMENUS),
    colorSplit("home.shape-outline", "outline", "Shape Outline", "outline", { lbl: 1 }, [...OUTLINE_WEIGHTS, ...OUTLINE_DASHES, ...OUTLINE_ARROWS]),
    [
      {
        ...menu(
          "shadow",
          "Shape Effects",
          [{ ...menu("shadow", "Shadow", SHADOW_PRESETS, "Shadow"), tid: "format-shadow" }],
          "Shape Effects: shadow",
        ),
        tid: "format-shape-effects",
        lbl: 1,
      },
    ],
  ],
};
/** The Arrange group of Shape Format and Picture Format (made anew for each: a tab numbers its own controls). */
const arrangeGroup = () => ({
  g: "Arrange",
  big: [
    it("home.bring-forward", "forward", "Bring Forward"),
    it("home.send-backward", "back", "Send Backward"),
    it("home.group", "group", "Group", "Group the selected shapes"),
    it("home.ungroup", "ungroup", "Ungroup", "Ungroup the selected shapes"),
    { ...SELECTION_PANE },
    {
      ...menu(
        "alignLeft",
        "Align",
        [
          "arrange.align-left",
          "arrange.align-center",
          "arrange.align-right",
          "arrange.align-top",
          "arrange.align-middle",
          "arrange.align-bottom",
          "arrange.distribute-horizontal",
          "arrange.distribute-vertical",
          "arrange.align-to-slide",
          "arrange.align-to-selection",
        ].map(arrangeEntry),
        "Align the selected shapes",
      ),
      tid: "format-align",
    },
    {
      ...menu("rotateRight", "Rotate", ["arrange.rotate-right", "arrange.rotate-left", "arrange.flip-vertical", "arrange.flip-horizontal"].map(arrangeEntry), "Rotate or flip the selected shapes"),
      tid: "format-rotate",
    },
  ],
});
/** The Size group of Shape Format and Picture Format. */
const sizeGroup = () => ({
  // Two rows, so this tab is no taller than Home: a taller body moves the slide when the tab comes and goes with the selection.
  g: "Size",
  rows: [
    [sizeBox("format.height", "sizeHeight", "Height", "Shape Height", "height"), sizeBox("format.rotation", "rotateAngle", "Rotation", "Shape Rotation (degrees)", "rotation")],
    [sizeBox("format.width", "sizeWidth", "Width", "Shape Width", "width"), it("format.lock-aspect", "lockAspect", "Lock Aspect Ratio", "Lock Aspect Ratio: resizing keeps the proportions", { p: 1, lbl: 1 })],
  ],
});
const altText = () => ({ ...it("format.alt-text", "altText", "Alt Text", "Alt Text: what a screen reader says for the selected shapes"), dlg: "alt" });
const PPTX_SHAPE_FORMAT = [
  {
    // Edit Shape > Change Shape (#1430): the shapes gallery, where a pick changes the selected shapes' preset.
    g: "Insert Shapes",
    big: [{ ...menu("shape", "Change Shape", [], "Change Shape: give the selected shapes another shape, keeping their text and formatting"), c: "format.change-shape", shg: 1, chg: 1, tid: "change-shape" }],
  },
  SHAPE_STYLES_GROUP,
  WORDART_GROUP,
  arrangeGroup(),
  {
    g: "Text",
    big: [{ ...menu("wrap", "Text Box", TEXT_BOX_MENU, "Text box: AutoFit, wrap and margins"), tid: "format-text-box" }],
  },
  { g: "Accessibility", big: [altText()] },
  sizeGroup(),
];
/** PowerPoint's Picture Format tab, while a picture is selected. */
const PPTX_PICTURE_FORMAT = [
  ADJUST_GROUP,
  PICTURE_GROUP,
  {
    g: "Picture Styles",
    rows: [
      colorSplit("home.shape-outline", "outline", "Picture Border", "outline", { lbl: 1, tid: "picture-border" }, [...OUTLINE_WEIGHTS, ...OUTLINE_DASHES]).map((b, n) => (n ? { ...b, tid: "picture-border-options" } : b)),
      [
        {
          ...menu("shadow", "Picture Effects", [{ ...menu("shadow", "Shadow", SHADOW_PRESETS.map((x) => ({ ...x })), "Shadow"), tid: "picture-shadow" }], "Picture Effects: shadow"),
          tid: "picture-effects",
          lbl: 1,
        },
      ],
    ],
  },
  { g: "Accessibility", big: [altText()] },
  arrangeGroup(),
  sizeGroup(),
];

/**
 * PowerPoint Review > Comments (#1432). New Comment opens a draft in the pane (lazy/pptx-comments.js) pinned to the
 * selected shape, or to the slide; Delete removes the current thread, this slide's or the whole deck's.
 */
const PPTX_REVIEW = [
  {
    g: "Comments",
    big: [
      { i: "commentNew", l: "New Comment", t: "New Comment (Ctrl+Alt+M): on the selected shape, or on the slide", cm: "new" },
      {
        ...menu("commentDel", "Delete", [
          { i: "commentDel", l: "Delete", t: "Delete the current comment thread", cm: "delete" },
          it("review.comment-delete-slide", "commentDel", "Delete All Comments on This Slide"),
          it("review.comment-delete-all", "commentDel", "Delete All Comments in This Presentation"),
        ], "Delete comments: the current thread, this slide's or the whole presentation's"),
        tid: "review.comment-delete",
      },
      ...COMMENT_NAV,
    ],
  },
];

/** Tabs that exist only while a condition holds, keyed to the context that shows them. */
export const CONTEXT_TABS = { "Table Design": "table", "Table Layout": "table", "Shape Format": "shape", "Picture Format": "picture", "Chart Design": "chart", Sparkline: "spark", Slicer: "slicer", "PivotTable Analyze": "pivot", "PivotTable Design": "pivot" };

export function tabsFor(format, unit, edit) {
  // Excel moves between sheets with the tabs under the grid, so its ribbon has no Previous / Next.
  const viewOnly = { Home: [{ g: "Clipboard", big: [copy] }, ...(format === "xlsx" ? [] : [nav(unit)]), find] };
  // Word's read-only viewer: redlines are the point of an embedded view, so Review keeps the view modes.
  if (format === "docx" && !edit) {
    viewOnly.Review = [
      { g: "Comments", big: [...COMMENT_NAV] },
      {
        g: "Tracking",
        big: [
          { i: "markupAll", l: "All Markup", t: "Show insertions and deletions in each reviewer's colour", o: "cmd", a: "review.view-all", rv: "all", p: 1 },
          { i: "markupSimple", l: "Simple Markup", t: "Show the final text with a bar beside changed lines", o: "cmd", a: "review.view-simple", rv: "simple", p: 1 },
          { i: "markupNone", l: "No Markup", t: "Show the final text with every change applied", o: "cmd", a: "review.view-final", rv: "final", p: 1 },
          { i: "markupOriginal", l: "Original", t: "Show the text as it was before the changes", o: "cmd", a: "review.view-original", rv: "original", p: 1 },
          { i: "reviewPane", l: "Reviewing Pane", t: "Show or hide the list of tracked changes", rp: 1, p: 1 },
        ],
      },
      {
        g: "Changes",
        big: [
          { i: "prevChange", l: "Previous", t: "Go to the previous change", rs: -1 },
          { i: "nextChange", l: "Next", t: "Go to the next change", rs: 1 },
          reviewCount(),
        ],
      },
    ];
  }
  if (format !== "docx" && !edit) viewOnly.Review = [{ g: "Comments", big: [...COMMENT_NAV] }];
  const tabs =
    format === "xlsx" && edit
      ? {
          Home: XLSX_HOME,
          Insert: XLSX_INSERT,
          "Page Layout": XLSX_PAGE_LAYOUT,
          Formulas: XLSX_FORMULAS,
          Data: XLSX_DATA,
          Review: XLSX_REVIEW,
        }
      : format === "pptx" && edit
        ? {
            Home: [pptxClip, pptxSlides, pptxFont, pptxParagraph, pptxDrawing, pptxEditing],
            // PowerPoint's Insert groups, in its order, for the controls the editor has. Row and column commands live on Table Layout.
            Insert: [
              {
                g: "Slides",
                big: [it("insert.slide", "slide", "New Slide")],
              },
              {
                g: "Tables",
                // `tbl`: a press opens the rows x columns grid picker (ribbon/table-picker.js), which sends `insert.table` with a size.
                big: [it("insert.table", "table", "Table", "Insert a table", { tbl: 1, m: [] })],
              },
              {
                g: "Images",
                big: [it("insert.picture", "picture", "Pictures", "Insert a picture")],
              },
              {
                g: "Illustrations",
                big: [
                  shapesMenu("Shapes"),
                  { i: "icons", l: "Icons", t: "Icons: insert icons as SVG pictures", dlg: "icons" },
                  // Insert > SmartArt (#1442, ribbon/smartart-dialog.js): a layout and an outline, or the selected diagram's.
                  { c: "insert.smartart", i: "smartart", l: "SmartArt", t: "SmartArt: a list, process, cycle, org chart or Venn diagram from an outline, or edit the selected one", dlg: "smartart" },
                  chartMenu,
                ],
              },
              {
                g: "Links",
                // Insert > Link (#558): the dialog asks for the address; Remove Link takes it off the selected text.
                big: [
                  menu("link", "Link", [
                    it("insert.link", "link", "Insert Link…", "Link: the selected text opens a web page or an email (Ctrl+K)", { dlg: "link", tid: "insert.link-dialog" }),
                    it('insert.link={"remove":true}', "link", "Remove Link", "Remove Link: the selected text stops linking", { tid: "insert.link-remove" }),
                  ], "Link (Ctrl+K): link the selected text to a web page or an email address"),
                ],
              },
              {
                g: "Comments",
                big: [{ i: "commentNew", l: "Comment", t: "Comment (Ctrl+Alt+M): add a comment on the selected shape, or on the slide", cm: "new" }],
              },
              {
                g: "Text",
                big: [
                  { c: "insert.text-box", pl: "text-box", i: "text", l: "Text Box", t: "Text Box" },
                  { c: "insert.header-footer", dlg: "headerfooter", i: "headerFooter", l: "Header & Footer", t: "Header & Footer: date, slide number and footer on this slide or all slides" },
                  WORDART_INSERT,
                ],
              },
              PPT_SYMBOLS,
              {
                // Insert > Media (#1434): each opens a file picker (host-ribbon.js); the file goes in as one undo step.
                g: "Media",
                big: [
                  it("insert.media=video", "video", "Video", "Video: insert an MP4, M4V or MOV video from this device"),
                  it("insert.media=audio", "audio", "Audio", "Audio: insert an MP3, M4A or WAV sound from this device"),
                ],
              },
            ],
          }
        : format === "docx" && edit
          ? {
              Home: [editorClip, wordFont, wordParagraph, wordStyles, FIND_REPLACE],
              Insert: [
                {
                  g: "Pages",
                  big: [it("insert.page-break", "pageBreak", "Page Break", "Insert a page break")],
                },
                {
                  g: "Tables",
                  big: [
                    it("insert.table", "table", "Table", "Insert a table"),
                    it("table.insert-row", "rowAdd", "Insert Row"),
                    it("table.delete-row", "rowDel", "Delete Row"),
                    it("table.insert-column", "colAdd", "Insert Column"),
                    it("table.delete-column", "colDel", "Delete Column"),
                    it("table.cell-text", "cellText", "Cell Text", "Set cell text"),
                    it("table.delete", "tableDel", "Delete Table"),
                  ],
                },
                {
                  g: "Pictures",
                  big: [it("insert.picture", "picture", "Picture", "Insert a picture")],
                },
                DOC_SYMBOLS,
              ],
              Layout: [
                {
                  g: "Page Setup",
                  big: [
                    it("home.landscape", "landscape", "Landscape", "Toggle landscape page orientation"),
                    it("home.narrow-margins", "narrowMargins", "Narrow margins", "Narrow the page margins to half an inch"),
                    it("home.moderate-margins", "moderateMargins", "Moderate margins", "Set the side margins to three quarters of an inch"),
                    it("home.wide-margins", "wideMargins", "Wide margins", "Widen the side margins to two inches"),
                    it("home.page-a4", "pageA4", "A4", "Switch the page size to A4"),
                    it("home.page-legal", "pageLegal", "Legal", "Switch the page size to US Legal"),
                  ],
                },
                {
                  g: "Breaks",
                  big: [
                    it("home.page-break-before", "pageBreakBefore", "Page break before", "Start this paragraph on a new page"),
                  ],
                },
              ],
              Review: [
                {
                  g: "Comments",
                  big: [
                    { i: "commentNew", l: "New Comment", t: "Add a comment on the selection (Ctrl+Alt+M)", cm: "new" },
                    { i: "commentDel", l: "Delete", t: "Delete the current comment and its replies", cm: "delete" },
                    { i: "commentDone", l: "Resolve", t: "Resolve or reopen the current comment", cm: "resolve" },
                    ...COMMENT_NAV,
                  ],
                },
                {
                  g: "Tracking",
                  big: [
                    { i: "trackChanges", l: "Track Changes", t: "Record typing and deleting as tracked changes", tc: 1, p: 1 },
                    { i: "reviewPane", l: "Reviewing Pane", t: "Show or hide the list of tracked changes", rp: 1, p: 1 },
                    it("review.view-all", "markupAll", "All Markup", "Show insertions and deletions in each reviewer's colour"),
                    it("review.view-simple", "markupSimple", "Simple Markup", "Show the final text with a bar beside changed lines"),
                    it("review.view-final", "markupNone", "No Markup", "Show the final text with every change applied"),
                    it("review.view-original", "markupOriginal", "Original", "Show the text as it was before the changes"),
                  ],
                },
                {
                  g: "Changes",
                  big: [
                    { i: "prevChange", l: "Previous", t: "Go to the previous change", rs: -1 },
                    { i: "nextChange", l: "Next", t: "Go to the next change", rs: 1 },
                    it("review.accept", "accept", "Accept", "Accept the change at the cursor, or the next one"),
                    splitMenu("accept", "Accept", [
                      it("review.accept", "accept", "Accept This Change", "Accept the change at the cursor, or the next one"),
                      it("review.accept-all", "acceptAll", "Accept All Changes", "Accept every change in the document"),
                    ]),
                    it("review.reject", "reject", "Reject", "Reject the change at the cursor, or the next one"),
                    splitMenu("reject", "Reject", [
                      it("review.reject", "reject", "Reject This Change", "Reject the change at the cursor, or the next one"),
                      it("review.reject-all", "rejectAll", "Reject All Changes", "Reject every change in the document"),
                    ]),
                    reviewCount(),
                  ],
                },
              ],
            }
          : viewOnly;
  // Design (#1429): Customize > Slide Size and Format Background. PowerPoint puts it after Insert.
  if (format === "pptx" && edit)
    tabs.Design = [
      {
        g: "Customize",
        big: [
          menu("fitPage", "Slide Size", [
            it("design.slide-size", "normalView", "Standard (4:3)", "Standard (4:3): 10 x 7.5 in", { dlg: "slidesize", v: "4:3" }),
            it("design.slide-size", "fitWidth", "Widescreen (16:9)", "Widescreen (16:9): 13.333 x 7.5 in", { dlg: "slidesize", v: "16:9" }),
            it("design.slide-size", "fitPage", "Custom Slide Size…", "Set a custom width and height", { dlg: "slidesize" }),
          ], "Slide Size: change the size of every slide, scaling the content to fit"),
          { c: "design.background", dlg: "background", i: "slide", l: "Format Background", t: "Format Background: a solid colour for this slide or all slides, or hide background graphics" },
        ],
      },
      // Themes (#1429): a colour set and a font set together, for every slide at once.
      { g: "Themes", big: [{ ...menu("fontColor", "Themes", THEMES_MENU, "Themes: change the colours and fonts of every slide together"), tid: "design.theme" }] },
      // Variants (#1429): the theme's colours and fonts, for every slide at once.
      {
        g: "Variants",
        big: [
          { ...menu("fontColor", "Colors", THEME_COLORS_MENU, "Colors: change the theme colours of every slide"), tid: "design.colors" },
          { ...menu("font", "Fonts", THEME_FONTS_MENU, "Fonts: change the theme's heading and body fonts"), tid: "design.fonts" },
        ],
      },
    ];
  if (format === "pptx" && edit) tabs.Transitions = PPTX_TRANSITIONS;
  if (format === "pptx" && edit) tabs.Animations = PPTX_ANIMATIONS;
  // Set Up changes the file, so a read-only viewer keeps only the start buttons.
  if (format === "pptx") tabs["Slide Show"] = edit ? slideShow : slideShow.filter((g) => g.g !== "Set Up");
  // PowerPoint's order: Slide Show, Review, View. The read-only viewer's Review was set above, before Home's tabs.
  if (format === "pptx" && edit) tabs.Review = PPTX_REVIEW;
  else if (format === "pptx" && tabs.Review) {
    const r = tabs.Review;
    delete tabs.Review;
    tabs.Review = r;
  }
  tabs.View = view(format, edit);
  // Contextual: shown only while the caret is in a table, or the table is selected (see CONTEXT_TABS).
  if (format === "docx" && edit) tabs["Table Layout"] = TABLE_LAYOUT;
  if (format === "xlsx" && edit) {
    tabs["Table Design"] = xlsxTableDesign();
    tabs["Chart Design"] = XLSX_CHART_DESIGN;
    tabs.Sparkline = XLSX_SPARKLINE;
    tabs.Slicer = XLSX_SLICER;
    tabs["PivotTable Analyze"] = XLSX_PIVOT_ANALYZE;
    tabs["PivotTable Design"] = xlsxPivotDesign();
  }
  if (format === "pptx" && edit) {
    tabs["Shape Format"] = PPTX_SHAPE_FORMAT;
    tabs["Picture Format"] = PPTX_PICTURE_FORMAT;
    tabs["Table Design"] = PPTX_TABLE_DESIGN;
    tabs["Table Layout"] = PPTX_TABLE_LAYOUT;
    tabs["Chart Design"] = PPTX_CHART_DESIGN;
  }
  // Give every control a stable key; groups normalise to { big, rows } lists.
  let n = 0;
  for (const [tab, groups] of Object.entries(tabs)) {
    for (const g of groups) {
      g.big = g.big || [];
      g.rows = g.rows || [];
      for (const x of [...g.big, ...g.rows.flat()]) {
        if (x.r) continue;
        // A menu entry can hold a submenu of its own (Format > Hide & Unhide); every level gets a key.
        const key = (c) => {
          c.k = `${tab}:${n++}`;
          (c.m || []).forEach(key);
        };
        key(x);
      }
    }
  }
  return tabs;
}
