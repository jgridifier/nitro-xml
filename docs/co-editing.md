# Co-editing a file in shared storage

A workbook, Word document or deck can be open in three places at once: in your app (a person
editing in nitro xml), in an agent working through `applyEdit`, and in Excel, Word or PowerPoint
for someone else in the company, all on the same OneDrive or SharePoint file. This page is the pattern for keeping all
three edits. Tracking issue: [#698](https://github.com/jgridifier/nitro-xml/issues/698).

## Who does what

| Your app | nitro xml |
|---|---|
| Signs in and calls Microsoft Graph (or any storage API) | Remembers the version tag (ETag) of the copy on screen |
| Sends the save with `If-Match`, reads the answer | Raises `nitro-conflict` when storage refuses a stale save |
| Tries again when the file is busy | Raises `nitro-locked` when storage refuses a save because the file is open in Office |
| Fetches the newer copy after a conflict | Merges the newer copy with the unsaved edits and lists what clashed |
| Retries, backs off, gives up | Keeps the merged edits unsaved until the next save |
| **Locks and checkouts**, if you want them | Nothing: nitro xml never locks or checks out a file |
| Webhooks or polling for "someone else saved" | `mergeRemote` when you hand it a newer copy |

nitro xml never makes a network call of its own during a save. Your app owns the call, so it owns
sign-in, tokens, retries, rate limits, locks and the rules of your storage.

### Why locks stay in your app

Locks are a policy about people and time (who may edit, for how long, what happens when a laptop
closes mid-edit), and every storage system does them differently: Graph has checkout and checkin,
SharePoint adds required checkout per library, other stores have leases. Only your app knows its
users and its storage, so nitro xml leaves locking entirely to you. If you want an agent to check out
a file before a large edit, do it in your app around the agent's `applyEdit` calls, and check it back
in after `saveVersion` resolves.

Without locks the loop below still keeps every edit: a refused save is merged, never overwritten.

## The loop: save, conflict, merge, retry

```js
const el = document.querySelector("nitro-xlsx");

// 1. Open with the version tag. loadUrl reads the ETag header itself; with Graph, pass the
//    driveItem's eTag.
const item = await graph(`/me/drive/items/${id}`);
const bytes = await graphBytes(`/me/drive/items/${id}/content`);
await el.loadBuffer(bytes, item.name, { versionTag: item.eTag });

// 2. Save through your own call, with the tag as a precondition.
async function put(bytes, { versionTag }) {
  const r = await fetch(`https://graph.microsoft.com/v1.0/me/drive/items/${id}/content`, {
    method: "PUT",
    headers: { Authorization: `Bearer ${await token()}`, ...(versionTag ? { "If-Match": versionTag } : {}) },
    body: bytes,
  });
  if (!r.ok) return r;                           // 412 means someone saved first
  return { versionTag: (await r.json()).eTag };  // Graph returns the new eTag in the body
}

