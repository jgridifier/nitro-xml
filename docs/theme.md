<!-- SPDX-License-Identifier: MIT -->
# Theming the chrome

**Tenet: hosts restyle Nitro's chrome without forking.** Office bones, Nitro skin: the ribbon tabs, groups, formula bar, sheet tabs, slide rail and File tab stay where Office users expect them. Only colour, type, radius and shadow come from `--nx-*` CSS custom properties, so a host changes the look with a few variables (or one `theme` value) and never touches selectors.

The theme covers **chrome only** (ribbon, embedded toolbar, title bar, panes, status bar, formula bar, menus). The painted document (slide, sheet cells, page) stays document-faithful and is never recoloured by a theme. Exports never read theme tokens.

## Choosing a theme

| Name | Look |
| --- | --- |
| `office` | Familiar: per-app accent (Excel green, PowerPoint orange-red, Word blue), coloured title bar, Segoe UI. The default of the library. |
| `quiet` | Nitro Quiet: ink `#121212`, soft `#F7F7FA` surfaces, hairline borders, Inter / system sans, near-black accent, 2 px radius, light title bar. The GitHub Pages Excel and Word demos default to this; the PowerPoint demo defaults to `office` (the theme is not app-wide: each demo page picks its own default, and `?theme=quiet` opts the PowerPoint demo back in). |
| `dark` | Dark chrome with a restrained gold accent. |
| `auto` | `office` in a light OS scheme, `dark` in a dark one. Follows the OS live when the user switches. |

```html
<!-- custom element attribute: a name, or a JSON object of tokens -->
<nitro-xlsx src="model.xlsx" theme="quiet"></nitro-xlsx>
<nitro-pptx src="deck.pptx" theme='{"accent":"#0b6e4f","radius":"6px"}'></nitro-pptx>
```

```js
el.theme = "quiet";                                   // 'office' | 'quiet' | 'dark' | 'auto'
el.theme = { "--nx-accent": "#0b6e4f", fontSans: "Georgia, serif" }; // any subset of tokens
el.theme = null;                                      // clear (back to the page's own CSS / defaults)

// mode="full": the Office frame the element draws follows `el.theme` (and its `--nx-*` CSS), live. Nothing to do.

// A frame you mount yourself around the element, as the demo pages do (same values, applied to the frame root):
const office = await import("nitro-xml/loader/lazy/ribbon/index.js");
office.mountOffice({ container, el, format: "xlsx", mode: "full", theme: "quiet", /* … */ });
```

Applying a theme sets `data-theme` (`office`, `quiet`, `dark`, or `custom` for an object) and the `--nx-*` variables inline on the element. Object keys may be `--nx-accent`, `accent` or camelCase (`fontSans`); values containing `;` or `}` are ignored. The code lives under `loader/lazy/theme.js`, so the first-load budget is unchanged; the element only imports it when `theme` is set.

You can also skip the API and set variables from CSS on the element or any ancestor:

```css
.my-app nitro-xlsx { --nx-accent: #0b6e4f; --nx-bg-subtle: #f4f1ea; --nx-radius: 4px; }
```

Inline values from `theme` win over page CSS on the same element; set one or the other.

## Your brand in one call

`createTheme` turns a brand colour into a complete theme: ribbon, panes, selection tint, focus ring and title bar, with every text and outline colour checked against WCAG AA (4.5:1 for text, 3:1 for the focus ring and control outlines). A light brand colour such as yellow gets dark text on its buttons; a pale accent gets a darker focus ring so keyboard users can still see it.

```js
import { createTheme } from "nitro-xml/theme";

el.theme = createTheme({
  accent: "#0b6e4f",        // required for a brand look; #rgb or #rrggbb
  mode: "light",            // "light" (default) or "dark"
  titlebar: "accent",       // "accent" paints the title bar in the brand colour; default is neutral
  font: "Inter, sans-serif",// optional UI font
  radius: 6,                // optional corner radius in px
  density: "compact",       // optional tighter spacing
});
```

It returns a plain token object, so you can inspect it, store it, or change single tokens before applying. `contrastRatio(a, b)` is exported too, for your own checks.

To start from a preset and change a few tokens, use `extends`:

```js
el.theme = { extends: "dark", accent: "#0b6e4f" }; // the whole dark theme, with your accent
```

Without `extends`, an object sets only the tokens it names, as before.

### Match the file

