// SPDX-License-Identifier: MIT
// Word's Font Color, Text Highlight Color and Shading for the shared colour menu (color-menu.js). A pick is
// `home.font-color=<v>`, `home.highlight=<v>` or `home.shading=<v>` and so on: `RRGGBB`, a theme colour as a scheme reference (saved
// with the theme's name, so it follows the document's theme), `auto`, or `none`. The highlighter has its fifteen colours.
import { HIGHLIGHTS, themeGrid, swatchHex } from "./color-menu.js";

export const DOCX_SPEC = {
  kinds: {
    font: { cmd: "home.font-color", label: "Font Color", none: ["Automatic", "color-automatic", "auto"] },
    highlight: { cmd: "home.highlight", label: "Text Highlight Color", none: ["No Color", "color-no-highlight"], palette: HIGHLIGHTS },
    shading: { cmd: "home.shading", label: "Shading", none: ["No Color", "color-no-shading"] },
    cell: { cmd: "tabledesign.shading", label: "Shading", none: ["No Color", "color-no-cell-shading"] },
    page: { cmd: "design.page-color", label: "Page Color", none: ["No Color", "color-no-page"] },
  },
  /** Word starts at red letters and a yellow highlighter. */
  last: { font: "FF0000", highlight: "FFFF00", shading: "FFFF00", cell: "scheme:accent1:20000:80000", page: "scheme:accent1:20000:80000" },
  grid: themeGrid,
  swatch: (value, base) => (value === "auto" ? null : swatchHex(value, base)),
};
