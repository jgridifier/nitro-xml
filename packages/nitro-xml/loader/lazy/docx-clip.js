// SPDX-License-Identifier: MIT
// Word's clipboard with formatting. The engine's `docx-copy` gives the selected text with its look as
// `{ exact, lines: [{ runs: [{ text, look, link }], paragraph, list, whole }] }`, a line being `{ table: { rows, widths,
// block } }` where the selection takes cells of a table, and `docx-paste` takes the same back as
// `rich`. This module writes that as HTML for other programs, and reads the HTML of a web page, a mail or Word itself
// into it. Lazy: fetched with the first copy or the first paste of HTML.

import { HIGHLIGHTS } from "./ribbon/color-menu.js";

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
/** `w:highlight` names, in the order of the ribbon's palette. */
const PENS = ["yellow", "green", "cyan", "magenta", "blue", "red", "darkBlue", "darkCyan", "darkGreen", "darkMagenta", "darkRed", "darkYellow", "darkGray", "lightGray", "black"];
const penHex = (name) => HIGHLIGHTS[PENS.indexOf(name)]?.[0];

// ---- out ----
function runHtml(r) {
  const k = r.look || {};
  const css = [];
  const line = [k.underline && "underline", (k.strike || k.doubleStrike) && "line-through"].filter(Boolean);
  if (k.fontFamily && !k.fontFamily.startsWith("+")) css.push(`font-family:'${k.fontFamily.replace(/['\\;]/g, "")}'`);
  if (k.fontSize) css.push(`font-size:${Number(k.fontSize)}pt`);
  if (/^#[0-9a-f]{6}$/i.test(k.color || "")) css.push(`color:${k.color}`);
  if (k.bold) css.push("font-weight:bold");
  if (k.italic) css.push("font-style:italic");
  if (line.length) css.push(`text-decoration:${line.join(" ")}`);
  if (penHex(k.highlight)) css.push(`background-color:#${penHex(k.highlight)}`);
  if (k.caps) css.push("text-transform:uppercase");
  if (k.smallCaps) css.push("font-variant:small-caps");
  let h = esc(r.text).replace(/[\n\v]/g, "<br>").replace(/\t/g, '<span style="white-space:pre">\t</span>');
  if (k.verticalAlign === "superscript") h = `<sup>${h}</sup>`;
  if (k.verticalAlign === "subscript") h = `<sub>${h}</sub>`;
  h = `<span style="${esc(css.join(";"))}">${h}</span>`;
  return r.link && r.link.href ? `<a href="${esc(r.link.href)}">${h}</a>` : h;
}

/** A copied table: its merged cells, column widths and shading, with a line around each cell where the table has lines. */
function tableHtml({ rows, widths, block }) {
  const of = (r, c) => block?.rows?.[r]?.[c] || {};
  const lined = block && (block.borders || block.style);
  const col = (r, c) => (block?.rows?.[r] || []).slice(0, c).reduce((n, cell) => n + (cell.gridSpan || 1), 0);
  let h = `<table style="border-collapse:collapse">`;
  if (widths?.length) h += `<colgroup>${widths.map((w) => `<col style="width:${Math.round(w / 15)}px">`).join("")}</colgroup>`;
  rows.forEach((row, r) => {
    h += "<tr>";
    row.forEach((lines, c) => {
      const cell = of(r, c);
      if (cell.verticalMerge && cell.verticalMerge !== "restart") return;
      let down = 1;
      if (cell.verticalMerge) {
        const under = (y) => (block.rows[y] || []).findIndex((o, x) => col(y, x) === col(r, c) && o.verticalMerge && o.verticalMerge !== "restart");
        while (r + down < rows.length && under(r + down) >= 0) down++;
      }
      const css = ["padding:2px 7px", "vertical-align:top"];
      if (lined) css.push("border:1px solid #000");
      if (/^#?[0-9a-f]{6}$/i.test(cell.shadingFill || "")) css.push(`background-color:#${cell.shadingFill.replace("#", "")}`);
      h += `<td${cell.gridSpan > 1 ? ` colspan="${cell.gridSpan}"` : ""}${down > 1 ? ` rowspan="${down}"` : ""} style="${css.join(";")}">${toHtml({ lines: lines.length ? lines : [{ runs: [], whole: true }] })}</td>`;
    });
    h += "</tr>";
  });
  return h + "</table>";
}

/** The HTML of copied text. Part of one paragraph is a run of text; more is paragraphs, headings and lists. */
export function toHtml(rich) {
  const lines = rich.lines;
  const body = (l) => (l.runs || []).map(runHtml).join("");
  if (lines.length === 1 && !lines[0].whole && !lines[0].table) return body(lines[0]);
  let h = "";
  const open = []; // the lists open now, outermost first
  const down = (to) => {
    while (open.length > to) h += `</li></${open.pop()}>`;
  };
  for (const l of lines) {
    if (l.table) {
      down(0);
      h += tableHtml(l.table);
      continue;
    }
    if (l.list) {
      const [kind, level] = l.list;
      const tag = kind === "bullet" ? "ul" : "ol";
      down(level + 1);
      if (open.length === level + 1 && open[level] !== tag) down(level);
      if (open.length === level + 1) h += "</li><li>";
      while (open.length <= level) {
        h += `<${tag}><li>`;
        open.push(tag);
      }
      h += body(l);
      continue;
    }
    down(0);
    const p = l.paragraph || {};
    const n = /^heading\s?([1-6])$/i.exec(p.style || "");
    const tag = n ? `h${n[1]}` : "p";
    const align = p.align === "both" ? "justify" : p.align;
    h += `<${tag}${/^(center|right|justify)$/.test(align || "") ? ` style="text-align:${align}"` : ""}>${body(l) || "<br>"}</${tag}>`;
  }
  down(0);
  return h;
}

// ---- in ----
const BLOCK = /^(address|article|aside|blockquote|body|center|dd|div|dl|dt|figure|figcaption|footer|form|h[1-6]|header|hr|html|li|main|nav|ol|p|pre|section|table|tbody|tfoot|thead|tr|ul)$/;
const SKIP = /^(head|link|meta|noscript|script|style|template|title|o:p|xml)$/;
const LINK = /^(https?:\/\/.|mailto:.|tel:.|ftp:\/\/.)/i;

/** `rgb(1, 2, 3)` or `#abc` as `RRGGBB`; null for none, transparent or a name this does not know. */
export function hex(value) {
  const v = String(value || "").trim().toLowerCase();
  let m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/.exec(v);
  if (m) return (m[1].length === 3 ? [...m[1]].map((c) => c + c).join("") : m[1]).toUpperCase();
  m = /^rgba?\(\s*(\d+)[\s,]+(\d+)[\s,]+(\d+)(?:[\s,/]+([\d.]+)(%?))?\s*\)$/.exec(v);
  if (m) return Number(m[4] ?? 1) === 0 ? null : [1, 2, 3].map((i) => Math.min(255, +m[i]).toString(16).padStart(2, "0")).join("").toUpperCase();
  return { black: "000000", white: "FFFFFF", red: "FF0000", yellow: "FFFF00", blue: "0000FF", green: "008000", gray: "808080", lime: "00FF00", aqua: "00FFFF", fuchsia: "FF00FF", navy: "000080", windowtext: "000000" }[v] ?? null;
}

/** A CSS length in points; null for one that depends on something else. */
export function points(value) {
  const m = /^([\d.]+)(pt|px)$/.exec(String(value || "").trim());
  if (!m) return null;
  const pt = +m[1] * (m[2] === "px" ? 0.75 : 1);
  return pt >= 1 && pt <= 1638 ? Math.round(pt * 2) / 2 : null;
}

/** The highlighter colour nearest to a background; white and near-white are paper. */
export function pen(value) {
  const h = hex(value);
  if (!h) return null;
  const [r, g, b] = [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16));
  if (Math.min(r, g, b) >= 0xf0) return null;
  let best = null;
  let bd = Infinity;
  HIGHLIGHTS.forEach(([to], i) => {
    const d = [r, g, b].reduce((s, c, j) => s + (c - parseInt(to.slice(j * 2, j * 2 + 2), 16)) ** 2, 0);
    if (d < bd) [best, bd] = [PENS[i], d];
  });
  return best;
}

/** What an element adds to the look of the text in it. */
function lookOf(node, tag, look, heading) {
  const k = { ...look };
  const s = node.style || {};
  if (tag === "b" || tag === "strong" || tag === "th") k.bold = true;
  if (tag === "i" || tag === "em" || tag === "cite" || tag === "var") k.italic = true;
  if (tag === "u" || tag === "ins") k.underline = true;
  if (tag === "s" || tag === "strike" || tag === "del") k.strike = true;
  if (tag === "sup") k.verticalAlign = "superscript";
  if (tag === "sub") k.verticalAlign = "subscript";
  if (tag === "mark") k.highlight = "yellow";
  if (tag === "code" || tag === "pre" || tag === "kbd" || tag === "samp") k.fontFamily = "Courier New";
  const flag = (key, on) => (on ? (k[key] = true) : delete k[key]);
  if (s.fontWeight) flag("bold", s.fontWeight === "bold" || s.fontWeight === "bolder" || +s.fontWeight >= 600);
  if (s.fontStyle) flag("italic", /italic|oblique/.test(s.fontStyle));
  const line = s.textDecorationLine || s.textDecoration || "";
  if (/underline/.test(line)) k.underline = true;
  if (/line-through/.test(line)) k.strike = true;
  if (/^(super|sub)$/.test(s.verticalAlign || "")) k.verticalAlign = s.verticalAlign === "super" ? "superscript" : "subscript";
  const face = (s.fontFamily || "").split(",")[0].trim().replace(/^["']|["']$/g, "");
  if (face && !/^(inherit|initial|unset|-apple-system|system-ui|serif|sans-serif|monospace|ui-|var\()/i.test(face)) k.fontFamily = face;
  const color = hex(s.color);
  if (color) k.color = "#" + color;
  if (points(s.fontSize)) k.fontSize = points(s.fontSize);
  if (s.backgroundColor) k.highlight = pen(s.backgroundColor) || undefined;
  // A heading's size, weight and colour are its style's here, as when it is typed in this document.
  if (heading) for (const key of ["bold", "fontSize", "color", "fontFamily"]) delete k[key];
  return k;
}

const PLAIN = { look: {}, paragraph: {}, list: null, href: null, pre: false, heading: false };
const elements = (node, tag) => [...node.childNodes].filter((c) => c.nodeType === 1 && (!tag || tag.test(c.localName)));
const holds = (node, tag) => elements(node).some((c) => c.localName === tag || holds(c, tag));
const px = (node, i = 0) => {
  const w = parseFloat((node.style && /px$/.test(node.style.width || "") && node.style.width) || node.getAttribute("width") || "");
  return Number.isFinite(w) && !/%/.test(node.getAttribute("width") || "") ? Math.round(w * 15) : i;
};

/**
 * A `<table>` as rows of cells, each the lines in it, with its column widths in twips; null for one that only lays a page
 * out (one cell, or tables inside it), whose text is read as text. A merged cell keeps its place: the ones it covers are empty.
 */
function readTable(node, at) {
  if (holds(node, "table")) return null;
  const trs = elements(node, /^(tr|thead|tbody|tfoot)$/).flatMap((c) => (c.localName === "tr" ? [c] : elements(c, /^tr$/)));
  const rows = trs.map(() => []);
  let widths = elements(node, /^(col|colgroup)$/)
    .flatMap((c) => (c.localName === "col" ? [c] : elements(c, /^col$/)))
    .flatMap((c) => Array(Math.min(63, +c.getAttribute("span") || 1)).fill(px(c)));
  trs.forEach((tr, r) => {
    let c = 0;
    const own = [];
    for (const td of elements(tr, /^t[dh]$/)) {
      while (rows[r][c]) c++;
      const span = Math.min(63, +td.getAttribute("colspan") || 1);
      const down = Math.min(trs.length - r, +td.getAttribute("rowspan") || 1);
      for (let y = 0; y < down; y++) for (let x = 0; x < span; x++) rows[r + y][c + x] = [];
      rows[r][c] = linesOf(td, { ...PLAIN, look: at.look, cell: true });
      own.push(span === 1 ? px(td) : 0);
      c += span;
    }
    if (!widths.length && own.length && own.every(Boolean)) widths = own;
  });
  const cols = Math.max(0, ...rows.map((r) => r.length));
  if (rows.length * cols < 2) return null;
  return { rows: rows.map((r) => Array.from({ length: cols }, (_, i) => r[i] || [])), widths: widths.length === cols && widths.every(Boolean) ? widths : undefined };
}

/** The lines of runs, and the tables between them, in `root`. */
function linesOf(root, from) {
  const lines = [];
  let line = null;
  let space = true; // at the start of a line, or after a space: the next space collapses
  const start = (at) => {
    line = { runs: [], paragraph: { ...at.paragraph } };
    if (at.list) line.list = at.list;
    space = true;
  };
  const end = () => {
    if (!line) return;
    const last = line.runs[line.runs.length - 1];
    if (last && !last.keep) last.text = last.text.replace(/ $/, "");
    line.runs = line.runs.filter((r) => r.text);
    if (line.runs.length || line.blank) lines.push(line);
    line = null;
  };
  const add = (text, at) => {
    if (!line) start(at);
    const prev = line.runs[line.runs.length - 1];
    if (prev && prev.look === at.look && prev.href === at.href) prev.text += text;
    else line.runs.push({ text, look: at.look, href: at.href, keep: at.pre });
  };
  const walk = (node, at) => {
    if (node.nodeType === 3) {
      let t = node.nodeValue || "";
      if (at.pre) {
        t.split(/\r?\n/).forEach((part, i) => {
          if (i) end();
          if (part) add(part, at);
        });
        return;
      }
      t = t.replace(/[ \t\r\n\f]+/g, " ");
      if (space) t = t.replace(/^ /, "");
      if (!t) return;
      add(t.replace(/\u00a0/g, " "), at);
      space = t.endsWith(" ");
      return;
    }
    if (node.nodeType !== 1) return;
    const tag = node.localName || "";
    // `mso-list:Ignore` is the number Word paints before a list item; the item itself is told by its class.
    const css = (node.getAttribute && node.getAttribute("style")) || "";
    if (SKIP.test(tag) || /mso-list:\s*ignore/i.test(css) || (node.style && node.style.display === "none")) return;
    if (tag === "br") {
      if (at.pre || line) add("\n", at);
      else (start(at), (line.blank = true), end());
      space = true;
      return;
    }
    if (tag === "td" || tag === "th") {
      if (line && node.previousElementSibling) add("\t", at);
      space = true;
    }
    const block = BLOCK.test(tag) || node === root;
    if (block) end();
    const table = tag === "table" && !at.cell && readTable(node, at);
    if (table) return void lines.push({ table });
    const h = /^h([1-6])$/.exec(tag) || /^heading ?([1-6])$/i.exec((node.className || "").toString().replace(/^MsoHeading/, "heading"));
    const to = { ...at, look: lookOf(node, tag, at.look, h || at.heading), heading: at.heading || !!h, pre: at.pre || tag === "pre" || /^pre/.test((node.style && node.style.whiteSpace) || "") };
    if (block) {
      to.paragraph = {};
      if (h) to.paragraph.style = `Heading${h[1]}`;
      const align = (node.style && node.style.textAlign) || (node.getAttribute && node.getAttribute("align")) || at.paragraph.align;
      if (/^(center|right|justify)$/.test(align || "")) to.paragraph.align = align;
      if (tag === "ul" || tag === "ol") to.list = [tag === "ul" ? "bullet" : "number", at.list ? at.list[1] + 1 : 0];
      const mso = /mso-list:\s*l\d+\s+level(\d)/i.exec(css);
      if (mso) to.list = [/[•·o§]/.test((node.textContent || "").trim()[0] || "") ? "bullet" : "number", +mso[1] - 1];
    }
    if (tag === "a") {
      const href = (node.getAttribute("href") || "").trim();
      if (LINK.test(href)) to.href = href;
    }
    for (const c of node.childNodes) walk(c, to);
    if (block) end();
  };
  walk(root, from);
  end();
  return lines.map((l) => l.table ? l : {
    whole: true,
    paragraph: l.paragraph,
    list: l.list,
    runs: l.runs.map((r) => ({ text: r.text, look: { ...r.look }, link: r.href ? { href: r.href } : undefined })),
  });
}

/** Copied HTML as lines of runs and tables, or null when it holds neither. `root` is the parsed body. */
export function readHtml(root) {
  const lines = linesOf(root, PLAIN);
  return lines.length ? { exact: false, lines } : null;
}

export const fromHtml = (html) => readHtml(new DOMParser().parseFromString(html, "text/html").body);
