// SPDX-License-Identifier: MIT
// A host app's own design tokens (a dark enterprise "Contoso Slate" theme). NOT one of the built-in
// presets: it proves a host can restyle the viewer chrome with a plain `--nx-*` token map.
// Keys are the documented tokens (docs/theme.md); the e2e asserts the viewer's computed styles match.
export const FOREIGN_THEME = {
  ink: "#e6e9ef",
  "ink-muted": "#9aa4b2",
  bg: "#1b2230",
  "bg-subtle": "#121826",
  border: "#2d3748",
  accent: "#2dd4bf",
  "accent-contrast": "#04201c",
  sel: "#273449",
  "font-sans": '"IBM Plex Sans", "Segoe UI", system-ui, sans-serif',
  radius: "6px",
  titlebar: "#0b1220",
  "titlebar-ink": "#e6e9ef",
  canvas: "#0e1420",
  shadow: "0 10px 30px rgba(0,0,0,.6)",
};
