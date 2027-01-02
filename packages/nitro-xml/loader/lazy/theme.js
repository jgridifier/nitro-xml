// SPDX-License-Identifier: MIT
// Chrome theme: `--nx-*` custom properties on the host element. Loaded by dynamic import() when a
// theme is requested (attribute/property/mount option); lives under loader/lazy/ so it never counts
// toward the first-load budget. Themes restyle chrome only; the paint canvas stays document-faithful.

/** Tokens added by the design-token foundation (docs/theme.md "Design tokens v2"); every preset must define each. */
export const NEW_TOKENS = [
  "sp-1", "sp-2", "sp-3", "sp-4", "sp-5", "sp-6", "sp-7", "sp-8",
  "radius-sm", "radius-lg", "radius-full",
  "text-xl", "lh-tight", "lh", "w-regular", "w-semibold",
  "surface-1", "surface-2", "surface-3", "ink-disabled", "border-strong",
  "hover", "pressed", "checked", "accent-hover", "accent-pressed", "focus", "focus-inner",
  "elev-1", "elev-2", "elev-3", "elev-4", "scrim",
  "dur-1", "dur-2", "dur-3", "dur-4", "ease", "ease-out", "ease-in",
  "icon", "icon-accent", "icon-stroke", "scheme",
];

/** Documented token names (without the `--nx-` prefix). See docs/theme.md. */
export const TOKENS = [
  "ink", "ink-muted", "bg", "bg-subtle", "border", "accent", "accent-contrast", "sel",
  "highlight", "font-sans", "font-mono", "text-xs", "text-sm", "text-md", "text-lg",
  "radius", "space", "titlebar", "titlebar-ink", "canvas", "ok", "warn", "danger", "caret",
  "canvas-select", "canvas-handle-fill", "canvas-handle-border", "canvas-guide", "canvas-text-sel", "canvas-halo",
  ...NEW_TOKENS,
];

