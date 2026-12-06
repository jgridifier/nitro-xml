<!-- SPDX-License-Identifier: MIT -->
# Theming the chrome

**Tenet: hosts restyle Nitro's chrome without forking.** Office bones, Nitro skin: the ribbon tabs, groups, formula bar, sheet tabs, slide rail and File tab stay where Office users expect them. Only colour, type, radius and shadow come from `--nx-*` CSS custom properties, so a host changes the look with a few variables (or one `theme` value) and never touches selectors.

The theme covers **chrome only** (ribbon, embedded toolbar, title bar, panes, status bar, formula bar, menus). The painted document (slide, sheet cells, page) stays document-faithful and is never recoloured by a theme. Exports never read theme tokens.

## Choosing a theme

| Name | Look |
| --- | --- |
| `office` | Familiar: per-app accent (Excel green, PowerPoint orange-red, Word blue), coloured title bar, Segoe UI. The default of the library. |
| `quiet` | Nitro Quiet: ink `#121212`, soft `#F7F7FA` surfaces, hairline borders, Inter / system sans, near-black accent, 2 px radius, light title bar. The GitHub Pages demos default to this. |
| `dark` | Dark chrome with a restrained gold accent. |

```html
<!-- custom element attribute: a name, or a JSON object of tokens -->
<nitro-xlsx src="model.xlsx" theme="quiet"></nitro-xlsx>
<nitro-pptx src="deck.pptx" theme='{"accent":"#0b6e4f","radius":"6px"}'></nitro-pptx>
```

```js
el.theme = "quiet";                                   // 'office' | 'quiet' | 'dark'
el.theme = { "--nx-accent": "#0b6e4f", fontSans: "Georgia, serif" }; // any subset of tokens
el.theme = null;                                      // clear (back to the page's own CSS / defaults)

// Office frame (demo host): same value, applied to the frame root
const office = await import("nitro-xml/loader/lazy/ribbon/index.js");
office.mountOffice({ container, el, format: "xlsx", mode: "full", theme: "quiet", /* … */ });
```

Applying a theme sets `data-theme` (`office`, `quiet`, `dark`, or `custom` for an object) and the `--nx-*` variables inline on the element. Object keys may be `--nx-accent`, `accent` or camelCase (`fontSans`); values containing `;` or `}` are ignored. The code lives under `loader/lazy/theme.js`, so the first-load budget is unchanged; the element only imports it when `theme` is set.

You can also skip the API and set variables from CSS on the element or any ancestor:

```css
.my-app nitro-xlsx { --nx-accent: #0b6e4f; --nx-bg-subtle: #f4f1ea; --nx-radius: 4px; }
```

Inline values from `theme` win over page CSS on the same element; set one or the other.

## React

`<NitroViewer theme="dark" />` or `<NitroViewer theme={{ accent: "#0b6e4f" }} />` forwards to the element's `theme` property and updates live when the prop changes.

## Tokens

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
| `--nx-canvas-select`, `--nx-canvas-handle-fill`, `--nx-canvas-handle-border`, `--nx-canvas-guide`, `--nx-canvas-text-sel` | PowerPoint canvas overlay (editor chrome over the slide, never document paint): selection outline and marquee, handle dot and its border, smart guides, translucent text-selection highlight. The outline, handle border and guides keep at least 3:1 against white and the theme canvas | `#0f6cbd` / `#fff` / `#767676` / `#d13438` / 30% blue | same | `#2f7fe0` / `#fff` / `#767676` / `#e5322d` / 38% blue |
| `--nx-shadow` | Popup shadow (optional) | soft | soft | soft |
| `--nx-view-*` | `mode="view"` bar, desk and skeleton (all optional; see [view-mode.md](view-mode.md)) | from the tokens above | from the tokens above | from the tokens above |

Excel grid popups, tooltips, dropdown buttons and row/column headers read the same tokens (`--nx-bg`, `--nx-ink`, `--nx-border`, `--nx-bg-subtle`, `--nx-ink-muted`, `--nx-sel`); a host-set `--xve-*` variable still wins. The sheet surface, grid lines, selection outline, charts and cell paint are document and are never themed. Status colours (dirty/clean dot, error) and the live slide thumbnail's white page are intentional constants. The WASM core renders the ribbon, formula bar, find/status bars and the pptx/docx edit ribbon with its own hard-coded styles; while a `theme` is set the loader adopts a small sheet (`CORE_CHROME_CSS` in `loader/lazy/theme.js`) that re-points them at these tokens. Tokens set only from page CSS or React's `style` prop inherit into the viewer but do not reach that core chrome: `theme` is the supported path.

Hover fills derive from `--nx-ink` and `--nx-bg` with `color-mix()`, so the minimal custom theme is `accent`, `ink`, `bg` and `font-sans`. The old embedded-toolbar variable `--nx-fg` still works as a fallback for `--nx-ink`; `--nx-bg` for the embedded bar is now `--nx-bg-subtle`.

## Type scale & iconography

Chrome typography uses the system font stack (`--nx-font-sans`) and a 4-step type scale:

| Token | Size | Line height | Weight | Roles |
| --- | --- | --- | --- | --- |
| `--nx-text-xs` | `11px` | `1.3` | `400` / `600` | Group captions, menu item descriptions, pane section headings, read-only badge, diagnostics (`--nx-font-mono`) |
| `--nx-text-sm` | `12px` | `1.35` | `400` / `600` | Ribbon buttons, dropdown items, search input, status bar, sheet tabs, formula bar input/labels |
| `--nx-text-md` | `13px` | `1.4` | `400` / `600` | Title-bar document name (`600`), ribbon tabs (`600` when selected), File menu cards, dialog body, buttons |
| `--nx-text-lg` | `18px` | `1.3` | `600` | Empty/loading headings, dialog headings |

Icons share one `24×24` stroke set (`loader/lazy/ribbon/icons.js`, re-exported by `loader/lazy/embedded/icons.js`) rendered with `1.5px` `non-scaling-stroke` round caps/joins across four grid-aligned sizes: `12px` (chevrons/carets), `16px` (compact ribbon, QAT, search, status bar, menu items), `20px` (title bar, File menu, embedded toolbar), and `24px` (large ribbon buttons).

## Rules for contributors

1. No literal chrome colours, fonts, off-scale font sizes or radii in `loader/lazy/ribbon/style.js`, `embedded/style.js`, `dialog.rs`, `menu.rs` or `formula_bar.rs`; read `--nx-*` tokens (with fallbacks equal to the Office look).
2. Never theme the document paint. Chrome tokens must not reach canvas content.
3. A new token is added to `loader/lazy/theme.js` (`TOKENS`, presets), this table and the theme test.
4. `scripts/e2e/host-api/theme_audit.py` walks every shadow root in the dark theme and fails on any chrome element whose computed colour is not one of the resolved `--nx-*` token values (or a `color-mix()` derivation). Painted document content (`canvas`, slide thumbnails `.th`, `.dve-print-pages`) is the only allow-list.
5. UI PRs attach a screenshot under the default and one non-default theme.

See also [embedded-mode.md](embedded-mode.md) (toolbar parts: `::part(embedded-toolbar|embedded-group|embedded-button)`) and [ux-revision.md](ux-revision.md).