async function save() {
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      return await el.saveVersion(put);
    } catch (e) {
      if (e.code === "save_locked") return saveLater(e.retryAfter);  // open in Office: see below
      if (e.code !== "save_conflict") throw e;
      // 3. Someone saved first: fetch their copy and merge it with ours.
      const newer = await graph(`/me/drive/items/${id}`);
      const theirs = await graphBytes(`/me/drive/items/${id}/content`);
      const report = await el.mergeRemote(theirs, { versionTag: newer.eTag });
      if (report.conflictCount) showConflicts(report.conflicts);
      // 4. Loop: the merged workbook is saved against their tag.
    }
  }
  throw new Error("The file keeps changing; try again later");
}
```

`saveVersion(put)` accepts a fetch `Response` or a plain object
`{ ok?, status?, versionTag?, conflict? }` from `put`, so it works with the Graph SDK or any other
client. A 409 or 412, or `conflict: true`, is a conflict. A 423, or `locked: true`, means the file is
busy. A client that throws instead (the Graph SDK throws an error with `statusCode`) is read the same way.

### When a colleague has the file open in Office

While someone has the file open in Word, Excel or PowerPoint, OneDrive and SharePoint can answer a
whole-file save with **423 Locked**, and Graph has no documented way to ask beforehand. Their copy is not newer, so
there is nothing to merge: the save has to wait. `saveVersion` fires `nitro-locked`, rejects with
`save_locked` and leaves every edit unsaved, so people keep working. Show that the save is waiting and
try again:

```js
let timer;
function saveLater(seconds) {
  clearTimeout(timer);
  timer = setTimeout(save, 1000 * (seconds ?? 30));   // seconds: storage's Retry-After, when it sent one
}
el.addEventListener("nitro-locked", () => showStatus("Waiting to save: the file is open in Office"));
el.addEventListener("nitro-save", () => showStatus("Saved"));
```

When the colleague saves and closes, the next try usually finds a newer copy, so it goes through the
conflict branch above: merge, then save. Reading the file while it is open may return an older version,
because Office writes its changes back on its own schedule.

## What the merge does

`mergeRemote` (and the stateless `mergeXlsx(base, mine, theirs)` for servers and workers) takes the
copy you opened, your edited copy and the newer copy in storage:

- Cells either side changed alone are kept. Rows and columns the other side inserted or deleted move
  your edits with them.
- Row heights, column widths, hidden rows and columns, merged cells and data-validation rules carry
  over the same way. Defined names added, changed or removed on your side carry over too.
- A sheet you added arrives with its cells, formats, sizes, merged cells and validation. If the
  other side added a sheet with the same name, both stay and yours becomes `Name (2)`.
- A cell both sides changed to different values is a **conflict**. The copy in storage wins by
  default; set `el.conflictPrefer = "mine"` (or the
  `conflict-prefer="mine"` attribute, or `{ prefer: "mine" }`) to keep yours. Every conflict is
  listed in the report with both values, whichever side won.
- Anything the merge does not carry yet (conditional formats, notes, tables and the like) is listed
  under `report.unmerged`, never dropped without a word.

### Word documents

`mergeRemote` on a `nitro-docx` element (and the stateless `mergeDocx(base, mine, theirs)`) merges
Word documents the same way, paragraph by paragraph:

- Paragraphs are matched by their paragraph id (below), so your edits and a colleague's edits to
  different paragraphs both survive, even when one side inserted or deleted paragraphs above.
  Paragraphs without ids are matched by their text and position.
- Paragraphs and tables you inserted land after the same neighbour they follow in your copy.
  Paragraphs you deleted are deleted, unless the other side changed them (a conflict).
- A table both sides changed merges cell by cell when its shape is the same on both sides.
- Links and pictures you added arrive with their relationships and image files; paragraph and
  character styles you added arrive too.
- A paragraph both sides changed is a **conflict**, listed with both texts; the copy in storage
  wins by default and `prefer: "mine"` (or `conflictPrefer`) keeps yours.
- Comments you added arrive with their paragraph, under a fresh id if the other side took the
  same one. Replies and resolves you made on an existing comment arrive too (this editor's and an
  agent's replies have no marker in the body; they follow their thread). A comment you edited,
  resolved or deleted while the other side changed the same comment is a conflict
  (`commentChangedBothSides`, `commentState`, `commentDeletedHereChangedThere`) the `prefer` side
  wins.
- Numbered and bulleted lists you started arrive with their list definitions, under a fresh list
  id when the other side started one with the same id, so neither list takes the other's numbers.
- Footnotes and endnotes you added arrive with their paragraph, under a fresh id when the other
  side added one with the same id. A note you edited arrives too. A note both sides edited is a
  conflict (`noteChangedBothSides`, `noteDeletedHereChangedThere`, `noteDeletedThereChangedHere`,
  with `note` and `id`) that the `prefer` side wins.
- Headers and footers you edited arrive whole, with their pictures and links. A header or footer
  you added to a section arrives with it, under a fresh part name when the other side has a part
  of the same name. One both sides edited is a conflict (`headerChangedBothSides`,
  `footerChangedBothSides`, with `part` and each side's text) that the `prefer` side wins.
- Paragraphs and tables you moved go to their new place, and keep what the other side typed in
  them meanwhile. One both sides moved to different places is a conflict (`movedBothSides`), and so
  is one moved on one side and deleted on the other (`deletedThereMovedHere`,
  `deletedHereMovedThere`).
- A list you changed (number format, indents, fonts, levels) merges setting by setting with what
  the other side changed in the same list. Lists are recognized by the id Word gives a list
  definition, so Word renumbering them on save does not mix them up. The same setting changed on
  both sides is a conflict (`listChangedBothSides`, with `numId` and `settings`).
- Styles you changed merge the same way (`styleChangedBothSides`, with `style`, `name` and
  `settings`), and so do document settings, the page background, theme colors and fonts
  (`settingsChangedBothSides`, `themeChangedBothSides`).
- Listed under `report.unmerged`, not carried over: a style or list you deleted, and a comment, note
  or list the merge could not place (for example a comment whose paragraph lost a conflict, a
  header edited here that the other side deleted, or a list whose bullets are pictures).

### PowerPoint decks

`mergeRemote` on a `nitro-pptx` element (and the stateless `mergePptx(base, mine, theirs)`) merges
decks slide by slide and shape by shape:

- Slides are matched by their slide id (`p:sldId/@id`) and shapes by their shape id
  (`p:cNvPr/@id`), so your edits and a colleague's edits to different shapes both survive, even
  on the same slide.
- A shape you moved, resized or recolored keeps the text the other side typed in it: a shape merges
  setting by setting too.
- Shapes you added land after the same shape they follow in your copy, under a fresh id when the
  other side added a shape with the same id. Pictures and web links in them arrive with their
  image files and relationships. Shapes you deleted are deleted, unless the other side changed them.
- Slides you added land after the same slide they follow in your copy, with their pictures and
  links; slides you deleted are deleted, unless the other side changed them. Your new slide order
  is kept when the other side kept the old one.
- Layouts and slide masters you changed merge like slides, shape by shape and setting by setting,
  with their theme (`layoutChangedBothSides`, `masterChangedBothSides`, `themeChangedBothSides`).
  Layouts and masters you added arrive with the slides that use them, and a slide you put on
  another layout stays on it. A layout you deleted goes, unless a slide on the other side uses it.
  They are recognized by id and name, so PowerPoint renumbering its files is no change.
- Bringing a shape to the front or sending it back is kept, also when the other side added shapes.
- Background, transition, animations, hidden slides, slide size and sections are carried over. The
  same setting changed on both sides is a conflict (`slideChangedBothSides`,
  `presentationChangedBothSides`, with `settings`).
- Speaker notes arrive with a new slide, on a slide that had none, and as edits to existing ones.
  Comments and replies from both sides stay.
- The same part of a shape changed on both sides (its text, its position) is a **conflict**
  (`shapeChangedBothSides`), listed with both texts; the copy in storage wins by default and `prefer: "mine"` (or `conflictPrefer`) keeps yours. So
  are a shape or slide deleted on one side and changed on the other, and a slide order both sides
  changed (`slideOrderChangedBothSides`).
- Charts, SmartArt, video and sound arrive with their slide or shape. A chart you changed while the
  other side left it alone is taken whole.
- Listed under `report.unmerged`, not carried over: comments of the kind PowerPoint wrote before
  2021 on a slide you added, a single embedded object or ActiveX control added to an existing
  slide, a master or speaker notes you deleted, a new order of the layouts in the gallery, and a
  part both sides changed that the merge does not read (the data behind a chart).

## Word paragraph ids that survive a save

A position like "paragraph 12" stops meaning the same paragraph as soon as someone inserts one above
it. So every Word paragraph, table cells included, carries a stable `paraId` (8 hex digits, Word's
own `w14:paraId`):

- `getContent()` lists it on each paragraph block.
- `applyEdit` takes `paraId` in place of `blockIndex` for paragraph edits
  (`{ command: "setParagraphText", paraId: "1A2B3C4D", text: "…" }`). An id no paragraph has is
  refused as `unknown_para_id`, never guessed.
- It is kept through typing, formatting, undo and redo. Splitting a paragraph leaves the id on the
  half with the text before the split (on the right half when the split is at the very start);
  joining keeps the first paragraph's id. New paragraphs get a fresh id.
- Every save writes it, and Word, OneDrive and SharePoint keep it, so the id still points at the
  same paragraph after the file comes back from a colleague's copy.
- A file with no ids gets them when it is opened. They are derived from the document, so two
  sessions that open the same file agree on them without talking to each other.

`el.getEditList()` lists what changed since the document was opened or reloaded, by those ids:

```js
const { edits } = await el.getEditList();
// [{ op: "insert", paraId: "3F1A0C22", after: "1A2B3C4D", text: "New point", inTable: false },
//  { op: "setText", paraId: "1A2B3C4D", text: "Revised", was: "Draft", formatChanged: false },
//  { op: "format", paraId: "0E5D7B10" },
//  { op: "move", paraId: "2C9E4411", after: null },
//  { op: "delete", paraId: "5B00A1F3", text: "Old line", after: "1A2B3C4D" }]
```

Use it to show a person what they (or an agent) changed before saving, to tell an agent what the
person did, or to send a compact change record to your server. The Word merge uses the same ids to
line up your copy with a colleague's.

## Events

| Event | When | Detail |
|---|---|---|
| `nitro-conflict` | `saveVersion` was refused with 409 or 412 | `{ versionTag, name, status, mine }` |
| `nitro-locked` | `saveVersion` was refused with 423: the file is open somewhere else | `{ versionTag, name, status, retryAfter, mine }` |
| `nitro-merge` | `mergeRemote` finished | the merge report |
| `nitro-save` | `saveVersion` succeeded | the saved bytes |
| `nitro-change` | `dirty` flipped; it stays true after a merge until the next save | `{ dirty }` |

`el.versionTag` is the tag of the copy on screen at any moment.

## Agents

An agent edits through `applyEdit` on the same element, so its edits are unsaved edits like a
person's, and the same loop saves and merges them. In Word, have it address paragraphs by `paraId`
from `getContent()`, so an edit planned before a reload or a merge still lands on the right
paragraph. A server-side agent that never opens a viewer can
use `mergeXlsx` / `mergeDocx` / `mergePptx` (JavaScript) or `nitro_xml.merge_xlsx` /
`nitro_xml.merge_docx` / `nitro_xml.merge_pptx` (Python) with the same three copies.
