# Word ribbon commands

Every button of the Word ribbon runs one command, so your own toolbar, menu or agent can run it too:

```js
const word = document.querySelector("nitro-docx");
await word.shellAction("cmd", "insert.table=3x4");
await word.shellAction("cmd", 'insert.link={"href":"https://example.com","text":"our site"}');
```

A command acts on the selected text, or where the cursor is, and is one undo step. What follows `=` is its argument. One that
cannot run changes nothing and says why.

| Command | Argument |
| --- | --- |
| `home.style-apply` | a paragraph style's id: `Quote` |
| `home.underline` | `single`, `double`, `thick`, `dotted`, `dash`, `wave`, `none` |
| `home.font-color`, `home.highlight`, `home.shading` | `RRGGBB`, `none`, or a theme color such as `scheme:accent1:20000:80000` (its lightness times 20%, plus 80%) |
| `home.borders` | `all`, `outside`, `inside`, `none`, `top`, `bottom`, `left`, `right` |
| `home.multilevel` | `decimal` (1. 1.1. 1.1.1.), `parentheses`, `outline`, `bullets`, `none`; for the headings `headings-decimal`, `headings-outline`, `headings-article`, `headings-chapter`; or your own, below |
| `home.marks` | `on`, `off`, or nothing to turn the formatting marks the other way. Nothing is saved; works in a viewer too |
| `home.line-spacing` | lines: `1.5` |
| `home.change-case` | `sentence`, `lower`, `upper`, `each-word`, `toggle` |
| `layout.margins` | `normal`, `narrow`, `moderate`, `wide`, or inches for top, right, bottom and left: `1,0.75,1,0.75` |
| `layout.orientation` | `portrait`, `landscape` |
| `layout.size` | `letter`, `legal`, `a4` and so on, or inches: `8.5,11` |
| `layout.columns` | `1`, `2`, `3`, `left`, `right` |
| `insert.break` | `page`, `column`, `nextPage`, `continuous`, `evenPage`, `oddPage` |
| `insert.drop-cap` | `drop`, `margin`, `none`, or `{"kind":"drop","lines":3,"distance":4}` (points) |
| `insert.table` | rows x columns: `3x4` |
| `insert.link` | `{"href","text"}`, or `{"remove":true}` |
| `insert.header`, `insert.footer` | `{"left","center","right","differentFirst"}`; `{page}`, `{pages}` and `{date}` in the text are fields |
| `insert.page-number` | place, side and look: `bottom:center:of` (looks: `plain`, `page`, `of`), or `remove` |
| `insert.field` | in an open header or footer: `PAGE`, `NUMPAGES`, `SECTIONPAGES`, or a date that is always today's: `DATE \@ "MMMM d, yyyy"` |
| `headerfooter.first`, `headerfooter.odd-even` | `on`, `off`, or nothing to turn it the other way |
| `headerfooter.header-distance`, `headerfooter.footer-distance` | inches from the edge of the page |
| `headerfooter.remove` | `header`, `footer` |
| `design.theme` | `{"theme":"Ocean"}` |
| `design.colors` | `{"scheme":"Blue Green"}`, or your brand's: `{"name":"Acme","colors":{"accent1":"#0A66C2"}}` |
| `design.fonts` | `{"scheme":"Georgia"}`, or `{"heading":"Acme Sans","body":"Inter"}` |
| `design.watermark` | the words, `{"text","color","diagonal","faint"}`, or `none` |
| `design.page-color` | a color, or `none` |
| `design.page-borders` | a line and its width in points: `double:1.5`, or `none` |
| `references.toc` | nothing to insert one, `update`, `remove` |
| `references.footnote`, `references.endnote` | the note's text. At a note's number: its new text |
| `references.caption` | `{"label":"Figure","text":"Sales by quarter"}` |
| `tabledesign.style` | a style's id: `GridTable4-Accent1`, or `none` |
| `tabledesign.shading` | a color, or `none` |
| `tabledesign.borders` | sides, line, width and color: `outside:single:1.5:#0A66C2` |
| `tablelayout.split` | columns x rows: `2x1` |
| `tablelayout.align` | `top`, `middle` or `bottom`, then `left`, `center` or `right`: `middle-center` |
| `tablelayout.height`, `tablelayout.width` | inches |
| `tablelayout.autofit` | `contents`, `window` |
| `tablelayout.sort` | `asc`, `desc` |
| `picture.wrap` | `inline`, `square`, `tight`, `top-bottom`, `behind`, `front` |
| `picture.position` | `left`, `center`, `right` |
| `format.height`, `format.width` | inches; the other side follows |
| `picture.crop` | percent cut off each side: `{"left":10,"top":0,"right":10,"bottom":0}`; with `"keepBox":true` the image moves behind its frame. Nothing: handles on the page |
| `picture.crop-aspect` | a shape: `16:9`, `1:1` |
| `format.rotation` | degrees clockwise: `45` |
| `format.alt-text` | the description |

These take no argument: `home.bold`, `home.italic`, `home.bullets`, `home.numbering`, `home.clear-format`, `insert.blank-page`,
`tablelayout.merge`, `tablelayout.row-above`, `tablelayout.row-below`, `tablelayout.col-left`, `tablelayout.col-right`,
`tablelayout.delete-row`, `tablelayout.delete-column`, `tablelayout.delete-table`, `tablelayout.split-table`, `tablelayout.to-text`,
`tablelayout.repeat-header`, `tabledesign.header-row`, `tabledesign.total-row`, `tabledesign.banded-rows`,
`tabledesign.first-column`, `tabledesign.last-column`, `tabledesign.banded-columns`, `picture.delete`, `picture.reset`,
`arrange.rotate-right`, `arrange.rotate-left`, `arrange.flip-horizontal`, `arrange.flip-vertical`.

## Your own multilevel list

```js
const list = {
  headings: false, // true numbers Heading 1, 2, 3 ... instead of the selected paragraphs
  levels: [
    { format: "upperLetter", text: "Part %1", indent: 0.5, hanging: 0.5 }, // inches
    { format: "decimal", text: "%1.%2", start: 1 }, // A.1, A.2
  ],
};
await word.shellAction("cmd", `home.multilevel=${JSON.stringify(list)}`);
```

`%1` is the number of the first level, `%2` of the second. The formats are Word's: `decimal`, `decimalZero`, `upperLetter`,
`lowerLetter`, `upperRoman`, `lowerRoman`, `ordinal`, `cardinalText`, `bullet`, `none`. Levels you leave out look like the last one.

## Typing in a header or footer

A double-click at the top or bottom of a page opens its header or footer, and Esc closes it. To do the same from your own button:

```js
await word.shellAction("docx-story", "-:header"); // the header of the page on screen; "2:footer" is the footer of page 2
await word.shellAction("docx-story", "");         // back to the text
```

While one is open, the commands above act in it. `nitro-story-context` on the element tells which is open: `event.detail.part` is
the header's file part, or null when it closes.
