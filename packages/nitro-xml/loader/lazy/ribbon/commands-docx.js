// SPDX-License-Identifier: MIT
// Word's ribbon tabs for the editor: groups and controls in Word's order, with Word's names (field letters: commands.js).
// A control whose command the engine's strip does not emit is hidden (`officeCommandHidden`), so nothing here is a dead button.
// `commands.js` calls these while it builds the tabs; the helpers come from there, so nothing here may use them at load time.
import {
  BULLET_GALLERY,
  CASE_MODES,
  COMMENT_NAV,
  CROP_MENU,
  FIND_REPLACE,
  selectMenu,
  FONT_NAMES,
  FONT_SIZES,
  LINE_SPACINGS,
  NUMBER_GALLERY,
  PROOFING,
  THEMES_MENU,
  THEME_COLORS_MENU,
  THEME_FONTS_MENU,
  arrangeEntry,
  colorSplit,
  fontBox,
  formatPainter,
  it,
  menu,
  splitBig,
} from "./commands.js";

/** A menu entry the Layout tab's menus tick when the caret's section has that value (`data-wsect`). */
const page = (command, key, value, icon, label, tip) => it(`layout.${command}=${value}`, icon, label, tip || label, { pg: [key, value] });

// ---- Home ----

const clipboard = () => ({
  g: "Clipboard",
  co: 2,
  big: [
    it("home.paste", "paste", "Paste", "Paste (Ctrl+V)"),
    splitBig("paste", "Paste", [
      it("home.paste", "paste", "Keep Source Formatting", "Paste with its formatting (Ctrl+V)"),
      it("home.paste-text", "clear", "Keep Text Only", "Paste the text alone (Ctrl+Shift+V)"),
    ]),
  ],
  rows: [
    [it("home.cut", "cut", "Cut", "Cut (Ctrl+X)", { lbl: 1 })],
    [it("home.copy", "copy", "Copy", "Copy (Ctrl+C)", { lbl: 1 })],
    [{ ...formatPainter, t: formatPainter.t.replace("Ctrl+Shift+C copies, Ctrl+Shift+V", "Ctrl+Alt+C copies, Ctrl+Alt+V"), lbl: 1 }],
  ],
});

// At most two rows (face/size, then emphasis). Less-common effects go in a dropdown. Alignment is not a Font command.
const UNDERLINES = [
  ["single", "Underline"],
  ["double", "Double Underline"],
  ["thick", "Thick Underline"],
  ["dotted", "Dotted Underline"],
  ["dash", "Dashed Underline"],
  ["wave", "Wave Underline"],
  ["none", "None"],
];
const underlineMenu = () => UNDERLINES.map(([v, l]) => it(`home.underline=${v}`, v === "double" ? "doubleUnderline" : "underline", l, l === "None" ? "No underline" : l));

const font = () => ({
  g: "Font",
  cmp: 1,
  rows: [
    [
      fontBox("home.font-name", "font", "Font", "Set the font name", "font", "Font name list", FONT_NAMES),
      fontBox("home.font-size", "fontSize", "Size", "Set the font size", "size", "Font size list", FONT_SIZES),
      it("home.grow-font", "grow", "Grow font", "Increase the font size (Ctrl+Shift+>)"),
      it("home.shrink-font", "shrink", "Shrink font", "Decrease the font size (Ctrl+Shift+<)"),
      it("home.clear-format", "clear", "Clear All Formatting", "Clear All Formatting (Ctrl+Space)"),
    ],
    [
      it("home.bold", "bold", "Bold", "Bold (Ctrl+B)", { p: 1 }),
      it("home.italic", "italic", "Italic", "Italic (Ctrl+I)", { p: 1 }),
      it("home.underline", "underline", "Underline", "Underline (Ctrl+U)", { p: 1 }),
      { ...menu("chevDown", "", underlineMenu(), "Underline: pick a line"), tid: "underline-options", arr: 1 },
      it("home.strikethrough", "strike", "Strikethrough", "Strikethrough", { p: 1 }),
      it("home.subscript", "subscript", "Subscript", "Subscript", { p: 1 }),
      it("home.superscript", "superscript", "Superscript", "Superscript", { p: 1 }),
      { ...menu("caps", "Change Case", CASE_MODES.map(([v, l]) => it(`home.change-case=${v}`, "caps", l, `Change case: ${l}`)), "Change Case"), tid: "change-case" },
      menu("smallCaps", "Effects", [
        it("home.double-strike", "doubleStrike", "Double strikethrough", "Double strikethrough"),
        it("home.small-caps", "smallCaps", "Small caps", "Small caps"),
        it("home.caps", "caps", "All caps", "All caps"),
        it("home.hidden", "hidden", "Hidden", "Hidden text"),
        it("home.expand-spacing", "expandSpacing", "Expand spacing", "Expand character spacing by 1 pt"),
        it("home.condense-spacing", "condenseSpacing", "Condense spacing", "Condense character spacing by 1 pt"),
        it("home.scale-up", "scaleUp", "Widen letters", "Increase character scale by 10%"),
        it("home.scale-down", "scaleDown", "Narrow letters", "Decrease character scale by 10%"),
      ], "Font effects"),
      ...colorSplit("home.highlight", "highlight", "Text Highlight Color", "highlight"),
      ...colorSplit("home.font-color", "color", "Font Color", "font"),
    ],
  ],
});