`el.getDocumentTheme()` returns the open file's own Office theme: the twelve colour slots (`dk1`, `lt1`, `dk2`, `lt2`, `accent1` to `accent6`, `hlink`, `folHlink`) as `#RRGGBB`, and the heading and body fonts. It is `null` for a file with no theme, which is common for Word files made by other tools. `themeFromDocument` turns that into chrome that matches the deck or workbook:

```js
import { themeFromDocument } from "nitro-xml/theme";

el.addEventListener("nitro-load", async () => {
  el.theme = themeFromDocument(await el.getDocumentTheme(), { mode: "light", radius: 6 });
});
```

The accent is the first of `accent1` to `accent6` that is readable on the background (3:1), so a pale accent1 is skipped. The chrome font is the theme's body font. In light mode the background and text are the theme's `lt1` and `dk1` when they contrast at 7:1 or better. Any `createTheme` option you pass wins over what the file says, and a `null` theme gives the plain `createTheme` result. Only the chrome changes; the document is always painted with its own theme.

Try it live in the [theme studio](https://jgridifier.github.io/nitro-xml/demo/theme-studio.html): pick a colour, see Word, Excel or PowerPoint restyle, and copy the code.

## Demo strip

The demo pages pass `links` to `mountOffice`. They render in a separate strip (`nav[aria-label="Demo links"]`) above the title bar, so the title bar holds only product chrome (tile, quick access, title, search, mode switch). Hosts that pass no `links` get no strip, and the mode switch, "Open sample" and "Close" show only for a host that passes `onMode`, `onSample` and `onClose`; the frame of `mode="full"` has none of them, nor the light / dark switch. The PowerPoint slide rail has no visible heading (PowerPoint has none); it keeps its accessible name through `aria-label="Slide thumbnails"` on the rail and `aria-label="Slides"` on its listbox.

## React

`<NitroViewer theme="dark" />` or `<NitroViewer theme={{ accent: "#0b6e4f" }} />` forwards to the element's `theme` property and updates live when the prop changes.

## Tokens

In TypeScript, `NitroThemeToken` (from `nitro-xml/theme`) is the union of every token name below, and an object theme autocompletes each one as `accent`, `--nx-accent` or `fontSans`. Keys outside the list are still accepted.

| Token | Role | `office` | `quiet` | `dark` |
| --- | --- | --- | --- | --- |
| `--nx-ink` | Primary text, icons | `#242424` | `#121212` | `#f2f2f5` |
| `--nx-ink-muted` | Secondary text, group labels | `#605e5c` | `#5d6068` | `#a4a7af` |
| `--nx-bg` | Ribbon / panel / popup surface | `#fafafa` | `#ffffff` | `#161618` |
| `--nx-bg-subtle` | Tab strip, status bar, embedded toolbar, formula bar | `#f3f2f1` | `#f7f7fa` | `#0b0b0c` |
| `--nx-border` | Hairlines | `#e1dfdd` | `#dcdee3` | `#2e2e31` |
| `--nx-accent` | Active tab, File tab, focus ring, pressed state | per app | `#121212` | `#bd8c00` |
| `--nx-accent-contrast` | Text on accent | `#ffffff` | `#ffffff` | `#121212` |
| `--nx-sel` | Selected / open-menu background | derived from accent | `#e6e7eb` | `#2a2a2e` |
| `--nx-highlight` | Default host highlight overlay colour | `#d97706` | `#d97706` | `#f59e0b` |
| `--nx-font-sans` | Chrome typeface | Segoe UI stack | Inter / system | Inter / system |
| `--nx-font-mono` | Diagnostics / monospace readout stack | `ui-monospace` stack | `ui-monospace` stack | `ui-monospace` stack |
| `--nx-text-xs` | Group captions, menu descriptions, pane eyebrows, diagnostics | `11px` | `11px` | `11px` |
| `--nx-text-sm` | Default chrome controls (ribbon buttons, dropdowns, status bar, inputs) | `12px` | `12px` | `12px` |
| `--nx-text-md` | Document title, ribbon tabs, File menu items, body copy, dialog text | `13px` | `13px` | `13px` |
| `--nx-text-lg` | Empty/loading headings, dialog headings | `18px` | `18px` | `18px` |
| `--nx-radius` | Control corner radius (popups use +2 px) | `4px` | `2px` | `2px` |
| `--nx-space` | Base spacing unit (`2px`–`24px` derived via `calc()`) | `8px` | `8px` | `8px` |
| `--nx-titlebar`, `--nx-titlebar-ink` | Title bar fill and text (default: accent / accent-contrast) | accent | `#fff` / `#121212` | `#161618` / `#f2f2f5` |
| `--nx-canvas` | Backdrop behind pages and slides | `#e6e6e6` | `#eceef2` | `#0b0b0c` |
| `--nx-ok`, `--nx-warn`, `--nx-danger` | Status colours: saved dot, unsaved dot / pending, error banner | `#9be4b4` / `#ffd166` / `#d13438` | `#2e8b57` / `#b86e00` / `#c4262b` | `#6fcf97` / `#f2c94c` / `#ff6b6b` |
| `--nx-caret` | Text caret drawn over the docx page (paper is never themed, so it stays dark in every theme) | `#000000` | `#000000` | `#000000` |
| `--nx-canvas-select`, `--nx-canvas-handle-fill`, `--nx-canvas-handle-border`, `--nx-canvas-guide`, `--nx-canvas-text-sel` | PowerPoint canvas overlay (editor chrome over the slide, never document paint): selection outline and marquee, handle dot and its border, smart guides, translucent text-selection highlight. The outline, handle border and guides keep at least 3:1 against white and the theme canvas | neutral `#5f5f5f` outline with a white 1 px halo outside it (`--nx-canvas-halo`, transparent when unset), as PowerPoint draws it, so it reads on any slide fill / `#fff` / `#767676` / `#d13438` / 30% blue | `#0f6cbd` / `#fff` / `#767676` / `#d13438` / 30% blue | `#2f7fe0` / `#fff` / `#767676` / `#e5322d` / 38% blue |
| `--nx-shadow` | Popup shadow (optional; defaults to `--nx-elev-3`) | soft | soft | soft |
| `--nx-text-xl` | Largest heading step (new) | `20px` | `20px` | `20px` |
| `--nx-lh`, `--nx-lh-tight` | Body and compact line height | `1.35` / `1.25` | `1.35` / `1.25` | `1.35` / `1.25` |
| `--nx-w-regular`, `--nx-w-semibold` | Font weights | `400` / `600` | `400` / `600` | `400` / `600` |
| `--nx-sp-1` … `--nx-sp-8` | 4 px spacing grid: `calc(--nx-space * 0.25, 0.5, 0.75, 1, 1.5, 2, 3, 4)` | `2 4 6 8 12 16 24 32px` | same | same |
| `--nx-radius-sm` | Chips, checkbox boxes, menu rows (`--nx-radius` is the md step) | `2px` | `2px` | `2px` |
| `--nx-radius-lg` | Menus, popovers, dialogs, toasts (default `--nx-radius + 2px`) | `6px` | `4px` | `4px` |
| `--nx-radius-full` | Pills | `999px` | `999px` | `999px` |
| `--nx-surface-1`, `-2`, `-3` | Layers: ribbon / toolbar, menu / popover, dialog | `#ffffff` ×3 | `#ffffff` ×3 | `#161618` ×3 (a later dark lane raises 2 and 3) |
| `--nx-ink-disabled` | Disabled text (exempt from contrast) | `#a19f9d` | `#a3a6ad` | `#6b6b6b` |
| `--nx-border-strong` | Input and control outlines, at least 3:1 on the surface | `#8a8886` | `#8a8d94` | `#8a8a8a` |
| `--nx-hover` | Hover fill: ink 8% over bg | derived | derived | derived |
| `--nx-pressed` | Pressed fill: hover 70% over accent | derived | derived | derived |
| `--nx-checked` | Toggled-on fill (alias of `--nx-sel`) | `--nx-sel` | `--nx-sel` | `--nx-sel` |
| `--nx-accent-hover`, `--nx-accent-pressed` | Accent fills: accent 88% / 80% over black | derived | derived | derived |
| `--nx-focus` | Focus ring colour (2 px, at least 3:1 on the control and the surface) | accent | accent | accent |
| `--nx-focus-inner` | 1 px inner halo drawn inside the ring so it separates from accent-filled controls | `#ffffff` | `#ffffff` | `#161618` |
| `--nx-elev-1` | Thumbnails, cards | `0 1px 2px` ink 16% | same | same |
| `--nx-elev-2` | Tooltips, hover lift | `0 0 2px rgba(0,0,0,.12), 0 2px 4px rgba(0,0,0,.14)` | same | same |
| `--nx-elev-3` | Menus, dropdowns, context menus (`--nx-shadow` is its alias) | `0 8px 24px rgba(0,0,0,.22)` | same | same |
| `--nx-elev-4` | Dialogs (Find & Replace, Insert cells, Word Count, Conditional Formatting) | `0 8px 24px rgba(0,0,0,.28)` | same | same |
| `--nx-scrim` | Modal backdrop | `rgba(0,0,0,.25)` | same | same |
| `--nx-dur-1` … `--nx-dur-4` | Motion durations: hover and press, menus and panels, large panes, reflow | `80 150 200 300ms` | same | same |
| `--nx-ease`, `--nx-ease-out`, `--nx-ease-in` | Moving, entering (decelerate), leaving (accelerate) | `cubic-bezier(.33,0,.67,1)`, `(.1,.9,.2,1)`, `(.9,.1,1,.2)` | same | same |
| `--nx-icon`, `--nx-icon-accent` | Line icons of the ribbon, the embedded toolbar and the right-click menus: main colour and second colour. Set both to one colour for a single-colour icon set | `--nx-ink` / accent | same | same |
| `--nx-icon-stroke` | Line width of those icons in px, the same at every icon size | `1.25` | `1.25` | `1.25` |
| `--nx-scheme` | `light` or `dark`: how the browser draws its own parts of the chrome (checkboxes, select arrows, scrollbars, number spinners). Set `dark` with a dark background | `light` | `light` | `dark` |
| `--nx-view-*` | `mode="view"` bar, desk and skeleton (all optional; see [view-mode.md](view-mode.md)) | from the tokens above | from the tokens above | from the tokens above |

Excel grid popups, tooltips, dropdown buttons and row/column headers read the same tokens (`--nx-bg`, `--nx-ink`, `--nx-border`, `--nx-bg-subtle`, `--nx-ink-muted`, `--nx-sel`); a host-set `--xve-*` variable still wins. The sheet surface, grid lines, selection outline, charts and cell paint are document and are never themed. Status colours (dirty/clean dot, error) and the live slide thumbnail's white page are intentional constants. The WASM core renders the ribbon, formula bar, find/status bars and the pptx/docx edit ribbon with its own hard-coded styles; while a `theme` is set the loader adopts a small sheet (`CORE_CHROME_CSS` in `loader/lazy/theme.js`) that re-points them at these tokens. Tokens set only from page CSS or React's `style` prop inherit into the viewer but do not reach that core chrome: `theme` is the supported path.

Hover fills derive from `--nx-ink` and `--nx-bg` with `color-mix()`, so the minimal custom theme is `accent`, `ink`, `bg` and `font-sans`. The old embedded-toolbar variable `--nx-fg` still works as a fallback for `--nx-ink`; `--nx-bg` for the embedded bar is now `--nx-bg-subtle`.

## Design tokens v2

One shared set for the Excel, Word and PowerPoint chrome. Every token above is optional and host-overridable; the public API only grew (no name was removed or renamed). Office values are what the chrome computed before the tokens existed, so the `office` preset looks the same. `quiet` and `dark` map their existing values onto the new names; a later lane reworks them (dark layering, quiet accent roles).

**Spacing.** `--nx-sp-1`..`--nx-sp-8` are `calc(var(--nx-space) * n)`, so a host that changes `--nx-space` rescales the ramp. Control sizes follow Office web: title bar 40, tab row 36, ribbon body 92 (small button 24 to 26), status bar 24 to 26, menu row about 30.

**Radii.** `--nx-radius-sm` (2) for chips and menu rows, `--nx-radius` (the md step, 4 office / 2 quiet and dark) for buttons and inputs, `--nx-radius-lg` for menus and dialogs, `--nx-radius-full` for pills.

**Colour roles.**
- Surfaces: `--nx-bg-subtle` (recessed), `--nx-surface-1` (ribbon), `--nx-surface-2` (menu), `--nx-surface-3` (dialog), `--nx-canvas` (desk).
- Text: `--nx-ink` (primary), `--nx-ink-muted` (secondary), `--nx-ink-disabled`.
- Lines: `--nx-border` (hairline), `--nx-border-strong` (controls).
- Accent and states: `--nx-accent` with `-hover`, `-pressed`; `--nx-hover`, `--nx-pressed`, `--nx-sel` / `--nx-checked`.

**Focus.** Keyboard focus draws `outline: 2px solid var(--nx-focus)` inside the control plus a 1 px `--nx-focus-inner` halo (`box-shadow: inset 0 0 0 3px`, the outer 2 px being the ring), on `:focus-visible` only. The default ring is the app accent (at least 3:1 on every surface); `tests/a11y/ribbon-focus.mjs` enforces it in the three presets.

**Motion.**
- Controls (ribbon buttons, tabs, menu items, rail and sheet buttons) fade `background-color`, `border-color` and `color` over `--nx-dur-1`; press is instant.
- Dropdowns, the File menu, context menus, popup groups, the Find & Replace panel and the embedded More menu enter with `opacity 0` and `translateY(-4px)` to rest over `--nx-dur-2` with `--nx-ease-out`. Entrances never set `pointer-events` or `visibility`, so an item clicked mid-animation still runs. There is no exit animation yet (menus hide at once).
- Selection, handles, caret, drags and zoom by wheel are never animated.
- `@media (prefers-reduced-motion: reduce)` collapses every duration to `0.01ms` (the chrome reads private copies, so a theme that sets `--nx-dur-*` inline cannot defeat it) and stops the loading spinner.

**Alias families.** Private and legacy variables stay and now resolve from the tokens, so nothing is renamed in consumers: `--acc`, `--sp`, `--bd`, `--hov`, `--sel`, `--sh`, `--r`, `--r2` in `ribbon/style.js` read `--nx-accent`, `--nx-space`, `--nx-border`, `--nx-hover`, `--nx-sel`, `--nx-shadow` / `--nx-elev-3`, `--nx-radius`, `--nx-radius-lg`; `--ox-*` mirrors them for the injected shadow sheet; `--xve-*` header and selection variables derive from them; `--nx-view-*` falls back to the `--nx-*` tokens and `--vw-*` reads `--nx-view-*` (see [view-mode.md](view-mode.md)).

## Type scale & iconography

Chrome typography uses the system font stack (`--nx-font-sans`) and a 4-step type scale:

| Token | Size | Line height | Weight | Roles |
| --- | --- | --- | --- | --- |
| `--nx-text-xs` | `11px` | `1.3` | `400` / `600` | Group captions, menu item descriptions, pane section headings, read-only badge, diagnostics (`--nx-font-mono`) |
| `--nx-text-sm` | `12px` | `1.35` | `400` / `600` | Ribbon buttons, dropdown items, search input, status bar, sheet tabs, formula bar input/labels |
| `--nx-text-md` | `13px` | `1.4` | `400` / `600` | Title-bar document name (`600`), ribbon tabs (`600` when selected), File menu cards, dialog body, buttons |
| `--nx-text-lg` | `18px` | `1.3` | `600` | Empty/loading headings, dialog headings |

Icons share one `24×24` stroke set (`loader/lazy/ribbon/icons.js`, re-exported by `loader/lazy/embedded/icons.js`) rendered with `1.5px` `non-scaling-stroke` round caps/joins across four grid-aligned sizes: `12px` (chevrons/carets), `16px` (compact ribbon, QAT, search, status bar, menu items), `20px` (title bar, File menu, embedded toolbar), and `24px` (large ribbon buttons).

## Fonts in the document

The theme sets the frame's own font. Which fonts the document's text can use, and what each font name draws with,
is in [fonts.md](fonts.md).

## Rules for contributors

1. No literal chrome colours, fonts, off-scale font sizes or radii in `loader/lazy/ribbon/style.js`, `embedded/style.js`, `dialog.rs`, `menu.rs` or `formula_bar.rs`; read `--nx-*` tokens (with fallbacks equal to the Office look).
2. Never theme the document paint. Chrome tokens must not reach canvas content.
3. A new token is added to `loader/lazy/theme.js` (`TOKENS`, presets), this table and the theme test.
4. `scripts/e2e/host-api/theme_audit.py` walks every shadow root in the dark theme and fails on any chrome element whose computed colour is not one of the resolved `--nx-*` token values (or a `color-mix()` derivation). Painted document content (`canvas`, slide thumbnails `.th`, `.dve-print-pages`) is the only allow-list.
5. UI PRs attach a screenshot under the default and one non-default theme.
6. `loader/test/theme-literals.test.mjs` fails on literal `border-radius:<n>px`, `box-shadow` with a literal colour or a hex colour in the migrated chrome CSS (fallbacks inside `var()` are fine). Add a token instead, or a justified entry to its allow-list.

Tokens restyle everything at once. To style one piece, use `::part()`: the Excel ribbon (`ribbon`, `ribbon-tabs`, `ribbon-panel`, `ribbon-group`), the formula bar, every modal `dialog`, the `context-menu` and more. The full list is in the [package README](../packages/nitro-xml/README.md), and a test keeps that list true.

See also [embedded-mode.md](embedded-mode.md) (toolbar parts: `::part(embedded-toolbar|embedded-group|embedded-button)`) and [ux-revision.md](ux-revision.md).