const SANS = 'Inter,"Segoe UI Variable Text","Segoe UI",system-ui,-apple-system,"Helvetica Neue",Arial,sans-serif';
const MONO = 'ui-monospace,"SFMono-Regular",Menlo,Consolas,monospace';
const TYPE_SCALE = {
  "font-mono": MONO,
  "text-xs": "11px",
  "text-sm": "12px",
  "text-md": "13px",
  "text-lg": "18px",
  "text-xl": "20px",
  "lh-tight": "1.25", lh: "1.35", "w-regular": "400", "w-semibold": "600",
};
// 4 px grid derived from --nx-space (8px): a host that changes the base unit rescales the whole ramp.
const SPACING = Object.fromEntries([0.25, 0.5, 0.75, 1, 1.5, 2, 3, 4].map((m, i) => ["sp-" + (i + 1), `calc(var(--nx-space,8px) * ${m})`]));
const ACC = "var(--nx-accent,var(--acc,#185abd))";
const SHARED = {
  ...SPACING,
  "radius-sm": "2px", "radius-full": "999px",
  // Derived states: the office values are what the chrome computed before the tokens existed.
  hover: "color-mix(in srgb,var(--nx-ink,#242424) 8%,var(--nx-bg,#fff))",
  pressed: `color-mix(in srgb,var(--nx-hover) 70%,${ACC})`,
  "accent-hover": `color-mix(in srgb,${ACC} 88%,#000)`,
  "accent-pressed": `color-mix(in srgb,${ACC} 80%,#000)`,
  focus: ACC,
  // Elevation: the soft popup shadow stays the office look; 2 and 4 are the Fluent-like tooltip and dialog steps.
  "elev-1": "0 1px 2px color-mix(in srgb,var(--nx-ink,#242424) 16%,transparent)",
  "elev-2": "0 0 2px rgba(0,0,0,.12),0 2px 4px rgba(0,0,0,.14)",
  "elev-3": "0 8px 24px rgba(0,0,0,.22)",
  "elev-4": "0 8px 24px rgba(0,0,0,.28)",
  scrim: "rgba(0,0,0,.25)",
  // Motion: fast for hover and press, medium for menus and panels. Fluent decelerate in, accelerate out.
  "dur-1": "80ms", "dur-2": "150ms", "dur-3": "200ms", "dur-4": "300ms",
  ease: "cubic-bezier(.33,0,.67,1)", "ease-out": "cubic-bezier(.1,.9,.2,1)", "ease-in": "cubic-bezier(.9,.1,1,.2)",
  // Ribbon, toolbar and menu icons: line colour, second colour, and line width in px at any icon size.
  icon: "var(--nx-ink)", "icon-accent": ACC, "icon-stroke": "1.25",
  // What the browser draws itself (checkboxes, select arrows, scrollbars): light or dark.
  scheme: "light",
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
    "canvas-select": "#5f5f5f", "canvas-halo": "#ffffff", "canvas-handle-fill": "#ffffff", "canvas-handle-border": "#767676", "canvas-guide": "#d13438", "canvas-text-sel": "rgba(15,108,189,.3)",
    ...SHARED, "radius-lg": "6px", "surface-1": "#ffffff", "surface-2": "#ffffff", "surface-3": "#ffffff",
    "ink-disabled": "#a19f9d", "border-strong": "#8a8886", checked: "var(--nx-sel)", "focus-inner": "#ffffff",
  },
  quiet: {
    ink: "#121212", "ink-muted": "#5d6068", bg: "#ffffff", "bg-subtle": "#f7f7fa", border: "#dcdee3",
    accent: "#121212", "accent-contrast": "#ffffff", sel: "#e6e7eb", highlight: "#d97706", "font-sans": SANS,
    ...TYPE_SCALE,
    radius: "2px", space: "8px", titlebar: "#ffffff", "titlebar-ink": "#121212", canvas: "#eceef2",
    ok: "#2e8b57", warn: "#b86e00", danger: "#c4262b", caret: "#000000",
    "canvas-select": "#0f6cbd", "canvas-handle-fill": "#ffffff", "canvas-handle-border": "#767676", "canvas-guide": "#d13438", "canvas-text-sel": "rgba(15,108,189,.3)",
    ...SHARED, "radius-lg": "4px", "surface-1": "#ffffff", "surface-2": "#ffffff", "surface-3": "#ffffff",
    "ink-disabled": "#a3a6ad", "border-strong": "#8a8d94", checked: "var(--nx-sel)", "focus-inner": "#ffffff",
  },
  dark: {
    ink: "#f2f2f5", "ink-muted": "#a4a7af", bg: "#161618", "bg-subtle": "#0b0b0c", border: "#2e2e31",
    accent: "#bd8c00", "accent-contrast": "#121212", sel: "#2a2a2e", highlight: "#f59e0b", "font-sans": SANS,
    ...TYPE_SCALE,
    radius: "2px", space: "8px", titlebar: "#161618", "titlebar-ink": "#f2f2f5", canvas: "#0b0b0c",
    ok: "#6fcf97", warn: "#f2c94c", danger: "#ff6b6b", caret: "#000000",
    "canvas-select": "#2f7fe0", "canvas-handle-fill": "#ffffff", "canvas-handle-border": "#767676", "canvas-guide": "#e5322d", "canvas-text-sel": "rgba(47,127,224,.38)",
    ...SHARED, scheme: "dark", "radius-lg": "4px", "surface-1": "#161618", "surface-2": "#161618", "surface-3": "#161618",
    "ink-disabled": "#6b6b6b", "border-strong": "#8a8a8a", checked: "var(--nx-sel)", "focus-inner": "#161618",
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

const darkScheme = () => typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches;

/**
 * Resolve `'office'|'quiet'|'dark'|'auto'|object|JSON string` to `{ name, vars }` (vars keyed by token, no
 * prefix). `auto` is `office`, or `dark` while the OS asks for a dark scheme. An object may name a preset
 * in `extends` (`{ extends: "dark", accent: "#0b6e4f" }`): its tokens are the base and the object's win.
 */
export function resolveTheme(t) {
  if (typeof t === "string" && t.trim().startsWith("{")) t = JSON.parse(t);
  if (t == null || t === "") return { name: "", vars: {} };
  if (t === "auto") return { name: "auto", vars: THEMES[darkScheme() ? "dark" : "office"] };
  if (typeof t === "string") {
    if (!THEMES[t]) throw new Error(`nitro-xml: unknown theme "${t}" (use ${Object.keys(THEMES).join(", ")}, auto or an object of --nx-* tokens)`);
    return { name: t, vars: THEMES[t] };
  }
  const base = t.extends;
  if (base !== undefined && !THEMES[base]) throw new Error(`nitro-xml: theme extends unknown preset "${base}" (use ${Object.keys(THEMES).join(", ")})`);
  const vars = base ? { ...THEMES[base] } : {};
  for (const [k, v] of Object.entries(t)) if (k !== "extends" && typeof v === "string" && v && !/[;}]/.test(v)) vars[norm(k)] = v;
  return { name: "custom", vars };
}