/** The arrow beside a button: its menu of choices. */
const options = (tid, tip, items) => ({ ...menu("chevDown", "", items, tip), tid, arr: 1 });

const lineMenu = () => [
  ...LINE_SPACINGS.map((v) => it(`home.line-spacing=${v}`, "spacing", v, `Line spacing ${v}`, { chk: "pspacing", v })),
  { ...it("home.paragraph", "spacing", "Line Spacing Options…", "Paragraph: spacing before and after, exact line spacing and indents"), dlg: "paragraph" },
  it("home.space-before", "spaceBefore", "Space Before Paragraph", "Add or remove 12 pt before the paragraph"),
  it("home.space-after", "spaceAfter", "Space After Paragraph", "Add or remove 12 pt after the paragraph"),
];

const BORDERS = [
  ["bottom", "borderBottom", "Bottom Border"],
  ["top", "borderTop", "Top Border"],
  ["left", "borderLeft", "Left Border"],
  ["right", "borderRight", "Right Border"],
  ["none", "borderNone", "No Border"],
  ["all", "borderAll", "All Borders"],
  ["outside", "borderOutside", "Outside Borders"],
  ["inside", "borderInside", "Inside Borders"],
];
const borderMenu = () => [
  ...BORDERS.map(([v, i, l]) => it(`home.borders=${v}`, i, l, `${l} on the paragraphs`)),
  it("home.border-double", "borderDouble", "Double Bottom Border", "Double line under the paragraph"),
  it("home.border-dash", "borderDash", "Dashed Bottom Border", "Dashed line under the paragraph"),
  it("home.border-dot", "borderDot", "Dotted Bottom Border", "Dotted line under the paragraph"),
];

/** Home > Multilevel List: the engine's gallery (`edit/multilevel.rs`), each with the first three levels its tile shows. */
const MULTILEVEL = [
  ["none", "None", ["None"]],
  ["decimal", "1. 1.1. 1.1.1.", ["1.", "1.1.", "1.1.1."]],
  ["parentheses", "1) a) i)", ["1)", "a)", "i)"]],
  ["outline", "I. A. 1.", ["I.", "A.", "1."]],
  ["bullets", "Bullets", ["\u2756", "\u27a2", "\u25aa"]],
  ["headings-decimal", "Headings 1 1.1", ["1 Heading 1", "1.1 Heading 2", "1.1.1 Head"]],
  ["headings-outline", "Headings I. A.", ["I. Heading 1", "A. Heading 2", "1. Heading 3"]],
  ["headings-article", "Articles", ["Article I.", "Section 1.01", "(a) Heading 3"]],
  ["headings-chapter", "Chapters", ["Chapter 1", "Heading 2", "Heading 3"]],
];
const multilevelMenu = () =>
  MULTILEVEL.map(([v, l, lv]) =>
    it(`home.multilevel=${v}`, "multilevel", l, v === "none" ? "No list" : v.startsWith("headings") ? `Number the headings: ${lv.join(", ")}` : `Multilevel list: ${l}`, { lv, chk: "pmulti", v }),
  );

const paragraph = () => ({
  g: "Paragraph",
  cmp: 1,
  rows: [
    [
      it("home.bullets", "bullet", "Bullets", "Bulleted list (Ctrl+Shift+L)", { p: 1 }),
      options("bullets-options", "Bullets: pick a style", BULLET_GALLERY.filter((x) => !x.dlg)),
      it("home.numbering", "numbering", "Numbering", "Numbered list", { p: 1 }),
      options("numbering-options", "Numbering: pick a style", NUMBER_GALLERY.filter((x) => !x.dlg)),
      { ...menu("multilevel", "", multilevelMenu(), "Multilevel List: 1, 1.1, 1.1.1 and numbered headings. Tab and Shift+Tab change an item's level"), c: "home.multilevel", tid: "home.multilevel" },
      it("home.outdent", "outdent", "Decrease indent", "Decrease Indent (Ctrl+Shift+M)"),
      it("home.indent", "indent", "Increase indent", "Increase Indent (Ctrl+M)"),
      it("home.marks", "pilcrow", "Show/Hide \u00b6", "Show/Hide \u00b6 (Ctrl+Shift+8): spaces, tabs, paragraph ends, breaks and hidden text", { p: 1, chk: "pmarks", v: "1" }),
    ],
    [
      it("home.align-left", "left", "Align left", "Align left (Ctrl+L)", { p: 1 }),
      it("home.align-center", "center", "Center", "Center (Ctrl+E)", { p: 1 }),
      it("home.align-right", "right", "Align right", "Align right (Ctrl+R)", { p: 1 }),
      it("home.align-justify", "justify", "Justify", "Justify (Ctrl+J)", { p: 1 }),
      { ...menu("spacing", "", lineMenu(), "Line and Paragraph Spacing"), tid: "spacing" },
      ...colorSplit("home.shading", "shade", "Shading", "shading"),
      { ...menu("borderBottom", "", borderMenu(), "Borders"), tid: "borders" },
    ],
  ],
});

