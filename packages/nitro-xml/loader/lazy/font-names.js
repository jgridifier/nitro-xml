// SPDX-License-Identifier: MIT
// The font names the pickers offer (the Font box list in Word and Excel, PowerPoint's All Fonts, Excel's Format Cells).
// A host sets them with `el.fontNames`, or for every element with `setDefaultFontNames()` (exported from "nitro-xml/theme",
// so the eager loader stays its size): an array replaces the list, a function gets the default list and returns the one
// to show. With neither, the list is the default plus every family in `fonts`.
import { _fd } from "../font-source.js";

/** The ten names Word and Excel list when the host sets none (PowerPoint keeps its longer list). */
export const DEFAULT_FONT_NAMES = ["Calibri", "Arial", "Times New Roman", "Courier New", "Verdana", "Georgia", "Cambria", "Tahoma", "Segoe UI", "Consolas"];

/** The names every element's pickers list when it sets no `fontNames` of its own; `null` puts the default back. */
export function setDefaultFontNames(names) {
  if (names == null) delete _fd.n;
  else _fd.n = names;
}

/** A usable font name: trimmed text, 1 to 64 characters, no control characters (the engine refuses the rest). */
export function cleanFontName(v) {
  if (typeof v !== "string") return "";
  const s = v.trim();
  // eslint-disable-next-line no-control-regex
  return s && s.length <= 64 && !/[\u0000-\u001f\u007f]/.test(s) ? s : "";
}

/** Names in order, each once (case-insensitive, the first spelling wins), unusable ones dropped. */
export function uniqueFontNames(list) {
  const seen = new Map();
  for (const v of list || []) {
    const s = cleanFontName(v);
    if (s && !seen.has(s.toLowerCase())) seen.set(s.toLowerCase(), s);
  }
  return [...seen.values()];
}

/** The families a `fonts` list makes available: file entries and name mappings (`{ family, use }`). */
export function fontFamiliesIn(fonts) {
  return uniqueFontNames((fonts || []).filter((f) => f && typeof f === "object" && (f.url || f.use)).map((f) => f.family));
}

/**
 * The names a picker on `el` lists. `defaults` is that picker's own list.
 * @param {{ fontNames?: string[] | ((defaults: string[]) => string[]) | null, fonts?: unknown[] | null } | null} el
 */
export function fontNamesFor(el, defaults = DEFAULT_FONT_NAMES) {
  const set = el && el.fontNames != null ? el.fontNames : _fd.n;
  if (Array.isArray(set)) return uniqueFontNames(set);
  if (typeof set === "function") {
    try {
      const got = set(defaults.slice());
      if (Array.isArray(got)) return uniqueFontNames(got);
    } catch (e) {
      if (typeof console !== "undefined") console.warn("[nitro-xml] fontNames:", e);
    }
    return uniqueFontNames(defaults);
  }
  return uniqueFontNames([...defaults, ...fontFamiliesIn((el && el.fonts) ?? _fd.f)]);
}
