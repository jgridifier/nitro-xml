// SPDX-License-Identifier: MIT
// View-mode icons: the shared 24x24 stroke set plus the two glyphs the view bar adds. Inner markup only.
import { ICONS as BASE } from "../ribbon/icons.js";

export const ICONS = {
  ...BASE,
  download: '<path d="M12 4v11M7.5 10.5L12 15l4.5-4.5M5 19.5h14"/>',
  edit: '<path d="M4.5 19.5l1-4L16 5l3 3L8.5 18.5zM14 7l3 3"/>',
  list: '<path d="M9 6h11M9 12h11M9 18h11M4.5 6h.01M4.5 12h.01M4.5 18h.01"/>',
  print: '<path d="M7 9V4h10v5M7 17H5v-6h14v6h-2M7 14h10v6H7z"/>',
};

/** 16px icon (24-unit box, stroke 1.5). */
export const svg = (name) =>
  `<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" focusable="false">${ICONS[name] || ""}</svg>`;