const styles = () => ({
  g: "Styles",
  co: 1,
  rows: [[
    it("home.style-normal", "styleNormal", "Normal", "Normal", { gal: "normal" }),
    it("home.style-title", "styleTitle", "Title", "Title", { gal: "title" }),
    it("home.style-heading-1", "styleH1", "Heading 1", "Heading 1", { gal: "h1" }),
    it("home.style-heading-2", "styleH2", "Heading 2", "Heading 2", { gal: "h2" }),
    it("home.style-heading-3", "styleH3", "Heading 3", "Heading 3", { gal: "h3" }),
  ]],
});

/** In a narrow window Editing folds first, then Styles and Clipboard: Font and Paragraph stay on the bar longest (`co`). */
const home = () => [clipboard(), font(), paragraph(), styles(), { ...FIND_REPLACE, co: 0, big: [...FIND_REPLACE.big.map((x) => ({ ...x })), selectMenu()] }];

// ---- Insert ----

const pageNumbers = (place, l) => ({
  l,
  t: l,
  i: "slideNumber",
  tid: `page-number-${place}`,
  m: [
    ["left", "plain", "Left"],
    ["center", "plain", "Center"],
    ["right", "plain", "Right"],
    ["center", "of", "Page X of Y, center"],
    ["right", "of", "Page X of Y, right"],
  ].map(([align, look, name]) => it(`insert.page-number=${place}:${align}:${look}`, "slideNumber", name, `${l}: ${name}`)),
});

const pageNumberMenu = (here) => ({
  ...menu("slideNumber", "Page Number", [
    pageNumbers("top", "Top of Page"),
    pageNumbers("bottom", "Bottom of Page"),
    ...here,
    it("insert.page-number=remove", "slideNumber", "Remove Page Numbers", "Take the page numbers away"),
  ], "Page Number: number the pages"),
  c: "insert.page-number",
  tid: "insert.page-number",
});

/** A press that goes to a header or footer of the page on screen, or back to the text (`docx-story`, docx-story.js). */
const goTo = (arg, icon, label, tip, x) => ({ o: "docx-story", a: arg, i: icon, l: label, t: tip, ...x });

/** Insert > Header and Footer: type in it on the page, or fill in its three places in a dialog. */
const storyMenu = (part, icon, l, where) => ({
  ...menu(icon, l, [
    goTo(`-:${part}`, icon, `Edit ${l}`, `Edit ${l}: type in it on the page. A double-click at the ${where} of a page does the same`, { tid: `edit-${part}` }),
    it(`insert.${part}`, "text", `${l} Text\u2026`, `${l} Text: what stands at the left, in the middle and at the right`, { dlg: `word:${part}`, tid: `${part}-text` }),
    it(`headerfooter.remove=${part}`, "clear", `Remove ${l}`, `Take the ${part} away`),
  ], `${l}: text at the ${where} of every page`),
  c: `insert.${part}`,
  tid: `insert.${part}`,
});

/** Today in the ways Word's Date and Time dialog lists first, in the reader's language. */
const dates = () => {
  const now = new Date();
  const as = (o) => now.toLocaleDateString(undefined, o);
  const all = [
    as({ year: "numeric", month: "long", day: "numeric" }),
    as({ weekday: "long", year: "numeric", month: "long", day: "numeric" }),
    as({ year: "numeric", month: "numeric", day: "numeric" }),
    as({ year: "numeric", month: "short", day: "numeric" }),
    now.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" }),
  ];
  return [...new Set(all)].map((text, i) => it(`insert.text=${text}`, "dateTime", text, `Insert ${text}`, { tid: `date-${i}` }));
};

const insert = (symbols) => [
  {
    g: "Pages",
    big: [
      it("insert.blank-page", "blankPage", "Blank Page", "Blank Page: add an empty page at the cursor"),
      it("insert.page-break", "pageBreak", "Page Break", "Page Break (Ctrl+Enter): continue on the next page"),
    ],
  },
  {
    g: "Tables",
    // `tbl`: the rows x columns grid (table-picker.js).
    big: [it("insert.table", "table", "Table", "Insert a table", { tbl: 1, m: [] })],
  },
  {
    g: "Pictures",
    big: [it("insert.picture", "picture", "Pictures", "Insert a picture from a file")],
  },
  {
    g: "Links",
    big: [
      menu("link", "Link", [
        it("insert.link", "link", "Insert Link…", "Link: the selected text opens a web page or an email (Ctrl+K)", { dlg: "word:link", tid: "insert.link-dialog" }),
        it('insert.link={"remove":true}', "link", "Remove Link", "Remove Link: the text at the cursor stops linking", { tid: "insert.link-remove" }),
      ], "Link (Ctrl+K): link text to a web page or an email address"),
    ],
  },
  {
    g: "Comments",
    big: [{ i: "commentNew", l: "Comment", t: "Comment (Ctrl+Alt+M): add a comment on the selection", cm: "new" }],
  },
  {
    g: "Header & Footer",
    big: [
      storyMenu("header", "headerDoc", "Header", "top"),
      storyMenu("footer", "footerDoc", "Footer", "bottom"),
      pageNumberMenu([]),
    ],
  },
  {
    g: "Text",
    big: [
      {
        ...menu("dropCap", "Drop Cap", [
          it("insert.drop-cap=none", "alignLeft", "None", "No drop cap: the letter goes back to its line", { chk: "pcap", v: "none" }),
          it("insert.drop-cap=drop", "dropCap", "Dropped", "Dropped: a large first letter, with the text around it", { chk: "pcap", v: "drop" }),
          it("insert.drop-cap=margin", "dropCapMargin", "In Margin", "In Margin: a large first letter beside the text", { chk: "pcap", v: "margin" }),
          { ...it("insert.drop-cap", "dropCap", "Drop Cap Options\u2026", "Drop Cap Options: lines and distance from the text"), dlg: "word:dropcap", tid: "drop-cap-options" },
        ], "Drop Cap: a large letter at the start of the paragraph"),
        c: "insert.drop-cap",
        tid: "insert.drop-cap",
      },
      { ...menu("dateTime", "Date & Time", dates(), "Date and Time: put today's date in the text"), c: "insert.text", tid: "insert.date" },
    ],
  },
  symbols,
];

