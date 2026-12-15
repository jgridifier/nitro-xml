// SPDX-License-Identifier: MIT
// Theme helpers for hosts: build a full `--nx-*` chrome theme from a brand colour, check contrast, read the
// presets. Pure functions, no DOM; pass the result to `el.theme`, `mountOffice({ theme })` or React's `theme`.
export { createTheme, contrastRatio, resolveTheme, themeFromDocument, THEMES, TOKENS } from "../loader/lazy/theme.js";
// The names the font pickers list, for every element (`el.fontNames` overrides it). See docs/fonts.md.
export { DEFAULT_FONT_NAMES, setDefaultFontNames } from "../loader/lazy/font-names.js";
