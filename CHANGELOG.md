<!-- SPDX-License-Identifier: MIT -->
# Changelog

## Unreleased

- Merging two edited copies of a Word document: paragraphs and tables moved on one side go to their new place with what the other side typed in them. Changed lists, styles, document settings and theme colors merge setting by setting; they were only listed as not merged.
- Merging two edited copies of a deck: changed, new and deleted layouts, slide masters and themes merge; a shape moved on one side keeps the text typed on the other; shape order, backgrounds, transitions, animations, slide size, sections, speaker notes on new slides, comments and charts are carried. A deck that PowerPoint saved again no longer looks changed all over.
- PowerPoint: a Format Shape pane (Shape Format or Picture Format > Format Pane, and Format Shape on the right-click menu) sets the exact size and position of the selected shapes, from the slide's corner or its center, with rotation, fill, line, shadow, text box, picture and alt text settings. Lengths take in, cm, mm or pt, the arrow keys step a value, and each change is one undo step for all the selected shapes.
- PowerPoint: AutoCorrect as you type: the first letter of a sentence, TWo INitial capitals, days, curly quotes, fractions, dashes, (c) and common slips, and `* ` or `1. ` starts a list. Ctrl+Z right after a correction takes it back and keeps what you typed. Review > AutoCorrect Options turns each one off, and `autocorrect="off"` on the element all of them.
- PowerPoint: text typed in an empty box keeps the size, bold, italic, color and font the box holds, on the slide and in the saved file; it fell back to the default look. The ribbon shows that format while the box is still empty.
- PowerPoint: a size, color, Bold or Italic picked for an empty box shows in the ribbon, turns off again, stays shown once you type, and is saved even with nothing typed. A box you empty keeps its format in the saved file.
- PowerPoint: a list started in a text box has PowerPoint's space between the bullet and the text, one level in too; the bullet touched the text.
- PowerPoint: the first right-click on a text box just drawn opens the shape menu; it opened the slide's menu and dropped the selection.
- Word: cells selected in a table copy as a table, with its borders, shading, widths and merged cells, in the document and to other programs. Only their text was copied.
- Word: Home > ¶ (Ctrl+Shift+8) shows the formatting marks: spaces, tabs, line and page breaks, paragraph and section ends, and hidden text. They are drawn over the page, so copying, Find and printing leave them out. Their color is the CSS variable `--marks`.
- Word: Insert > Drop Cap sets the first letter of a paragraph over its first lines or in the margin, with a choice of lines and distance. Drop caps that came in a file are drawn that way too; they were a line of their own.
- Word: text goes around a picture whose wrapping is Square or Tight, and starts under one that is Top and Bottom; it ran under the picture.
- Word: Home > Multilevel List has a gallery: 1, 1.1, 1.1.1 and three other lists, and four that number the headings of the whole document, those typed later too. Tab and Shift+Tab move an item to another level, and your own lists can be put in from code. Each level is saved with its own look; every level used to be saved with the look of the first.
- Word: pictures can be cropped and turned. Crop puts handles on the picture, or cuts it to a shape such as 16:9; a handle above the picture turns it by hand, and Picture Format has Rotate, Flip, an angle box and Reset Picture. Pictures that came cropped, turned or mirrored in a file are drawn that way; they used to show whole and upright. The arrows of the picture size boxes work.
- Word: headers and footers are typed right on the page. A double-click at the top or bottom of a page (or Insert > Header > Edit Header) opens one with a cursor, everything Home and Insert offer works in it, and Esc goes back to the text. A Header & Footer tab has page numbers and dates at the cursor, pictures, Different First Page, Different Odd & Even Pages and the distance from the edge of the page. A key takes about a millisecond, in a long document too.
- Word: headers and footers are drawn by the same layout as the text: tables, tabs, pictures, borders and lists in them look as they do in Word, and a tall header pushes the text down.
- Word: Ctrl+A and Home > Select > Select All select the whole document, or the header or footer that is open; the key did nothing. Delete over a selection takes the tables and pictures in it (it did nothing when there was a table), and a selection of cells is emptied.
- Word: tab stops that belong to a style are used, so the left, middle and right parts of a header made in Word stand where Word puts them. The cursor at the start of a list item stands at its text and not at its number.
- Word: the cursor stands where the letters go in a paragraph with tabs or line breaks, and a click there types where you clicked; each tab or break before it put it one letter off. A selection covers the tabs in it, and its text has them.
- Word: Shift+Enter starts a new line in the same paragraph; it started a new paragraph.
- Word: with the formatting marks showing, the first letter typed in a new header keeps the cursor in the header; it went to the text and Tab did nothing.
- Word: the formatting marks show the arrow of a tab; it was cut off to nothing.
- Word: a click made while the page finishes loading keeps the cursor where it was made; it could jump to the title.
- The ribbon is closer to Office in all three apps: large buttons name themselves on two lines with a small arrow, icons are drawn with a thinner line, a group that does not fit becomes one large button with its picture and name, Word's styles sit in one framed gallery, and picking a tab no longer pushes the others aside. In a narrow window the tabs scroll sideways instead of going under the collapse button, and the file name gives way to the buttons beside it.
- Word: a right-click on the page (or Shift+F10) opens a menu: Cut, Copy, Paste, Paragraph, Link and New Comment, the row and column commands in a table, and Change Picture, Crop, Alt Text and Delete on a picture. Outside a misspelled word the browser's own menu came up. Rows you register with `registerContextItem` join it.
- Right-click menus show the ribbon's icons, with every label in one column.
- Dialogs move by their title and have a close mark. Their boxes, lists and check boxes follow the theme; a dark theme showed white ones.
- PowerPoint: a selected shape no longer puts a second frame around the whole slide; the frame shows when the slide itself has the keyboard.
- Theming: new tokens `icon`, `icon-accent` and `icon-stroke` for the icons of the ribbon, toolbar and menus, and `scheme` (`light` or `dark`) for what the browser draws itself, such as check boxes and scrollbars.
- Spelling: the built-in dictionary takes 520 KB in place of 1,158 KB in the package, and half the download. A word list of your own (`spellDictionaryUrl`) stays one word per line.