// ---- Design ----

/** Word's built-in watermarks, diagonal as it draws them first. */
const WATERMARKS = ["CONFIDENTIAL", "DO NOT COPY", "DRAFT", "SAMPLE", "ASAP", "URGENT"];
const PAGE_BORDERS = [
  ["single:0.5", "borderOutside", "Box, \u00bd pt"],
  ["single:1.5", "borderOutside", "Box, 1\u00bd pt"],
  ["single:3", "borderThick", "Box, 3 pt"],
  ["double:0.75", "borderDouble", "Double Line"],
  ["dashed:1", "borderDash", "Dashed"],
  ["dotted:1", "borderDot", "Dotted"],
  ["none", "borderNone", "None"],
];

const design = () => [
  { g: "Themes", big: [{ ...menu("themes", "Themes", THEMES_MENU, "Themes: change the colors and fonts of the whole document together"), c: "design.theme", tid: "design.theme" }] },
  {
    g: "Document Formatting",
    big: [
      { ...menu("fontColor", "Colors", THEME_COLORS_MENU, "Colors: change the document's theme colors"), c: "design.colors", tid: "design.colors" },
      { ...menu("font", "Fonts", THEME_FONTS_MENU, "Fonts: change the theme's heading and body fonts"), c: "design.fonts", tid: "design.fonts" },
    ],
  },
  {
    g: "Page Background",
    big: [
      {
        ...menu("watermark", "Watermark", [
          ...WATERMARKS.map((w) => it(`design.watermark=${w}`, "watermark", w, `Watermark: ${w} behind the text of every page`, { chk: "wmark", v: w })),
          { ...it("design.watermark", "watermark", "Custom Watermark…", "Custom Watermark: your own words, color and direction"), dlg: "word:watermark", tid: "custom-watermark" },
          it("design.watermark=none", "clear", "Remove Watermark", "Take the watermark away", { chk: "wmark", v: "none" }),
        ], "Watermark: faint words behind the text of every page"),
        c: "design.watermark",
        tid: "design.watermark",
      },
      {
        ...menu("borderOutside", "Page Borders", PAGE_BORDERS.map(([v, i, l]) => it(`design.page-borders=${v}`, i, l, `Page border: ${l}`, { chk: "wpgb", v })), "Page Borders: a line around every page"),
        c: "design.page-borders",
        tid: "design.page-borders",
      },
    ],
    rows: [colorSplit("design.page-color", "fill", "Page Color", "page", { lbl: 1 })],
  },
];

// ---- References ----

const references = () => [
  {
    g: "Table of Contents",
    big: [
      {
        ...menu("toc", "Table of Contents", [
          it("references.toc", "toc", "Insert Table of Contents", "Table of Contents: the headings of the document and the pages they are on", { tid: "toc-insert" }),
          it("references.toc=remove", "clear", "Remove Table of Contents", "Take the table of contents away"),
        ], "Table of Contents: list the headings and their pages at the cursor"),
        c: "references.toc",
        tid: "references.toc",
      },
      it("references.toc=update", "refresh", "Update Table", "Update Table: read the headings and page numbers again"),
    ],
  },
  {
    g: "Footnotes",
    big: [
      it("references.footnote", "footnote", "Insert Footnote", "Footnote: a note at the foot of this page. At a footnote's number, change its text", { dlg: "word:footnote" }),
      it("references.endnote", "endnote", "Insert Endnote", "Endnote: a note at the end of the document. At an endnote's number, change its text", { dlg: "word:endnote" }),
    ],
  },
  {
    g: "Captions",
    big: [it("references.caption", "caption", "Insert Caption", "Caption: a numbered line under a picture or over a table", { dlg: "word:caption" })],
  },
];

// ---- Layout ----

