// SPDX-License-Identifier: MIT
/** Chrome theme helpers. See docs/theme.md. */

export type NitroThemePreset = "office" | "quiet" | "dark";

/**
 * A theme value for `el.theme`: a preset name, `"auto"` (office, or dark while the OS asks for a dark
 * scheme, following changes live), or an object of tokens. Keys may be `--nx-accent`, `accent` or `fontSans`.
 * `extends` names the preset the object's tokens are laid over.
 */
export type NitroTheme = NitroThemePreset | "auto" | ({ extends?: NitroThemePreset } & Record<string, string | undefined>);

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
