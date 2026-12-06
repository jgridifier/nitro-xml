// SPDX-License-Identifier: MIT
// Chrome theme: `--nx-*` custom properties on the host element. Loaded by dynamic import() when a
// theme is requested (attribute/property/mount option); lives under loader/lazy/ so it never counts
// toward the first-load budget. Themes restyle chrome only; the paint canvas stays document-faithful.

/** Documented token names (without the `--nx-` prefix). See docs/theme.md. */
export const TOKENS = [
  "ink", "ink-muted", "bg", "bg-subtle", "border", "accent", "accent-contrast", "sel",
  "highlight", "font-sans", "font-mono", "text-xs", "text-sm", "text-md", "text-lg",
  "radius", "space", "titlebar", "titlebar-ink", "canvas", "ok", "warn", "danger", "caret",
  "canvas-select", "canvas-handle-fill", "canvas-handle-border", "canvas-guide", "canvas-text-sel",
];

const SANS = 'Inter,"Segoe UI Variable Text","Segoe UI",system-ui,-apple-system,"Helvetica Neue",Arial,sans-serif';
const MONO = 'ui-monospace,"SFMono-Regular",Menlo,Consolas,monospace';
const TYPE_SCALE = {
  "font-mono": MONO,
  "text-xs": "11px",
  "text-sm": "12px",
  "text-md": "13px",
  "text-lg": "18px",
};

/** Built-in themes. `office` leaves accent unset so each app keeps its familiar Office colour. */
export const THEMES = {
  office: {
    ink: "#242424", "ink-muted": "#605e5c", bg: "#ffffff", "bg-subtle": "#f3f2f1", border: "#e1dfdd",
    "accent-contrast": "#ffffff", sel: "color-mix(in srgb,var(--acc,#185abd) 14%,#fff)", highlight: "#d97706",
    "font-sans": '"Segoe UI","Segoe UI Variable Text",system-ui,-apple-system,"Helvetica Neue",Arial,sans-serif',
    ...TYPE_SCALE,
    radius: "4px", space: "8px", canvas: "#e6e6e6",
    ok: "#9be4b4", warn: "#ffd166", danger: "#d13438", caret: "#000000",
    "canvas-select": "#0f6cbd", "canvas-handle-fill": "#ffffff", "canvas-handle-border": "#767676", "canvas-guide": "#d13438", "canvas-text-sel": "rgba(15,108,189,.3)",
  },
  quiet: {
    ink: "#121212", "ink-muted": "#5d6068", bg: "#ffffff", "bg-subtle": "#f7f7fa", border: "#dcdee3",
    accent: "#121212", "accent-contrast": "#ffffff", sel: "#e6e7eb", highlight: "#d97706", "font-sans": SANS,
    ...TYPE_SCALE,
    radius: "2px", space: "8px", titlebar: "#ffffff", "titlebar-ink": "#121212", canvas: "#eceef2",
    ok: "#2e8b57", warn: "#b86e00", danger: "#c4262b", caret: "#000000",
    "canvas-select": "#0f6cbd", "canvas-handle-fill": "#ffffff", "canvas-handle-border": "#767676", "canvas-guide": "#d13438", "canvas-text-sel": "rgba(15,108,189,.3)",
  },
  dark: {
    ink: "#f2f2f5", "ink-muted": "#a4a7af", bg: "#161618", "bg-subtle": "#0b0b0c", border: "#2e2e31",
    accent: "#bd8c00", "accent-contrast": "#121212", sel: "#2a2a2e", highlight: "#f59e0b", "font-sans": SANS,
    ...TYPE_SCALE,
    radius: "2px", space: "8px", titlebar: "#161618", "titlebar-ink": "#f2f2f5", canvas: "#0b0b0c",
    ok: "#6fcf97", warn: "#f2c94c", danger: "#ff6b6b", caret: "#000000",
    "canvas-select": "#2f7fe0", "canvas-handle-fill": "#ffffff", "canvas-handle-border": "#767676", "canvas-guide": "#e5322d", "canvas-text-sel": "rgba(47,127,224,.38)",
  },
};

/**
 * The core editor chrome (ribbon, formula bar, sheet tabs, menus, dialogs) is rendered by the WASM core with its
 * own variables (`--surface`, `--ink`, ...) set inline. This sheet, adopted into the element's shadow root while a
 * theme is set, re-points them at the documented tokens (`!important` beats the inline values). With no `--nx-*`
 * token set each var falls back to the core's own default, so nothing changes. Chrome only: never the document.
 */