const layout = () => [
  {
    g: "Page Setup",
    big: [
      {
        ...menu("moderateMargins", "Margins", [
          page("margins", "margins", "normal", "moderateMargins", "Normal", "Normal: 1 in on every side"),
          page("margins", "margins", "narrow", "narrowMargins", "Narrow", "Narrow: half an inch on every side"),
          page("margins", "margins", "moderate", "moderateMargins", "Moderate", "Moderate: 1 in top and bottom, 0.75 in left and right"),
          page("margins", "margins", "wide", "wideMargins", "Wide", "Wide: 1 in top and bottom, 2 in left and right"),
          { ...it("layout.margins", "moderateMargins", "Custom Margins…", "Custom Margins: type the size of each side"), dlg: "word:margins", tid: "custom-margins" },
        ], "Margins: the white space around the text"),
        c: "layout.margins",
        tid: "layout.margins",
      },
      {
        ...menu("landscape", "Orientation", [
          page("orientation", "orientation", "portrait", "pageA4", "Portrait"),
          page("orientation", "orientation", "landscape", "landscape", "Landscape"),
        ], "Orientation: portrait or landscape pages"),
        c: "layout.orientation",
        tid: "layout.orientation",
      },
      {
        ...menu("pageA4", "Size", [
          page("size", "size", "letter", "pageA4", "Letter", 'Letter: 8.5" x 11"'),
          page("size", "size", "tabloid", "pageA4", "Tabloid", 'Tabloid: 11" x 17"'),
          page("size", "size", "legal", "pageLegal", "Legal", 'Legal: 8.5" x 14"'),
          page("size", "size", "executive", "pageA4", "Executive", 'Executive: 7.25" x 10.5"'),
          page("size", "size", "a3", "pageA4", "A3", "A3: 29.7 x 42 cm"),
          page("size", "size", "a4", "pageA4", "A4", "A4: 21 x 29.7 cm"),
          page("size", "size", "a5", "pageA4", "A5", "A5: 14.8 x 21 cm"),
          page("size", "size", "b4", "pageA4", "B4 (JIS)", "B4 (JIS): 25.7 x 36.4 cm"),
          page("size", "size", "b5", "pageA4", "B5 (JIS)", "B5 (JIS): 18.2 x 25.7 cm"),
          { ...it("layout.size", "pageA4", "More Paper Sizes…", "More Paper Sizes: type a width and a height"), dlg: "word:paper", tid: "custom-paper" },
        ], "Size: the paper the document is laid out for"),
        c: "layout.size",
        tid: "layout.size",
      },
      {
        ...menu("columns", "Columns", [
          page("columns", "columns", "1", "columns", "One"),
          page("columns", "columns", "2", "columns", "Two"),
          page("columns", "columns", "3", "columns", "Three"),
          page("columns", "columns", "left", "columns", "Left", "Left: two columns, the left one narrower"),
          page("columns", "columns", "right", "columns", "Right", "Right: two columns, the right one narrower"),
        ], "Columns: set the text in columns"),
        c: "layout.columns",
        tid: "layout.columns",
      },
      {
        ...menu("pageBreak", "Breaks", [
          it("insert.break=page", "pageBreak", "Page", "Page break: the text after it starts on the next page"),
          it("insert.break=column", "columns", "Column", "Column break: the text after it starts in the next column"),
          it("insert.break=nextPage", "pageBreak", "Section: Next Page", "Section break: a new section on the next page, with its own page setup"),
          it("insert.break=continuous", "pageBreakBefore", "Section: Continuous", "Section break: a new section on the same page"),
          it("insert.break=evenPage", "pageBreak", "Section: Even Page", "Section break: a new section on the next even page"),
          it("insert.break=oddPage", "pageBreak", "Section: Odd Page", "Section break: a new section on the next odd page"),
          it("home.page-break-before", "pageBreakBefore", "Page Break Before", "Page Break Before: always start this paragraph on a new page"),
        ], "Breaks: start a new page, column or section"),
        c: "insert.break",
        tid: "insert.break",
      },
    ],
  },
  {
    g: "Paragraph",
    rows: [
      [
        it("home.paragraph", "indent", "Indent Left", "Indent Left: how far the paragraph starts from the left margin", { sz: "indl", tid: "indent-left" }),
        it("home.paragraph", "spaceBefore", "Before", "Spacing Before: space above the paragraph", { sz: "spb", tid: "space-before" }),
      ],
      [
        it("home.paragraph", "indentRight", "Indent Right", "Indent Right: how far the paragraph ends from the right margin", { sz: "indr", tid: "indent-right" }),
        it("home.paragraph", "spaceAfter", "After", "Spacing After: space below the paragraph", { sz: "spa", tid: "space-after" }),
      ],
    ],
  },
];

// ---- Review ----

const review = () => [
  { ...PROOFING },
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
      splitBig("accept", "Accept", [
        it("review.accept", "accept", "Accept This Change", "Accept the change at the cursor, or the next one"),
        it("review.accept-all", "acceptAll", "Accept All Changes", "Accept every change in the document"),
      ]),
      it("review.reject", "reject", "Reject", "Reject the change at the cursor, or the next one"),
      splitBig("reject", "Reject", [
        it("review.reject", "reject", "Reject This Change", "Reject the change at the cursor, or the next one"),
        it("review.reject-all", "rejectAll", "Reject All Changes", "Reject every change in the document"),
      ]),
      // Revision count; its label is refreshed from the engine (`rc`). Opens the Reviewing Pane.
      { i: "reviewPane", l: "0 changes", t: "Tracked changes: show the Reviewing Pane", rc: 1 },
    ],
  },
];

// ---- Table Design and Table Layout (while the caret is in a table) ----