// ---------- createTheme: a whole chrome theme from a brand colour ----------

function rgb(hex) {
  const m = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(String(hex).trim());
  if (!m) throw new Error(`nitro-xml: createTheme needs #rgb or #rrggbb colours, got "${hex}"`);
  const h = m[1].length === 3 ? [...m[1]].map((c) => c + c).join("") : m[1];
  return [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16));
}
const toHex = (c) => "#" + c.map((v) => Math.round(Math.min(255, Math.max(0, v))).toString(16).padStart(2, "0")).join("");
const mixRgb = (a, b, t) => a.map((v, i) => v + (b[i] - v) * t);
const lum = (c) => {
  const [r, g, b] = c.map((v) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
/** WCAG contrast ratio of two `#rrggbb` colours (1 to 21). */
export function contrastRatio(a, b) {
  const [x, y] = [lum(rgb(a)), lum(rgb(b))].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}
/** `c` moved toward `toward` until it has `min` contrast on `bg` (or as close as it gets). */
function ensureContrast(c, bg, min, toward) {
  let cur = rgb(c);
  for (let i = 0; i < 20 && contrastRatio(toHex(cur), bg) < min; i++) cur = mixRgb(cur, rgb(toward), 0.15);
  return toHex(cur);
}

/**
 * A complete chrome theme from a few choices, for `el.theme`, `mountOffice({ theme })` or React's `theme` prop.
 * Text on the accent, the focus ring and muted text are picked to keep WCAG contrast (4.5:1 for text, 3:1 for
 * the ring). Document paint is never themed.
 *
 * @param {{ accent: string, mode?: "light"|"dark", ink?: string, bg?: string, font?: string,
 *   radius?: number|string, density?: "comfortable"|"compact", titlebar?: "accent"|"surface" }} o
 */
export function createTheme(o = {}) {
  const dark = o.mode === "dark";
  const accent = toHex(rgb(o.accent || (dark ? "#4c9aff" : "#185abd")));
  const bg = toHex(rgb(o.bg || (dark ? "#161618" : "#ffffff")));
  const ink = toHex(rgb(o.ink || (dark ? "#f2f2f5" : "#1f1f1f")));
  const B = rgb(bg), I = rgb(ink);
  const shade = (t) => toHex(mixRgb(B, I, t));
  const onAccent = contrastRatio("#ffffff", accent) >= contrastRatio("#121212", accent) ? "#ffffff" : "#121212";
  const subtle = dark ? toHex(mixRgb(B, [0, 0, 0], 0.45)) : shade(0.035);
  const focus = ensureContrast(accent, bg, 3, ink);
  const t = {
    extends: dark ? "dark" : "quiet",
    accent, "accent-contrast": onAccent, ink, bg, "bg-subtle": subtle,
    "ink-muted": ensureContrast(shade(0.62), bg, 4.5, ink),
    "ink-disabled": shade(0.4),
    border: shade(dark ? 0.16 : 0.12), "border-strong": ensureContrast(shade(0.45), bg, 3, ink),
    sel: toHex(mixRgb(B, rgb(accent), dark ? 0.28 : 0.14)),
    "surface-1": bg, "surface-2": dark ? shade(0.05) : bg, "surface-3": dark ? shade(0.08) : bg,
    canvas: dark ? toHex(mixRgb(B, [0, 0, 0], 0.5)) : shade(0.07),
    focus, "focus-inner": bg,
    titlebar: o.titlebar === "accent" ? accent : bg, "titlebar-ink": o.titlebar === "accent" ? onAccent : ink,
  };
  if (o.font) t["font-sans"] = String(o.font);
  if (o.radius !== undefined) {
    const r = typeof o.radius === "number" ? o.radius : parseFloat(o.radius);
    if (Number.isFinite(r) && r >= 0) Object.assign(t, { radius: `${r}px`, "radius-sm": `${Math.min(r, 2)}px`, "radius-lg": `${r + 2}px` });
  }
  if (o.density === "compact") t.space = "6px";
  return t;
}

/**
 * A chrome theme that matches the open file's own Office theme: pass what `el.getDocumentTheme()`
 * returned. The accent is the first of accent1..accent6 that stays readable on the background
 * (3:1), the font is the theme's body font, and in light mode the background and text are the
 * theme's lt1/dk1 when they contrast well (7:1). Any `createTheme` option you pass wins. A file
 * with no theme (`null`) gives the plain `createTheme` result.
 *
 * @param {{ colors?: Record<string,string>, fonts?: { heading?: string|null, body?: string|null } } | null} doc
 * @param {Parameters<typeof createTheme>[0] | {}} [o]
 */
export function themeFromDocument(doc, o = {}) {
  const c = (doc && doc.colors) || {};
  const ok = (h) => typeof h === "string" && /^#[0-9a-f]{6}$/i.test(h);
  const dark = o.mode === "dark";
  const pick = {};
  if (!dark && ok(c.lt1) && ok(c.dk1) && contrastRatio(c.lt1, c.dk1) >= 7) Object.assign(pick, { bg: c.lt1, ink: c.dk1 });
  const bg = o.bg || pick.bg || (dark ? "#161618" : "#ffffff");
  const accents = ["accent1", "accent2", "accent3", "accent4", "accent5", "accent6"].map((k) => c[k]).filter(ok);
  if (accents.length) {
    pick.accent = accents.find((a) => contrastRatio(a, bg) >= 3) || accents.reduce((a, b) => (contrastRatio(b, bg) > contrastRatio(a, bg) ? b : a));
  }
  const body = doc && doc.fonts && typeof doc.fonts.body === "string" ? doc.fonts.body.replace(/["';{}\\<>]/g, "").trim() : "";
  if (body) pick.font = `"${body}", system-ui, sans-serif`;
  const out = {};
  for (const [k, v] of Object.entries(o)) if (v !== undefined) out[k] = v;
  return createTheme({ ...pick, ...out });
}

/**
 * Apply a theme to a host element (or the Office frame root): sets `data-theme` and the `--nx-*`
 * variables inline. An object theme sets only the tokens it names, on top of whatever the page's
 * CSS provides. Pass a falsy theme to clear. Returns the applied token map.
 */
export function applyTheme(el, theme) {
  if (el._nxAutoOff) el._nxAutoOff();
  el._nxAutoOff = null;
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
  // The Office frame the element draws around itself (office-frame.js) wears the same theme.
  if (el._officeFrame) el._officeFrame.setTheme(theme);
  if (theme === "auto" && typeof matchMedia === "function") {
    // Follow the OS colour scheme live; the next applyTheme (any theme, or none) removes the listener.
    const mq = matchMedia("(prefers-color-scheme: dark)");
    const on = () => applyTheme(el, "auto");
    mq.addEventListener("change", on);
    el._nxAutoOff = () => mq.removeEventListener("change", on);
  }
  return vars;
}
