<!-- SPDX-License-Identifier: MIT -->
# Fonts: choosing them by name, and deciding what each name draws

Every document names its fonts ("Calibri", "Aptos", "Times New Roman"). Nitro lets the person editing pick a font by
name, and lets you, the developer, decide two things:

1. **Which names the pickers offer** (`fontNames`).
2. **Which font each name is drawn with** (`fonts`, with `{ family, use }` mappings).

Both work the same in Word, Excel and PowerPoint, for drawing, measuring (line breaks, column widths) and the picker.

## Picking a font by name

- **Word:** Home > Font has a Font box. Type a name and press Enter, or open its list. The font goes on the selected
  text, or on the text at the cursor when nothing is selected. The box shows the font at the cursor.
- **PowerPoint:** Home > Font box and its list (Theme Fonts, Recently Used, All Fonts).
- **Excel:** Home > Font box and its list, and Format Cells > Font.
- **Code and agents:** `el.shellAction("cmd", "home.font-name=Inter")` in every format, on the selection. An agent
  that wants the file's own heading and body fonts reads them with `get_document_theme` ([agent-api.md](agent-api.md)).

The name is saved in the file as it is (`w:rFonts`, `a:latin`, `<font><name>`), so Word, PowerPoint and Excel show
the same name when the file is opened there. A name of up to 64 characters is accepted, as Word's own box accepts any
name.

## Which names the pickers offer (`fontNames`)

```js
// One list for every element on the page.
import { setDefaultFontNames } from "nitro-xml/theme";
setDefaultFontNames(["Inter", "Source Serif 4", "JetBrains Mono", "Arial"]);

// Or per element, at any time (read each time a list opens).
el.fontNames = ["Inter", "Brand Serif"];

// Or edit the built-in list.
el.fontNames = (defaults) => ["Inter", ...defaults.filter((n) => n !== "Comic Sans MS")];
```

| `fontNames` | The pickers list |
|---|---|
| not set | the built-in list, plus every family in `fonts` |
| an array | exactly those names (each once) |
| a function | what it returns for the built-in list |

PowerPoint's list always adds the deck's own fonts and its theme fonts, because those are in the file.

## Which font a name draws with (`fonts`)

A file entry registers a font under a family name. If that name is one the document uses, the document is drawn with
it:

```js
// Every "Calibri" in the document is drawn with this file.
el.fonts = [{ family: "Calibri", url: "/fonts/Inter-Regular.woff2" }];
```

A **mapping** says "draw this name with that font", without repeating URLs. `use` is one family or a list tried in
order:

```js
await initCore({
  fontSource: "https://fonts.googleapis.com/css2", // or your mirror of the CSS2 API
  fonts: [
    { family: "Inter", url: "/fonts/Inter-Regular.woff2", weight: "400" },
    { family: "Inter", url: "/fonts/Inter-Bold.woff2", weight: "700" },
    { family: "Calibri", use: "Inter" },                    // Calibri text uses both Inter files
    { family: "Cambria", use: ["Caladea", "Georgia"] },     // a web font, else the device's Georgia
    { family: "Segoe UI", use: "system-ui" },
  ],
});
```

For each name in `use`, Nitro looks:

1. in the same `fonts` list, for entries with that family (all their weights and styles are copied);
2. in `fontSource`, when you set it to a CSS2 URL: the web font's stylesheet is read once per page;
3. on the device (`local()`), when nothing above had it.

A mapping only fetches when `fontSource` is a URL you set, so the promise that a `fonts` list makes no request to
Google still holds. Mappings take effect for documents opened after you set them. A mapped name is added to the picker
when `fontNames` is not set.

## Calibri with no web fonts

With `fontSource: false` nothing is fetched, so a device without Calibri draws it in its own Arial or Liberation Sans, whose
letters are about 8% wider. Nitro then scales that font to Calibri's width and line position, under the name `Carlito`, which
every Calibri text falls back to. Lines, cells and labels break where Office breaks them. It stands back when the device has
Calibri or Carlito, or when your `fonts` list supplies either.

## Related

- [Font source](../packages/nitro-xml/loader/README.md#font-supply-without-google-fonts-fonts-fontsource--566):
  where web fonts come from, and how to turn remote requests off.
- [Theming the chrome](theme.md): the font the frame's own labels use (`createTheme({ font })`).