/** A Table Style Options box; the engine reports whether it is on (`data-pt..`). */
const styleOption = (name, l, tip, pck) => it(`tabledesign.${name}`, "accept", l, tip, { cb: 1, pck });

/** Word's Table Styles by family, in the gallery's order; the engine draws each in the document's colours. */
const TABLE_STYLES = [
  ["Plain Tables", [["TableGrid", "Table Grid"], ["TableGridLight", "Table Grid Light"], ["PlainTable1", "Plain Table 1"], ["PlainTable2", "Plain Table 2"], ["PlainTable4", "Plain Table 4"]]],
  ...[
    ["Grid Tables", "GridTable1Light", "Grid Table 1 Light"],
    ["Grid Tables", "GridTable4", "Grid Table 4"],
    ["Grid Tables", "GridTable5Dark", "Grid Table 5 Dark"],
    ["List Tables", "ListTable3", "List Table 3"],
    ["List Tables", "ListTable4", "List Table 4"],
  ].map(([family, id, l]) => [family, [[id, l], ...[1, 2, 3, 4, 5, 6].map((n) => [`${id}-Accent${n}`, `${l} - Accent ${n}`])]]),
];
const tableStyles = () => [
  ...TABLE_STYLES.flatMap(([fam, all]) => all.map(([id, l]) => it(`tabledesign.style=${id}`, "table", l, l, { fam }))),
  it("tabledesign.style=none", "clear", "Clear Table Style", "Clear: a plain table without lines or colours"),
];

const cellBorders = () => [
  ...[...BORDERS, ["insideH", "borderInside", "Inside Horizontal Border"], ["insideV", "borderInside", "Inside Vertical Border"]].map(([v, i, l]) =>
    it(`tabledesign.borders=${v}`, i, l, `${l} on the selected cells`),
  ),
  it("tabledesign.borders=outside:single:1.5", "borderOutside", "Thick Outside Borders", "A 1.5 pt line around the selected cells"),
  it("tabledesign.borders=all:double", "borderDouble", "Double Borders", "Double lines on every side of the selected cells"),
  it("tabledesign.borders=all:dashed", "borderDash", "Dashed Borders", "Dashed lines on every side of the selected cells"),
  it("tabledesign.borders=all:dotted", "borderDot", "Dotted Borders", "Dotted lines on every side of the selected cells"),
];

const tableDesign = () => [
  {
    g: "Table Style Options",
    rows: [
      [
        styleOption("header-row", "Header Row", "Format the first row of the table specially", "pthr"),
        styleOption("total-row", "Total Row", "Format the last row of the table specially", "pttr"),
        styleOption("banded-rows", "Banded Rows", "Shade even and odd rows differently", "ptbr"),
      ],
      [
        styleOption("first-column", "First Column", "Format the first column of the table specially", "ptfc"),
        styleOption("last-column", "Last Column", "Format the last column of the table specially", "ptlc"),
        styleOption("banded-columns", "Banded Columns", "Shade even and odd columns differently", "ptbc"),
      ],
    ],
  },
  {
    g: "Table Styles",
    big: [
      {
        i: "table",
        l: "Table Styles",
        t: "Table Styles: pick a look for the table",
        c: "tabledesign.style",
        tid: "tabledesign.styles",
        tbl: 1,
        gallery: { title: "Table Style", label: "Table Styles", families: ["Plain Tables", "Grid Tables", "List Tables"] },
        m: tableStyles(),
      },
    ],
    rows: [
      colorSplit("tabledesign.shading", "fill", "Shading", "cell", { lbl: 1 }),
      [{ ...menu("borderAll", "Borders", cellBorders(), "Borders on the selected cells"), c: "tabledesign.borders", tid: "tabledesign.borders", lbl: 1 }],
    ],
  },
];

const alignCell = (v, h) => {
  const l = `Align ${v === "middle" ? "Center" : v[0].toUpperCase() + v.slice(1)} ${h[0].toUpperCase() + h.slice(1)}`.replace("Center Center", "Center");
  const icon = `cell${v[0].toUpperCase()}${v.slice(1)}${h[0].toUpperCase()}${h.slice(1)}`;
  return it(`tablelayout.align=${v}-${h}`, icon, l, `${l}: where the text sits in the cell`, { p: 1, chk: "ptal", v: `${v}-${h}` });
};
const inCell = (v, l, tip) => it(`tablelayout.cell-margins=${v}`, v === "0,0.08,0,0.08" ? "moderateMargins" : "narrowMargins", l, `Cell margins: ${tip}`, { chk: "ptcm", v });
const place = (v, l) => it(`tablelayout.position=${v}`, v, l, `The table sits at the ${v} of the text column`, { chk: "ptpos", v });