export const CORE_CHROME_CSS = `
.xve-ribbon{--surface:var(--nx-bg,#ffffff)!important;--chrome:var(--nx-bg-subtle,#f5f5f5)!important;--ink:var(--nx-ink,#444444)!important;--muted:var(--nx-ink-muted,#666666)!important;--line:var(--nx-border,#e1e1e1)!important;--xl:var(--nx-accent,#217346)!important;--accent-soft:var(--nx-sel,rgb(33 115 70 / 0.12))!important}
.chrome .b,.chrome .f,.chrome .t,.chrome .d,.chrome .oxe{border-bottom-color:var(--nx-border,#ddd);font-family:var(--nx-font-sans,system-ui,sans-serif);color:var(--nx-ink,currentcolor)}
.chrome .b,.chrome .f,.chrome .t,.chrome .oxe{background:var(--nx-bg-subtle,transparent)}
.chrome .d{background:var(--nx-bg-subtle,#f7f7f7)}
.chrome .b button,.chrome .f button,.chrome .t button,.chrome .oxe button,.chrome .xfb-save{background:var(--nx-bg,ButtonFace);color:var(--nx-ink,ButtonText);border:1px solid var(--nx-border,ButtonBorder);border-radius:var(--nx-radius,3px)}
.chrome .xve-ribbon [role=tab]{background:var(--nx-bg,ButtonFace);color:var(--nx-ink,ButtonText);border:1px solid var(--nx-border,ButtonBorder);border-radius:var(--nx-radius,3px)}
.chrome .t button[aria-current=true]{color:var(--nx-accent,ButtonText);border-color:var(--nx-accent,ButtonBorder)}
.chrome .f input,.chrome .xfb-field,.chrome .xfb-name{background:var(--nx-bg,#fff);color:var(--nx-ink,#252423);border-color:var(--nx-border,#c8c6c4)}
.chrome .xfb-field{border-color:transparent}.chrome .xfb-field:focus{border-color:var(--nx-accent,#c8c6c4)}
.chrome .xfb{background:var(--nx-bg,#fff);color:var(--nx-ink,#252423);border-bottom-color:var(--nx-border,#e1dfdd);font-family:var(--nx-font-sans,system-ui,sans-serif)}
.chrome .xfb-actions{border-left-color:var(--nx-border,#e1dfdd)}
.chrome .xfb-btn{background:transparent;border:0;color:inherit}
.chrome .xfb-caret{background:var(--nx-ink,#252423)}
`;

const norm = (k) => (k.startsWith("--nx-") ? k.slice(5) : k.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase()));

/** Resolve `'office'|'quiet'|'dark'|object|JSON string` to `{ name, vars }` (vars keyed by token, no prefix). */
export function resolveTheme(t) {
  if (typeof t === "string" && t.trim().startsWith("{")) t = JSON.parse(t);
  if (t == null || t === "") return { name: "", vars: {} };
  if (typeof t === "string") {
    if (!THEMES[t]) throw new Error(`nitro-xml: unknown theme "${t}" (use ${Object.keys(THEMES).join(", ")} or an object of --nx-* tokens)`);
    return { name: t, vars: THEMES[t] };
  }
  const vars = {};
  for (const [k, v] of Object.entries(t)) if (typeof v === "string" && v && !/[;}]/.test(v)) vars[norm(k)] = v;
  return { name: "custom", vars };
}

/**
 * Apply a theme to a host element (or the Office frame root): sets `data-theme` and the `--nx-*`
 * variables inline. An object theme sets only the tokens it names, on top of whatever the page's
 * CSS provides. Pass a falsy theme to clear. Returns the applied token map.
 */
export function applyTheme(el, theme) {
  for (const k of el._nxTheme || []) el.style.removeProperty("--nx-" + k);
  const { name, vars } = resolveTheme(theme);
  el._nxTheme = Object.keys(vars);
  for (const [k, v] of Object.entries(vars)) el.style.setProperty("--nx-" + k, v);
  if (name) el.setAttribute("data-theme", name);
  else el.removeAttribute("data-theme");
  const root = el.shadowRoot;
  if (root) {
    let st = root.querySelector("style[data-nitro-theme]");
    if (name && !st) {
      st = document.createElement("style");
      st.dataset.nitroTheme = "";
      st.textContent = CORE_CHROME_CSS;
      root.append(st);
    } else if (!name && st) st.remove();
  }
  return vars;
}