## 0.7.0 — 2026-12-30

Everything merged since `v0.6.0` (13 commits). No breaking API changes. Packages versioned 0.7.0
together: `nitro-xml`, `@nitro-xml/react`, `@nitro-xml/node`, `@nitro-xml/vue`,
`@nitro-xml/angular`, `@nitro-xml/svelte`, and `nitro-xml` on PyPI (not yet published there).
`@nitro-xml/server` stays in the publish manifest with no package in the tree yet.

- **Office-like editing** (#1481): letters run entries in ribbon and right-click menus, and Esc
  returns to the document. Excel shows the moving border on copied cells and pastes them with
  Enter, moves a whole screen with Page Up/Down, edits a cell in the cell's own look and zoom,
  and takes Undo and Redo to the cells they change; formulas Excel would refuse are sent back
  with the reason, and titles spill past frozen columns (#1475, #1476). PowerPoint gets Tab in
  new bullets, Ctrl+Enter to the next placeholder, Up/Down between table cells, the caret in
  inserted rows and columns (#1479), and new shapes in Office's shape style. "Shrink text on
  overflow" fits PowerPoint text to its box (#1478), and Calibri text breaks where Office breaks
  it on a device without Calibri (#1480). Charts from files draw bubble charts, keep room for
  the legend and stop labels colliding. `mode="full"` shows the whole Office frame (title bar,
  File, tabbed ribbon, panes, status bar) inside the element's own box, in the plain elements
  and the React, Vue, Angular and Svelte wrappers (#603).
- **Word ribbon** (#1492, #1493, #1494): Home acts on the selected text and keeps it selected,
  with theme color palettes, Format Painter, Clear All Formatting, Change Case, underline, bullet
  and number styles, line spacing and borders, and Layout menus for margins, orientation, paper
  size and columns. Insert adds pictures, tables, links, headers, footers, page numbers, blank
  pages, comments and dates; Design adds themes, theme colors and fonts, watermarks, page color
  and page borders; References adds a table of contents, footnotes, endnotes and captions. New
  Table Design, Table Layout and Picture Format tabs, and copy and paste that keep fonts, colors,
  links, styles and lists, including from web pages and Excel. Paragraph spacing, theme colors
  and new tables match Word, and a window between 720 and 900 px wide folds the ribbon one group
  at a time.
- **Excel** (#1485, #1487, #1490, #1491): keys pressed right after a Name Box go-to, a pick from
  its list or the Go To dialog reach the new cell (#1482); an arrow key enters what was typed and
  goes to the next cell; a duplicated sheet has tables, charts, pictures and names of its own,
  and a chart on a duplicated sheet redraws when its cells change (#1466). Also from the v0.6.0
  window, missed in the 0.6.0 notes: the grid font is measured again when a web face loads after
  the workbook opens (#1317, #1304).
- **PowerPoint** (#1483, #1484, #1489): equations on slides show in the browser, including
  equations made in PowerPoint (#1477); 4:3 thumbnails show the whole slide; space before a
  paragraph sits above it, so bullets are evenly spaced; spelling underlines move with their
  words; every preset shape has the outline PowerPoint gives it, freeform drawings show their
  own outline, and flipped shapes are drawn flipped.
- **Bug sweeps** (#1486, #1488): Word typing, Find and Replace, headings, tracked changes and
  content controls in tables; PowerPoint table cells, Format Painter, connectors and SmartArt
  lines; Excel conditional formatting, validation, sheet renames and saves, including a cell
  still being typed (#572); charts in Word, Excel and PowerPoint, including logarithmic and date
  axes; damaged files that failed to open now open (#882). Fixes found by hand on the demo:
  overlapping words (#1045), Format Painter on cells, Enter scrolling, and the Shapes gallery.

### Details

- Word, Excel and PowerPoint: in a window between 720 and 900 px wide the ribbon folds one group at a time and keeps Bold and its neighbors on the bar; every group used to become a menu. Word's Styles gallery narrows before it folds.
- Word: Insert > Table uses Word's Table Grid style, so rows are one line tall.
- Word: the space before a heading or any paragraph is drawn above it, not under it; between two paragraphs stands the larger of the two spaces, as in Word; and list items whose style says "don't add space" stay close together.
- Word: a header or page number put in after a watermark keeps the watermark, and a double page border shows two lines.
- Word: Design > Colors and Themes recolor the headings, borders and shading that take their color from the theme, on the page and in the file; only the theme itself changed.
- Word: undoing a paste puts the cursor back where it went in and scrolls there; it stayed a page away, with the cursor in the first paragraph.
- Word: a ribbon button that cannot do what it says (Update Table with no table of contents, Accept with no change) tells why in a message box; it did nothing visible.
- The engine is about 1 MB smaller before compression: sorts and undo steps share one compiled copy instead of one per use.
- Word: copy and paste keep fonts, colors, links, styles and lists, inside a document and from web pages, mail and Word; it was always plain text. Copied text also goes to other programs with its look. Home > Paste works (it did nothing), with Keep Source Formatting and Keep Text Only (Ctrl+Shift+V) under it, and it pastes pictures. Cells copied in Excel, Google Sheets or a web page come in as a table.
- Word: the embedded toolbar keeps bold, italic, underline, color, styles, lists and alignment on the bar and shows which are on; they were all in the More menu at any width. The More menu has two columns, headings and scrolls. Font color, Highlight and Shading (and Fill and Outline in PowerPoint) open the color menu there too; they applied one fixed color.
- Word: Home > Styles shows whole rows, and a ticked menu entry lines up with the others.
- Word: a References tab. Table of Contents lists the headings with dots and page numbers, and Update Table reads them again; footnotes and endnotes are typed in a dialog, which also changes the one at the cursor; captions number themselves. All are real Word fields.
- Word: a Design tab: themes, theme colors and fonts, watermarks, page color and page borders. Page color and page borders that came with a file now show too.
- Word: Accept and Reject are one split button each, like PowerPoint's.
- Word: pictures can be picked, resized with handles, dragged and deleted, with a Picture Format tab: change picture, alt text, text wrapping, alignment and size. Works on pictures that came with the file.
- Word: a Table Design tab, and a Table Layout tab with the rest of Word's commands. Design has the style options, a gallery of 40 table styles in the document's colors, cell shading and borders. Layout merges and splits cells, splits the table, sets row heights and column widths, distributes and autofits them, aligns text nine ways, sets cell margins and the table's position, sorts, repeats header rows and turns a table into text. All of it works on the selected cells.
- Word: rows and columns can be added and deleted in tables with merged cells. The merged cell grows or shrinks; it used to be refused.
- Word: a table style's text now shows as Word shows it (bold and white headers, no space after paragraphs), and its bands start below the header row.
- Word: Insert > Pictures puts in the file you pick (PNG, JPEG, GIF, BMP or SVG), at its own size or fitted to the column; it used to insert a placeholder dot. An image can also be pasted.
- Word: Insert > Table has the rows and columns grid. The table fills the text column, has lines, and takes the cursor.
- Word: links. Insert > Link or Ctrl+K links the selected text, changes the link at the cursor or types a new one; Remove Link takes it away.
- Word: headers, footers and page numbers. Insert > Header and Footer edit the text at the left, center and right, with page number, page count and date; Page Number puts the number at the top or bottom of the page.
- Word: Insert has Blank Page, Comment and Date & Time. A page break goes where the cursor is, and Ctrl+Enter makes one.
- Word: Layout has Breaks (page, column and four kinds of section break), Custom Margins, More Paper Sizes, and boxes for indents and for the space before and after a paragraph.
- Word: every Home button works on the selected text and keeps it selected. Effects, borders, shading, spacing, indents and lists used to change the caret's paragraph and drop the selection. With nothing selected, a character button takes the word at the caret or waits for the text you type next, as in Word.
- Word: Font Color, Text Highlight Color and Shading have palettes with the document's theme colors. A theme color is saved as one, so it follows the theme.
- Word: Home has Format Painter, Clear All Formatting, Change Case, seven kinds of underline, bullet and number styles, a line spacing menu with a Paragraph dialog, No / All / Outside / Inside Borders, and a menu of every quick style. Ctrl+Alt+1, 2 and 3 set headings, Ctrl+Alt+C and Ctrl+Alt+V copy a format, Ctrl+Space clears it, Ctrl+Shift+> and Ctrl+Shift+< size the text.
- Word: the ribbon shows the font, size, color, style, alignment and list of the text at the caret inside table cells too, and what a style gives counts (a bold heading lights Bold).
- Word: Layout has menus for margins, orientation, paper size and columns that show what the page has now. They change the caret's section only.
- Word: borders added from the ribbon are half a point wide, as in Word; they were 1.5 points.
- Word: a number list started away from another list starts at 1.
- Word: Find and Replace. Ctrl+H or Home > Replace opens it; it covers the text and the tables, keeps the look of the words it replaces, is one undo step, and marks the change when Track Changes is on. (#1457).
- Word: Enter, joining paragraphs, undo, typing beside a picture, and typing in a paragraph you just commented no longer redraw the whole document. (#1456).
- Word: paragraphs with bookmarks, links or footnote marks take typing like any other paragraph, also in very large files (#1456, #1459).
- Word: text typed or kept beside a tracked change is saved with its own formatting instead of the formatting at the start of the paragraph (#1461).
- Word: text in form fields and other content controls inside tables shows, can be edited and is saved (#1390).
- Word: Esc in a search box gives the keyboard back to the document, and Ctrl+S saves from the search boxes and the Replace dialog (#1046).
- Word: End on a wrapped line shows the caret at the end of that line, not at the start of the next, and Home, End, Up and Down pressed right after typing go where they should (#1044).
- Word: Shift with Home, End, Up or Down selects to there, with Ctrl to the start or end of the document; before, those keys selected nothing (#725).
- Word: text typed fast over a selection made just before keeps every letter; each one could replace the one before it.
- Word: words typed fast no longer paint over each other (#1045).
- Word: Enter at the end of a heading or title starts body text (the style the document names as next), not another heading (#726).
- Word: Home > Font has a size box that shows the size of the text and takes any size from 1 to 1638; the button there only ever set 18 pt. Sizes, Grow Font and Shrink Font change the selected text only (#544).
- Excel: Enter and Tab scroll to the next cell when it is off the screen, and typing goes back to the cell it goes into; a column of values typed past the bottom of the screen went on out of sight.
- Excel: text typed in the search box of a filter menu stays in the menu. It was also typed into the column's header cell and replaced it, and Tab in the menu moved the active cell.
- Excel: a duplicated sheet works on its own. Its formulas name its own tables (they named the table of the original, and showed #VALUE!), and its charts, pictures, shapes, print titles and sheet names come along and are saved. A chart on the copy reads the copy's cells, and moving or deleting it leaves the original alone.
- Excel: a chart that came with the file keeps following its cells after its sheet is renamed.
- Excel: a chart on a sheet with a parenthesis in its name, such as every duplicated sheet ("Sheet1 (2)"), redraws when its cells change; it stayed on the values it was saved with.
- Excel: `save()`, `saveAs()` and Ctrl+S include a cell that is still being typed. Its editor stays open, so a page that saves on a timer does not interrupt anyone (#572).
- React, Vue, Angular and Svelte: `element` is typed as the viewer element, so `dirty`, `readonly` or `goTo` need no cast, and the docs say when `onChange` fires (#603).
- Word: Next and Previous Change select the exact text of a change in a numbered paragraph.
- PowerPoint: every preset shape has the outline PowerPoint gives it. About a hundred of the 187 were approximations: the cloud, the moon, the block arc, curved and circular arrows, braces, ribbons, callouts and the action buttons with their pictures. Cylinders and rectangles with snipped or partly rounded corners are no longer drawn as rounded boxes, and cubes, ribbons and buttons have their lighter and darker faces.
- PowerPoint: freeform drawings (logos, icons, maps, edited shapes) show their own outline. They were painted as filled rectangles.
- PowerPoint: a flipped shape is drawn flipped, with its text still readable.
- PowerPoint: a shape that is no plain box shows its whole outline, its shadow, the leader line of a callout, and text that runs past its edge; all of these were cut off at the outline. Arcs and drawn curves show their arrowheads.
- PowerPoint: a shape filled with a picture keeps its text.
- PowerPoint: the lines between the boxes of an organization chart and other SmartArt are lines again, not boxes, and the arrows of a cycle have the size and place the file gives them.
- PowerPoint: the Shapes menu also has the seven snipped and rounded rectangles, the cylinder, the arc, and the brackets and braces.
- PowerPoint: rounded corners, block arrows and bent or curved connectors now follow the exact shape saved in the file instead of the default one (#1480, #1267).
- PowerPoint: bullets in a different font no longer push the lines of a text box or table cell apart, so dense slides take the height they take in PowerPoint (#1478).
- PowerPoint: Format Painter now also copies a table cell's fill, borders and margins, text outlines, picture bullets and theme effects such as shadows (#1471).
- PowerPoint: the Shapes gallery draws thin, readable shapes again (they had become thick blobs), and the SmartArt preview, the icon-set previews in Excel and the table style tiles lose the dark outlines around their letters and cells.
- Dialog buttons follow the theme, with the main one in the accent color, instead of the browser's own gray buttons.
- PowerPoint: Format Painter paints the table cell you click, all cells you drag over, or the whole table from its frame; a click in a cell was refused (#1471).
- PowerPoint: the Space Before and Space After buttons work on slides: one press adds 12 pt, the next takes it away (#1471).
- PowerPoint: table cells that hold line breaks or slide numbers can be formatted and typed in like any other cell, and Shift+Enter in a cell adds a line break (#1269).
- PowerPoint: with a whole table or several cells selected, Bold, font, size, colour, alignment and bullets apply to every one of them, as one undo step (#1269).
- PowerPoint: a row added with Tab or Insert Below keeps the text formatting of the row above, and an emptied cell keeps its formatting for the text typed next (#1269).
- PowerPoint: the font boxes show the real font and size of an empty table cell (a new row, or a cell just emptied), and Increase and Decrease Font Size step from it (#1269).
- PowerPoint: Bold, Italic, Underline and similar buttons show as pressed for the text the caret is on in a table cell (#1269).
- PowerPoint: clicking an empty line (an empty paragraph, or the line after a line break) puts the caret on that line, and the caret is drawn there instead of on the line below or above (#1113).
- PowerPoint: clicking an empty part of a text box places the caret in that box even when text in the box next to it is closer (#1113).
- PowerPoint: an empty paragraph in a table cell now shows as an empty line, so Enter in a cell moves the caret down and the row grows (#1113, #1269).
- PowerPoint: a line or arrow you insert is saved as a real connector with PowerPoint's own name ("Straight Connector 3"), so its ends can be attached to shapes in PowerPoint (#1267).
- PowerPoint: dragging over part of a merged table cell selects all of it, so Merge Cells, fills and formats act on what you see selected (#1211).
- Excel: deleting a sheet that cells with conditional formatting were cut or copied from now works at once, and the rules stay with the moved cells in the saved file (#1257). Deleting the sheet they went to no longer brings the old rules back.
- Excel: inserting or deleting rows and columns now moves conditional formatting on screen too (it used to stay on the old rows until you reopened the file), and the formulas in conditional formats and validation follow.
- Excel: renaming a sheet now updates drop-down lists, conditional formats and links that point at it. Deleting one turns those references into #REF!, as in Excel, instead of saving a file Excel has to repair.
- Excel: Duplicate Sheet keeps the copy's conditional formatting, validation, links and ignored errors in the saved file.
- Excel: cut and paste to another sheet no longer refuses cells that a chart made in the session reads, cells with solid data bars or lists from another sheet, links to a place on the same sheet, or sheets whose rules you edited or renamed (#1203). Manage Rules works on a sheet right after cells were moved onto it.
- Excel: a drop-down list whose items are on another sheet can now be edited when it comes from an older file, and copied.
- Excel: deleting the last sheet, adding a new one and undoing both brings the deleted sheet back with its charts and rules.
- Excel: a row AutoFit in the first seconds, before a web font has loaded, now takes the height its text needs once the font arrives. Nothing is marked as changed or saved (#1316).
- Word draws charts the way Excel and PowerPoint do here: combined column and line charts with their second axis, data labels, axis titles, bounds and number formats, bubble charts, scatter charts with lines (#1106, #1107, #1108, #1109, #1111).
- Charts in all three apps: logarithmic axes, display units (thousands, millions), reversed axes, axes that cross at the far side, labels at the high side, minor gridlines, category gridlines, and lines that reach the plot's edges (#1108).
- Charts: a date axis leaves room for days without a point and names dates at a sensible pace; dates, times and percents used as categories keep their format in radar charts and pie legends too (#1106).
- Charts: line dash, width, curves, all marker shapes, sizes and colours, and points without a marker; a pie's starting angle and pulled-out slices, a doughnut's hole size, and doughnuts with several rings in Excel's order (#1111).
- Excel: a cell told to Ignore Error stays ignored when rows or columns are inserted or deleted, or when it is cut and pasted; before, the green triangle came back on it and vanished from the cell that took its place (#1262).
- A damaged chart (a huge or negative point count or index) no longer takes the viewer down with it, and a chart of very small numbers (such as 6.6e-34) opens instead of hanging the file (#882).
- Damaged files that failed to open now do: a Word table with cells spanning more columns than its grid or with unreadable widths, and an Excel sheet with a row or column 0 or a row height in the billions (#882).
- **The full Office ribbon in your page** (#603): `mode="full"` on `<nitro-xlsx>`, `<nitro-docx>`, `<nitro-pptx>` and in
  the React, Vue, Angular and Svelte wrappers now shows the whole frame (title bar, File, tabbed ribbon, panes, status
  bar) with no second call, inside the element's own box. It replaces the plain grey toolbar that mode had;
  `toolbar="plain"` (also a wrapper prop) keeps that one. An element with no `mode`, `embedded` and `view` are as before,
  and so are hosts that call `mountOffice` themselves.
- **Excel and PowerPoint editing** (#1481): letters run entries in ribbon and right-click menus and Esc returns to the
  document. Excel: moving border on copied cells and Enter to paste them, whole-screen Page Up/Down, a cell editor that
  keeps the cell's look and zoom, Undo and Redo that go to the cells they change, formulas Excel would refuse sent back
  with the reason, titles that spill past frozen columns. PowerPoint: Tab in new bullets, Ctrl+Enter to the next
  placeholder, Up/Down between table cells, the caret in inserted rows and columns, typing format kept across line
  breaks, typing right after New Slide, and new shapes in Office's shape style.
- **Charts from PowerPoint and Excel files**: bubble charts are drawn; a legend keeps its own space and lists every
  entry; category labels wrap, turn or thin out instead of being cut; data labels move off each other; titles and
  labels take the text size the file sets, and a chart with one named series gets its automatic title.
- **PowerPoint text fits its box**: "Shrink text on overflow" makes the text smaller, and larger again, while it is typed,
  resized or formatted, in PowerPoint's own steps, and saves the scale (#1478). On a device with no Calibri and no web
  fonts, Calibri text is drawn at Calibri's width, so lines and labels break where Office breaks them (#1480).
- **Equations made in PowerPoint** in the last paragraph of a text box are drawn, at their own size and place (#1477).
- **Equations on slides show again in the browser**: their markup was read as SVG, which no browser draws.
- **4:3 decks**: slide thumbnails and the layout gallery take the slide's own shape instead of cutting off its bottom.
- **Typing right after Enter in Excel's Name Box**, a pick from its list or the Go To dialog goes to the new cell, however long the
  engine takes to get there (#1482). A box clicked right after OK in an Excel message keeps what is typed into it.
- **Arrow keys enter what you typed** in an Excel cell and go to the next cell, as Enter and Tab do. After F2 they move the
  caret, and in a formula that expects a cell they point at one, as before.
- **Spelling underlines** in Word and PowerPoint move with their word while you type and scroll.
- **Space between paragraphs on slides** is above the paragraph that asks for it, so bullets are evenly spaced; a
  percentage set on the paragraph itself is honored (`a:spcBef`, `a:spcAft`).
- `nitro-xml` in Excel: the shell op `validation-pending` can now answer with `"formula": true` for a formula that was
  not entered; no `nitro-validation` event is sent for it.

## 0.6.0 — 2026-12-23

Everything merged since `v0.5.0` (54 commits). No breaking API changes. Packages versioned 0.6.0
together: `nitro-xml`, `@nitro-xml/react`, `@nitro-xml/node`, `@nitro-xml/vue`,
`@nitro-xml/angular`, `@nitro-xml/svelte`, and `nitro-xml` on PyPI (not yet published there).
`@nitro-xml/server` stays in the publish manifest with no package in the tree yet.

- **Agent kit and host integration** (#1342): `nitro-xml/agent` wraps a viewer element or engine
  handle with MCP-style tools for the edit commands, address resolution (`Data!C2`, ranges, sheet
  names, Word block ids) and a preview that runs a plan on a scratch copy. Also an MCP server,
  brand themes, fonts by name, document-matched chrome and `::part()` styling.
- **Merge**: Word comments and lists, and PowerPoint decks (#1396); Word footnotes, endnotes,
  headers and footers (#1420).
- **Excel**: all 60 built-in table styles drawn from their ECMA-376 definitions (#1346); What-If
  data tables calculate, stay through edits and save back (#1453); PivotTables and slicers, plus
  Remove Duplicates, Text to Columns, Subtotal, Goal Seek, Group, Protect Sheet, sparklines,
  Flash Fill and Evaluate Formula (#1468); everyday editing fixes from the top 50 test (#1467,
  #1470).
- **PowerPoint**: Cut, Copy and Paste whole slides on the slide rail (#1435); everyday editing
  controls including text boxes, pictures, bullets, Paragraph, Table Design, Header & Footer,
  Background, Change Shape, Transitions and sections (#1437); Design > Slide Size (#1438) and
  Design > Variants for Colors and Fonts (#1439); Animations tab and Animation Pane (#1440,
  #1446); sections, comments, charts, icons, media, WordArt, shape styles, links and the
  Selection Pane (#1444); Header & Footer > Apply to All updates the slide masters (#1447);
  Format Painter carries spacing, bullets, underline style, kerning and scheme colours (#1472);
  groups keep their content (#1470). Undo and Redo history dropdowns for Excel and PowerPoint (#1311).
- **Word and equations**: text inside smart tags and inline content controls (#1393); paragraphs
  inside block-level content controls shown and saved (#1406); edits to paragraphs with simple
  fields or spelling marks saved in tracked changes (#1389); one equation engine for typed math
  and Office Math, Insert > Equation in PowerPoint and Word, and Insert > SmartArt (#1464, #1465).
- **Other fixes**: horizontal bar charts put the first category at the bottom, as Office does
  (#1394); theme entries in the PowerPoint Font list store `+mj-lt` / `+mn-lt` (#1402); text body
  insets sit inside the shape (#1379); the caret is drawn only while the document has focus
  (#1408); the empty line after a trailing line break is drawn at rest (#1407).

## 0.5.0 — 2026-12-14

Everything merged since `v0.4.0` (172 commits). No breaking API changes. Packages versioned 0.5.0
together: `nitro-xml`, `@nitro-xml/react`, `@nitro-xml/node`, `@nitro-xml/vue`,
`@nitro-xml/angular`, `@nitro-xml/svelte`, and `nitro-xml` on PyPI (not yet published there).
`@nitro-xml/server` stays in the publish manifest with no package in the tree yet.

- **Co-editing with shared storage** (#698, `docs/co-editing.md`): Excel three-way merge
  (`mergeXlsx`, `nitro_xml.merge_xlsx`) covering cells, added sheets, defined names and
  validations; a version tag with `saveVersion` and `mergeRemote`; the `nitro-conflict` event;
  Word paragraph ids that survive a save, `applyEdit` by paragraph id, and `getEditList` /
  host edits so an app, an agent and a colleague can work on the same file.
- **Speed**: docx incremental relayout and per-page paint on the edit path (#1052) and runs,
  paragraphs and rows moved into the model instead of deep-copied (#1362); pptx rebuilds only the
  slides an edit changed (#1019), folds piled-up keystrokes (#1014) and reads each layout, master
  and shared picture once (#1354); xlsx incremental cell-edit commit on large workbooks (#1055)
  and shared strings read without a DOM (#1364); OPC skips the second XML pass on well-formed
  parts (#1345); the unsaved flag reads the undo position instead of serialising (#1070).
- **Opens more files**: repair on open (open what can be read, say what could not, save a valid
  file, #1029); Strict Open XML read as Transitional (#1363); xlsx parts written with an `x:`
  prefix (#1368); part cap raised from 10,000 to 50,000 (#1361); PivotTables shown read-only
  (#1054); chart sheets render as their chart (#1117).
- **PDF export**: print-accurate PDF and headless `toPdf` in `@nitro-xml/node` (#1035).
- **Excel**: Format Cells (Ctrl+1) with Number, Alignment, Font, Fill, Border, Protection and
  Special tabs; Name Box, named ranges, Go To and Go To Special; formula entry as Excel does it
  (range colours, point mode, F4 reference cycling, Formulas tab, Insert Function); cut and paste
  moves cells and the references to them; fill handle series, Auto Fill Options and Fill >
  Series; Format as Table (Ctrl+T, gallery, header filter menus, Convert to Range); notes you can
  add, edit, delete and save; Page Layout tab with print titles; Data Validation editor; error
  checking smart tag; Excel's Conditional Formatting menu; Paste Options and copy that keeps
  formatting; charts with data labels, stacked and percent-stacked bars, axis options, values
  drawn from cells when the cache is missing, following edited cells, plus chart handles and
  nudging.
- **PowerPoint**: tables behave like PowerPoint tables (cell editing, Merge and Split Cells,
  bullets in cells, Table Layout tab); Insert Picture (picker, paste, drop); lines and arrows with
  arrowheads; Shapes gallery and a font list with theme faces and previews; New Slide and Layout
  galleries from the deck's own layouts; colour pickers for font, fill and outline; multi-shape
  styling, Rotate/Flip, snapping, Ctrl+drag copy and a contextual Shape Format tab; text
  highlight, character spacing and Change Case; caret moves by visual line and by word.
- **Word**: Track Changes saved as `w:trackRevisions`; a paragraph style applies to every
  selected paragraph (#928); fields, symbols, note references and hyperlinks kept when an edited
  paragraph is saved (#1378); Home and End land where Word puts them on wrapped lines (#1044); an
  edit the writer cannot save is taken back so later edits still work (#1343).
- **Ribbon**: Alt KeyTips on the Excel and PowerPoint ribbons; PowerPoint uses the Office look by
  default; Excel Home fits laptop widths; pressed state for alignment, sub/superscript and lists.
- **Host API and wrappers**: Extension API wrappers and examples for React, Vue, Svelte and
  Angular (#1050); `contextmenu="browser"` keeps the browser's own right-click menu (#1350);
  `applyStyle` accepts `{ bold: true }` style patches as documented (#1353); real type signatures
  for the loader's public exports (#1334); loader failures are reported instead of swallowed
  (#1128, #1130, #1166).
- **Quality gates** (CI only): headless size-tier scoreboard race, axe node-count ratchet, save
  latency in the WASM-vs-TS perf comparison, sharded and visibly retried selection-parity stages.

## 0.4.0 — 2026-12-07

**0.3.0 was tagged (Dec 3, `v0.3.0`) but never published to npm, crates.io or PyPI, and has no
GitHub Release. 0.4.0 is the first release that carries the changes below and the 0.3.0 notes
that follow them; there is no 0.3.0 package to upgrade from. The last published version is 0.2.0.**

Added since the `v0.3.0` tag (merged PR titles, grouped):

- **View mode** for embedding: a calm, read-first viewer with find, outline and a theming
  playground; `mode="view"`, `viewActions`, `fileName` and `onRequestEdit` on the React and Vue
  wrappers; docx fit-width and fit-page zoom; a landing-page hero that uses it (#935 series).
- **Excel**: conditional formatting Rules Manager; Sort & Filter (Data tab sort, Custom Sort,
  AutoFilter); data-validation dropdowns and enforcement; edit existing charts and Insert > Chart
  (column, bar, line, pie); Freeze Panes, Top Row and First Column; AutoSum and Alt+=; fill and
  font colour, borders and Merge & Center; sheet tab add, rename, reorder, colour and hide;
  header drag-resize, hide and AutoFit; Format Painter; Find & Replace; cell right-click menu
  (Sort, Filter, Insert Chart); Show Formulas, gridline colour, saved zoom and headings option;
  Insert/Delete Cells that move conditional formats and data validations; undo of Delete Sheet
  restores charts and drawings; the formula bar is reserved from first paint.
- **Word**: paste is one engine command, not one key per character; comments (view, add, reply, resolve, delete in a pane); Review tab with tracked-change
  markup, Accept/Reject and a revision host API; editable tables (cell caret, navigation, edits);
  Styles gallery driven by the engine; word count and Word Count dialog; spelling squiggles,
  suggestions and a host hook; page-1-first open for long documents; edit view refreshes
  paragraph by paragraph instead of saving and reopening the package (#557).
- **PowerPoint**: Slide Show (F5 / Shift+F5, Slide Show ribbon tab, `startSlideShow` and
  `endSlideShow`, `nitro-slideshow`), now playing the file's transitions and build animations;
  Presenter View (popup with notes, next slide and timer, with an in-page fallback);
  speaker notes pane and notes writer; Insert > Shape preset gallery; live move, resize and rotate
  preview with marquee selection; PowerPoint selection and text-edit model; slide rail with live
  thumbnails, drag-reorder and keyboard navigation; true zoom percent and Fit to Window; Format
  Painter and Find & Replace; rotated text boxes paint rotated; save keeps run properties and
  stays anchored to the opened package.
- **Ribbon and chrome**: Office-style ribbon collapse (Ctrl+F1, tab double-click); ribbon toggles
  reflect the selection; Tab from a tab lands in the panel; right-click / Shift+F10 context menus
  for Excel and PowerPoint; design tokens v2, base motion and typography/icon consistency; empty,
  loading and error states in all three apps; dark-theme audit; focus rings and focus return.
- **Host API and wrappers**: `@nitro-xml/angular`, `@nitro-xml/svelte` (with a SvelteKit
  example) and `@nitro-xml/vue` adapters; vanilla web component packaging with global DOM types
  and an import-map example; `getContent()` and `getRange()` read the document as data; ribbon
  option, `execCommand` and the cancelable `nitro-command` event; highlights for cells (xlsx);
  React `onDirtyChange` / `isDirty`; load events, progress and `{signal}` abort; request hook for
  URL sources; Vue `onProgress` / `onLoad`; saveAs returns named OOXML Blobs; `@nitro-xml/node`
  save receiver with signed webhook; typed `applyEdit` command union; Slide Show in the wrapper
  contract; generated command-ID and shortcut reference.
- **Security and loading**: hostile-file threat model, zip audit, host limits and bounded recalc
  (part 1 of 3, #1020); loader moves input binding, wasm cache and download to lazy chunks.
- **Quality gates** (CI only, no runtime change): large-file benchmarks on every commit
  (300-page docx, 100k x 20 sheet, 50 sheets, 1M cells, 200 slides), selection-parity stage
  files, flake fixes, and heavy jobs skipped on docs-only PRs.

### 0.3.0 notes (tagged, never published; included in 0.4.0)

- **Extension API v1** (`docs/extension-api.md`): `registerCommand` (ribbon buttons and dropdowns with icon, tooltip, shortcut, enabled/pressed callbacks), `registerContextItem`, `registerPane`/`openPane`/`closePane`, `configureCommands` (hide or disable built-ins by id), `executeCommand`, `queryCommandState`, and the `nitro-selectionchange`, `nitro-commandexecuted` and `nitro-pane` events. Lazy chunk; no change to the eager loader size. Types in `loader/extension.d.ts`.

- **`nitro-edit`** event and React `onEdit`: debounced (350 ms) typed payload `{format, kind, target}` (xlsx sheet + range, docx paragraph range, pptx slide + shapeId); no values, silent on load/selection/`reload()` (#755).
- `nitro-edit` payload gains `cause` (`edit` | `undo` | `redo`, from keyboard shortcuts) and a per-element monotonic `seq` (#755).

- **New packages** (not yet published; every package shares the 0.4.0 version
  and passes the same dry-run gates, `scripts/ci/npm_pack_check.mjs` and
  `scripts/ci/pypi_build_dry_run.sh`): `@nitro-xml/node`, `@nitro-xml/server`,
  `@nitro-xml/vue`, `@nitro-xml/angular`, `@nitro-xml/svelte`, and the
  `nitro-xml` on PyPI wheel (`import nitro_xml`). `nitro-xml`,
  `@nitro-xml/react`, the Rust workspace crates and the Python wheel all move
  to 0.4.0 (#761). `@nitro-xml/server` is listed in the publish manifest but its package
  is not in the tree yet, so it is not part of 0.4.0.

- **Breaking:** `nitro-hyperlink` now bubbles and is `composed`, and its detail
  changes. Before (0.2.0): `{ target?: string, location?: string, open: boolean,
  tooltip?: string }`, with Nitro deciding whether to open a window. After:
  `{ href: string, text: string }`, with Nitro never navigating or opening a
  window (#573). Migration: read `event.detail.href` where you read `target`
  (an internal bookmark link arrives as `#<bookmark>`, formerly `location`),
  `event.detail.text` is the clicked text, and drop any use of `open` and
  `tooltip`; call `window.open` or route yourself in your listener. Listeners
  may now sit on an ancestor of the viewer instead of the element itself.

- Corrected the `initCore()` return type to `Promise<NitroCore>` matching its
  existing `{glue, exports, memory}` result.
- Stable `data-testid` selectors for host automation, guarded across all formats
  and full/embedded modes. Selector renames/removals require a breaking release (#574).
- Six self-generated MIT fixtures from Python/npm Office generators, real browser
  edit/save/reopen checks, and a strict-CSP host sample with request allowlisting (#570).
- **Real text-range selection in Word body and PowerPoint text boxes** (#561).
  `getSelection()` now returns `collapsed: false` with `text` and `start`/`end`
  offsets for drag, Shift+Arrow, double-click (word), and triple-click (paragraph)
  selections in `<nitro-docx>`. In `<nitro-pptx>`, dragging or using Shift+Arrow
  inside a text box fills `textRange: { text, start, end }` and sets `collapsed: false`.
  Typing or paste replaces the selection; Backspace/Delete removes it; Undo restores.
  Visible highlight overlay uses `Range.getClientRects()` with no simulated selection.
  The caret-only / clicked-shape-only restriction from v0.2.0 is lifted.

## 0.2.0 — 2026-11-20

- **docx repaint after edit**: typed text now appears in the rendered page of a
  multi-page Word document immediately after typing (#593). The root cause was
  `refresh_view` opening a fresh view on the edited bytes and then
  `flush_pending_body` re-loading from the original (pre-edit) handle bytes,
  wiping the edit from the view session. Fix: eagerly complete the deferred body
  parse inside `refresh_view` using the edited bytes so the deferred load never
  fires with the wrong bytes. Covered by a new Playwright e2e check that
  asserts the typed sentinel is visible in a rendered span.

- `getSelection()` payloads (Part of #561). XLSX returns the stored values of
  the selected range (numbers stay numbers, capped at 10,000 cells with
  `truncated`). PPTX returns the clicked shape's id, name and text. Reading the
  selection goes straight to the worker, so it never repaints or marks the
  document dirty. The host-API browser harness now runs
  `position_reload_readonly.py` on CI's bundled Chromium, and checks that a live
  readonly round trip keeps unsaved edits in the saved package (#565).
- Host API browser checks now require real focus, committed edits and exact
  selection payloads; missing events or selection data fail the run (#561, #562).
  Fixed the demo host's zero-height editing surface and malformed chat heading.
  At that point text ranges, XLSX values and PPTX shape fields were incomplete;
  XLSX values and PPTX shape fields are now filled (above), and text ranges
  remain open in #561. No runtime API change.

### Known limits (v0.2.0)

- In Word and PowerPoint, `getSelection()` returns the caret or the clicked shape
  only, with `collapsed: true` and no selected text range. Text-range selection
  is tracked in #561 (lifted in 0.4.0, which carries the 0.3.0 text-range selection).
- ~~In multi-page Word documents, typed text is saved but does not repaint~~ — fixed (#593).
- The host-API browser checks (`scripts/ci/host_api_e2e.sh`) do not run in CI yet;
  the `ci.yml` job is pending. For this release they were run once on the
  tagged commit and passed (see #575).

### Host API additions

- **`getSelection(): Promise<NitroSelection | null>`** on `<nitro-docx>`,
  `<nitro-xlsx>` and `<nitro-pptx>` (#561). Returns format-typed snapshot of the
  current selection (docx paragraph/run/offset, xlsx sheet+range+anchor+values,
  pptx slide/shape). Works in both read-only and edit mode.
- **`dirty: boolean`** getter and **`nitro-change`** event `{ detail: { dirty } }`
  (#562, Part of #548). Fires only when `dirty` flips — once on first user edit
  (`true`) and once after `save()` resets it (`false`). Never fires during load,
  scroll, zoom, selection, or navigation.
- **`save()` no-op guarantee** (#571): `save()` on an unedited document returns
  byte-identical content and fires no `nitro-change` or other host events.
- Types exported as `NitroSelection`, `NitroDocxSelection`, `NitroXlsxSelection`,
  `NitroPptxSelection` in `loader/index.d.ts`.
- Docs: `loader/README.md` and `packages/nitro-xml/README.md` both have a "Host
  API" section with signatures, event tables, and copy-paste examples.
- Add host position capture/navigation and open-at-position, in-place reload, and
  live readonly toggling with `nitro-mode` on DOCX/XLSX/PPTX elements.

## 0.1.0 — release candidate

- Browser viewing/editing of DOCX, XLSX and PPTX via Rust/WASM and the SSR-safe
  React `NitroViewer`; host-provided persistence via `save(): Promise<Uint8Array>`.
- Cell/format/sheet, paragraph/run/table and shape/slide edits, undo/redo,
  package size errors, opaque macro preservation and worker crash recovery.
- Bundler-recognizable worker URLs fix production Vite worker crashes.
- Published-file allowlists and tarball-only production Vite consumer checks;
  OOXML/LibreOffice validation and an Office hand-check pack generator.
- Known losses: accepted XLSX S / DOCX S–M first-open memory losses; separate
  DOCX L peak-memory regression (1.151×), still unattributed. UX and persisted
  edit coverage limits remain documented.

See [full release notes](docs/releases/0.1.0.md), including the actual React API,
limits, corpus evidence and [M1 measurements](docs/M1-REPORT.md). Publication
awaits Head of Product PASS; this entry does not claim that approval.