/** Commands on the selected cells, or the caret's. Ids are engine `tablelayout.*` commands. */
const tableLayout = () => [
  {
    g: "Rows & Columns",
    big: [
      it("tablelayout.row-above", "rowAdd", "Insert Above", "Insert as many rows as are selected above them"),
      it("tablelayout.row-below", "rowAdd", "Insert Below", "Insert as many rows as are selected below them"),
      it("tablelayout.col-left", "colAdd", "Insert Left", "Insert as many columns as are selected to their left"),
      it("tablelayout.col-right", "colAdd", "Insert Right", "Insert as many columns as are selected to their right"),
    ],
  },
  {
    g: "Delete",
    rows: [
      [it("tablelayout.delete-row", "rowDel", "Delete Row", "Delete the selected rows", { lbl: 1 })],
      [it("tablelayout.delete-column", "colDel", "Delete Column", "Delete the selected columns", { lbl: 1 })],
      [it("tablelayout.delete-table", "tableDel", "Delete Table", "Delete the whole table", { lbl: 1 })],
    ],
  },
  {
    g: "Merge",
    rows: [
      [it("tablelayout.merge", "mergeCenter", "Merge Cells", "Merge Cells: make the selected cells one cell", { lbl: 1 })],
      [it("tablelayout.split", "splitCells", "Split Cells", "Split Cells: cut the cell into more columns or rows", { spl: 1, lbl: 1 })],
      [it("tablelayout.split-table", "distributeV", "Split Table", "Split Table: the row at the cursor starts a second table", { lbl: 1 })],
    ],
  },
  {
    g: "Cell Size",
    big: [
      {
        ...menu("sizeWidth", "AutoFit", [
          it("tablelayout.autofit=contents", "sizeWidth", "AutoFit Contents", "Columns as wide as their text"),
          it("tablelayout.autofit=window", "distributeH", "AutoFit Window", "The table as wide as the text column"),
        ], "AutoFit: let the text or the page set the column widths"),
        c: "tablelayout.autofit",
        tid: "tablelayout.autofit",
      },
    ],
    rows: [
      [
        it("tablelayout.height", "sizeHeight", "Height", "Table Row Height: the least height of the selected rows", { sz: "cellh" }),
        it("tablelayout.distribute-rows", "distributeV", "Distribute Rows", "Make the selected rows (all rows with only one selected) the same height"),
      ],
      [
        it("tablelayout.width", "sizeWidth", "Width", "Table Column Width: the width of the selected columns", { sz: "cellw" }),
        it("tablelayout.distribute-columns", "distributeH", "Distribute Columns", "Make the selected columns (all columns with only one selected) the same width"),
      ],
    ],
  },
  {
    g: "Alignment",
    big: [
      {
        ...menu("moderateMargins", "Cell Margins", [
          inCell("0,0.08,0,0.08", "Normal", '0.08" left and right'),
          inCell("0,0,0,0", "None", "none"),
          inCell("0.05,0.05,0.05,0.05", "Narrow", '0.05" on every side'),
          inCell("0.1,0.15,0.1,0.15", "Wide", '0.15" left and right, 0.1" above and below'),
        ], "Cell Margins: the space between a cell's border and its text"),
        c: "tablelayout.cell-margins",
        tid: "tablelayout.margins",
      },
      {
        ...menu("center", "Position", [place("left", "Left"), place("center", "Center"), place("right", "Right")], "Position: where the table sits between the margins"),
        c: "tablelayout.position",
        tid: "tablelayout.position",
      },
    ],
    rows: ["top", "middle", "bottom"].map((v) => ["left", "center", "right"].map((h) => alignCell(v, h))),
  },
  {
    g: "Data",
    big: [
      {
        ...menu("sortAsc", "Sort", [
          it("tablelayout.sort=asc", "sortAsc", "Sort Ascending", "Sort the rows by the cursor's column, smallest or A first"),
          it("tablelayout.sort=desc", "sortAsc", "Sort Descending", "Sort the rows by the cursor's column, largest or Z first"),
        ], "Sort: put the rows in order of the cursor's column"),
        c: "tablelayout.sort",
        tid: "tablelayout.sort",
      },
    ],
    rows: [
      [it("tablelayout.repeat-header", "rowAdd", "Repeat Header Rows", "Repeat Header Rows: show the rows down to the cursor again at the top of every page", { p: 1, chk: "pthead", v: "1", lbl: 1 })],
      [it("tablelayout.to-text", "text", "Convert to Text", "Convert to Text: one paragraph a row, with tabs between its cells", { lbl: 1 })],
    ],
  },
];

// ---- Picture Format (while a picture is picked) ----

