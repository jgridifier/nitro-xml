// SPDX-License-Identifier: MIT
/** Chrome theme helpers. See docs/theme.md. */

export type NitroThemePreset = "office" | "quiet" | "dark";

/** Every documented chrome token, without the `--nx-` prefix (kept equal to `TOKENS` by a test). */
export type NitroThemeToken =
  "ink" | "ink-muted" | "bg" | "bg-subtle" | "border" | "accent" | "accent-contrast" | "sel"
  | "highlight" | "font-sans" | "font-mono" | "text-xs" | "text-sm" | "text-md" | "text-lg" | "radius"
  | "space" | "titlebar" | "titlebar-ink" | "canvas" | "ok" | "warn" | "danger" | "caret"
  | "canvas-select" | "canvas-handle-fill" | "canvas-handle-border" | "canvas-guide"
  | "canvas-text-sel" | "canvas-halo" | "sp-1" | "sp-2" | "sp-3" | "sp-4" | "sp-5" | "sp-6" | "sp-7"
  | "sp-8" | "radius-sm" | "radius-lg" | "radius-full" | "text-xl" | "lh-tight" | "lh" | "w-regular"
  | "w-semibold" | "surface-1" | "surface-2" | "surface-3" | "ink-disabled" | "border-strong" | "hover"
  | "pressed" | "checked" | "accent-hover" | "accent-pressed" | "focus" | "focus-inner" | "elev-1"
  | "elev-2" | "elev-3" | "elev-4" | "scrim" | "dur-1" | "dur-2" | "dur-3" | "dur-4" | "ease"
  | "ease-out" | "ease-in" | "icon" | "icon-accent" | "icon-stroke"
  | "scheme";
type Camel<S extends string> = S extends `${infer H}-${infer T}` ? `${H}${Capitalize<Camel<T>>}` : S;
/** Token keys an object theme may use: `accent`, `--nx-accent` or camelCase `fontSans` (numbered tokens such as `sp-2` have no camelCase form). Other keys are still accepted. */
export type NitroThemeTokens = { [K in NitroThemeToken | `--nx-${NitroThemeToken}` | Camel<Exclude<NitroThemeToken, `${string}-${number}`>>]?: string };

/**
 * A theme value for `el.theme`: a preset name, `"auto"` (office, or dark while the OS asks for a dark
 * scheme, following changes live), or an object of tokens. Keys may be `--nx-accent`, `accent` or `fontSans`.
 * `extends` names the preset the object's tokens are laid over.
 */
export type NitroTheme = NitroThemePreset | "auto" | ({ extends?: NitroThemePreset } & NitroThemeTokens & Record<string, string | undefined>);

export interface NitroCreateThemeOptions {
  /** Brand colour, `#rgb` or `#rrggbb`. */
  accent: string;
  mode?: "light" | "dark";
  /** Text colour; default near-black, or near-white in dark mode. */
  ink?: string;
  /** Ribbon and panel surface; default white, or near-black in dark mode. */
  bg?: string;
  /** CSS font-family for the chrome. */
  font?: string;
  /** Control corner radius in px (menus and dialogs get +2). */
  radius?: number | string;
  /** `compact` tightens the 4 px spacing grid to a 3 px one. */
  density?: "comfortable" | "compact";
  /** Title bar fill: the page surface (default) or the accent. */
  titlebar?: "accent" | "surface";
}

/**
 * A complete chrome theme from a brand colour. Text on the accent, muted text, control outlines and the
 * focus ring are adjusted to keep WCAG contrast (4.5:1 text, 3:1 non-text). Returns a `NitroTheme` object.
 */
export function createTheme(opts: NitroCreateThemeOptions): { extends: NitroThemePreset } & Record<string, string>;
/** The file's own Office theme, as `el.getDocumentTheme()` returns it (`null` when the file has none). */
export interface NitroDocumentTheme {
  name: string | null;
  /** `#RRGGBB` per slot: dk1, lt1, dk2, lt2, accent1..accent6, hlink, folHlink (slots the file lacks are absent). */
  colors: Partial<Record<"dk1" | "lt1" | "dk2" | "lt2" | "accent1" | "accent2" | "accent3" | "accent4" | "accent5" | "accent6" | "hlink" | "folHlink", string>>;
  /** Latin typefaces: heading (major) and body (minor). */
  fonts: { heading: string | null; body: string | null };
}
/**
 * Chrome that matches the open file: accent from the first readable accent1..6, the body font, and in light
 * mode the theme's lt1/dk1 as background and text. Options you pass win; `null` gives plain `createTheme`.
 * `el.theme = themeFromDocument(await el.getDocumentTheme())`.
 */
export function themeFromDocument(
  doc: NitroDocumentTheme | null,
  opts?: Partial<NitroCreateThemeOptions>,
): { extends: NitroThemePreset } & Record<string, string>;
/** WCAG 2 contrast ratio of two `#rrggbb` colours, from 1 to 21. */
export function contrastRatio(a: string, b: string): number;
export function resolveTheme(theme: NitroTheme | string | null | undefined): { name: string; vars: Record<string, string> };
export const THEMES: Record<NitroThemePreset, Record<string, string>>;
/** Every documented token name, without the `--nx-` prefix. */
export const TOKENS: string[];

/** The ten names Word's and Excel's Font box lists when nothing else is set. */
export const DEFAULT_FONT_NAMES: readonly string[];
/**
 * The names every element's font pickers list (Font box, its list, PowerPoint's All Fonts, Excel's Format Cells) when
 * the element sets no `fontNames`. An array replaces the list; a function gets the default list and returns one;
 * `null` puts the default back. See docs/fonts.md.
 */
export function setDefaultFontNames(names: string[] | ((defaults: string[]) => string[]) | null): void;