const wrapText = (v, i, l, tip) => it(`picture.wrap=${v}`, i, l, `${l}: ${tip}`, { chk: "wpwrap", v });
const pictureFormat = () => [
  {
    g: "Adjust",
    big: [
      it("picture.change", "picture", "Change Picture", "Change Picture: put another image file in its place, at the same width"),
      { ...it("format.alt-text", "altText", "Alt Text", "Alt Text: what a screen reader says for the picture"), dlg: "alt" },
    ],
  },
  {
    g: "Arrange",
    big: [
      {
        ...menu("wrap", "Wrap Text", [
          wrapText("inline", "text", "In Line with Text", "it moves with the text, as a letter does"),
          wrapText("square", "wrap", "Square", "text flows around its box"),
          wrapText("tight", "wrap", "Tight", "text flows close to it"),
          wrapText("top-bottom", "pageBreakBefore", "Top and Bottom", "text stops above it and goes on below"),
          wrapText("behind", "back", "Behind Text", "text runs over it"),
          wrapText("front", "forward", "In Front of Text", "it covers the text"),
        ], "Wrap Text: how the text flows around the picture"),
        c: "picture.wrap",
        tid: "picture.wrap",
      },
      {
        ...menu("center", "Align", [
          ["left", "Left"],
          ["center", "Center"],
          ["right", "Right"],
        ].map(([v, l]) => it(`picture.position=${v}`, v, l, `The picture sits at the ${v} of the text`, { chk: "wpside", v })), "Align: where the picture sits between the margins"),
        c: "picture.position",
        tid: "picture.position",
      },
      { ...menu("rotateRight", "Rotate", ["arrange.rotate-right", "arrange.rotate-left", "arrange.flip-vertical", "arrange.flip-horizontal"].map((c) => ({ ...arrangeEntry(c), t: `${arrangeEntry(c).l} the picture` })), "Rotate: turn or mirror the picture"), tid: "picture-rotate" },
      it("picture.delete", "trash", "Delete", "Delete the picture (Delete)"),
    ],
  },
  {
    g: "Size",
    big: [
      it("picture.crop", "crop", "Crop", "Crop: drag the edges of the picture, or the picture behind them. Enter when done"),
      { ...splitBig("crop", "Crop", CROP_MENU), tid: "format-crop" },
      it("picture.reset", "undo", "Reset Picture", "Reset Picture: the whole picture again, upright"),
    ],
    rows: [
      [
        it("format.height", "sizeHeight", "Height", "Picture Height: the width follows", { sz: "height" }),
        it("format.rotation", "rotateAngle", "Rotation", "Rotation: degrees clockwise", { sz: "rotation" }),
      ],
      [it("format.width", "sizeWidth", "Width", "Picture Width: the height follows", { sz: "width" })],
    ],
  },
];

// ---- Header & Footer (while one is being typed in) ----

const DATE_FIELDS = [
  ["MMMM d, yyyy", { year: "numeric", month: "long", day: "numeric" }],
  ["dddd, MMMM d, yyyy", { weekday: "long", year: "numeric", month: "long", day: "numeric" }],
  ["M/d/yyyy", { year: "numeric", month: "numeric", day: "numeric" }],
  ["yyyy-MM-dd", null],
];
const dateFields = () => {
  const now = new Date();
  const two = (n) => String(n).padStart(2, "0");
  return [
    ...DATE_FIELDS.map(([picture, as], i) => {
      const text = as ? now.toLocaleDateString("en-US", as) : `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
      return it(`insert.field=DATE \\@ "${picture}"`, "dateTime", text, `The date, always today's: ${text}`, { tid: `date-field-${i}` });
    }),
    it('insert.field=TIME \\@ "h:mm AM/PM"', "dateTime", now.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" }), "The time, always the present one", { tid: "time-field" }),
  ];
};

const headerFooter = () => [
  {
    g: "Header & Footer",
    big: [
      storyMenu("header", "headerDoc", "Header", "top"),
      storyMenu("footer", "footerDoc", "Footer", "bottom"),
      pageNumberMenu([
        it("insert.field=PAGE", "slideNumber", "Current Position", "Current Position: the page's number at the cursor"),
        it("insert.field=NUMPAGES", "slideNumber", "Number of Pages", "Number of Pages: how many pages there are, at the cursor"),
      ]),
    ],
  },
  {
    g: "Insert",
    big: [
      { ...menu("dateTime", "Date & Time", dateFields(), "Date & Time: a date that is always today's, at the cursor"), c: "insert.field", tid: "insert.date-field" },
      it("insert.picture", "picture", "Pictures", "Insert a picture from a file, such as a logo"),
    ],
  },
  {
    g: "Navigation",
    big: [
      goTo("-:header", "headerDoc", "Go to Header", "Go to Header: type at the top of this page", { tid: "go-to-header" }),
      goTo("-:footer", "footerDoc", "Go to Footer", "Go to Footer: type at the bottom of this page", { tid: "go-to-footer" }),
    ],
  },
  {
    g: "Options",
    rows: [
      [it("headerfooter.first", "accept", "Different First Page", "Different First Page: the first page has a header and footer of its own", { cb: 1, pck: "whfirst" })],
      [it("headerfooter.odd-even", "accept", "Different Odd & Even Pages", "Different Odd & Even Pages: left and right pages have headers and footers of their own", { cb: 1, pck: "whodd" })],
    ],
  },
  {
    g: "Position",
    rows: [
      [it("headerfooter.header-distance", "spaceBefore", "Header from Top", "Header from Top: how far the header stands from the top of the page", { sz: "hdrtop" })],
      [it("headerfooter.footer-distance", "spaceAfter", "Footer from Bottom", "Footer from Bottom: how far the footer stands from the bottom of the page", { sz: "ftrbot" })],
    ],
  },
  { g: "Close", big: [goTo("", "close", "Close Header and Footer", "Close Header and Footer (Esc): go back to the text", { tid: "close-header-footer" })] },
];

/** The tabs before View, and the contextual ones after it. */
export const docxTabs = (symbols) => ({ Home: home(), Insert: insert(symbols), Design: design(), Layout: layout(), References: references(), Review: review() });
export const docxContextTabs = () => ({ "Table Design": tableDesign(), "Table Layout": tableLayout(), "Picture Format": pictureFormat(), "Header & Footer": headerFooter() });
