// SPDX-License-Identifier: MIT
/**
 * Font loading helpers (lazy — excluded from the eager brotli budget).
 * loadFontsOnMainThread: main thread → FontFace + document.fonts.
 * loadFontsInWorker:     worker context → FontFace + self.fonts.
 */
import { _fd } from "../font-source.js";

/**
 * Normalise a font entry to { family, src, weight, style } or null.
 * src is a CSS font source string accepted by new FontFace(family, src, {...}).
 */
function normEntry(entry) {
  if (!entry || typeof entry !== "object") return null;
  // A face already resolved (a name mapping's copy, or a web font read from a stylesheet) passes as it is.
  if (entry.family && entry.src) return { family: entry.family, src: entry.src, weight: entry.weight || "normal", style: entry.style || "normal", ...(entry.unicodeRange ? { unicodeRange: entry.unicodeRange } : {}) };
  const { family, url, weight, style } = entry;
  if (!family || !url) return null;
  const s = String(url);
  // local() and url() are valid CSS font source strings as-is
  const src =
    s.startsWith("local(") || s.startsWith("url(") || s.startsWith("data:")
      ? s
      : `url("${s}")`;
  return { family, src, weight: weight || "normal", style: style || "normal" };
}

/**
 * Load a fonts array on the main thread using FontFace.
 * Returns serialized descriptors ({ family, src, weight, style }) for the worker.
 * stylesheet-URL strings (non-object entries) are injected as <link> elements.
 */
export async function lfm(fonts) {
  if (!fonts || !fonts.length) return [];
  const descriptors = [];
  try {
    return await loadEntries(fonts, descriptors);
  } finally {
    // A face added after it loaded fires no `loadingdone`; xlsx elements measure their font again when they hear this.
    if (descriptors.length && typeof document !== "undefined") document.dispatchEvent(new Event("nitro-host-fonts-loaded"));
  }
}

async function loadEntries(fonts, descriptors) {
  for (const entry of fonts) {
    if (typeof entry === "string") {
      await _loadStylesheet(entry);
      continue;
    }
    const norm = normEntry(entry);
    if (!norm) continue;
    if (typeof FontFace === "undefined") {
      descriptors.push(norm);
      continue;
    }
    try {
      const face = new FontFace(norm.family, norm.src, desc(norm));
      await face.load();
      if (typeof document !== "undefined" && document.fonts) document.fonts.add(face);
      descriptors.push(norm);
    } catch (e) {
      // Load failure is non-fatal — skip this face.
      if (typeof console !== "undefined") console.warn("[nitro-xml] font load:", norm.family, e);
    }
  }
  return descriptors;
}

function _loadStylesheet(href) {
  if (typeof document === "undefined" || !document.head) return Promise.resolve();
  const q = `link[rel="stylesheet"][href="${href}"]`;
  if (document.head.querySelector(q)) return Promise.resolve();
  return new Promise((resolve) => {
    const link = document.createElement("link");
    link.rel = "stylesheet";
    link.href = href;
    link.onload = resolve;
    link.onerror = resolve;
    document.head.appendChild(link);
  });
}

/**
 * Load serialized font descriptors inside a worker via self.fonts.
 * Called from worker.js via dynamic import to keep worker.js small.
 */
export async function lfw(fonts) {
  if (!fonts || !fonts.length || typeof FontFace === "undefined" || !self.fonts) return;
  for (const entry of fonts) {
    const f = normEntry(entry);
    if (!f) continue;
    try {
      const face = new FontFace(f.family, f.src, desc(f));
      await face.load();
      self.fonts.add(face);
    } catch (e) {
      // Non-fatal (the page falls back to another face), but the host hears of it through the asset error sink.
      // Rides the open progress channel: the host turns `warning` into an error event (load-url.js).
      self.postMessage({ type: "progress", phase: "fonts", warning: { code: "font_load_failed", message: `font ${f.family}: ${(e && e.message) || e}` } });
    }
  }
}

/** FontFace descriptors for a normalised entry. */
const desc = (n) => ({ weight: n.weight || "normal", style: n.style || "normal", ...(n.unicodeRange ? { unicodeRange: n.unicodeRange } : {}) });

const GOOGLE_CSS2 = "https://fonts.googleapis.com/css2";
const AXES = "ital,wght@0,400;0,700;1,400;1,700";
/** The CSS2 base a name mapping may read a web font from: only a `fontSource` the host set to a URL (a mirror or Google's own). */
export const remoteBase = (fontSource) => (typeof fontSource === "string" && /^(https?:)?\/\//i.test(fontSource) ? fontSource : null);
/** The CSS2 stylesheet URL for one family, as the engine builds it (spaces stay %20). */
export const css2Href = (base, family) => `${base}?family=${encodeURIComponent(`${family}:${AXES}`)}&display=swap`;

/**
 * The faces in a CSS2 stylesheet: one `{ src, weight, style, unicodeRange? }` per `@font-face` block with a `url(...)`
 * source. Anything else in the sheet is ignored.
 */
export function parseFontFaces(css) {
  const out = [];
  for (const m of String(css || "").matchAll(/@font-face\s*\{([^}]*)\}/gi)) {
    const get = (p) => {
      const r = new RegExp(`(?:^|;)\\s*${p}\\s*:\\s*([^;]+)`, "i").exec(m[1]);
      return r ? r[1].trim() : "";
    };
    const src = get("src");
    if (!/url\(/i.test(src)) continue;
    const range = get("unicode-range");
    out.push({ src, weight: get("font-weight") || "normal", style: get("font-style") || "normal", ...(range ? { unicodeRange: range } : {}) });
  }
  return out;
}

const sheets = new Map(); // CSS2 URL → Promise of its faces, so a family is read once per page
function webFaces(base, family) {
  const href = css2Href(base, family);
  if (!sheets.has(href)) {
    sheets.set(
      href,
      typeof fetch !== "function"
        ? Promise.resolve([])
        : fetch(href)
            .then((r) => (r.ok ? r.text() : ""))
            .then(parseFontFaces, (e) => {
              // The next name in `use` (or the device's font) is used; the host sees why in the console.
              if (typeof console !== "undefined") console.warn("[nitro-xml] font mapping:", family, e);
              return [];
            }),
    );
  }
  return sheets.get(href);
}

/** A family name as a CSS `local()` argument (quotes and backslashes cannot end the string early). */
const localSrc = (name) => `local("${String(name).replace(/["\\]/g, "")}")`;
const same = (a, b) => String(a).trim().toLowerCase() === String(b).trim().toLowerCase();

/**
 * Turn name mappings (`{ family, use }`) into faces, and keep every other entry as it is. `use` is a family or a list of
 * them, tried in order: another entry of this list with that family (its files, every weight); a web font read from
 * `fontSource` when the host set it to a CSS2 URL; else the fonts installed on the device (`local()`).
 * Text the document sets in `family` is then drawn and measured in that font, in every format.
 */
export async function expandFonts(fonts, fontSource) {
  if (!fonts || !fonts.some((e) => e && typeof e === "object" && e.use)) return fonts;
  const out = fonts.filter((e) => !(e && typeof e === "object" && e.use));
  const base = remoteBase(fontSource);
  for (const a of fonts) {
    if (!(a && typeof a === "object" && a.use && a.family)) continue;
    const names = (Array.isArray(a.use) ? a.use : [a.use]).map(String).filter((n) => n.trim());
    let faces = [];
    for (const n of names) {
      faces = out.filter((e) => e && typeof e === "object" && (e.url || e.src) && !e.use && same(e.family, n)).map((e) => ({ ...e, family: a.family }));
      if (faces.length) break;
    }
    if (!faces.length && base) {
      for (const n of names) {
        faces = (await webFaces(base, n)).map((f) => ({ ...f, family: a.family }));
        if (faces.length) break;
      }
    }
    if (!faces.length && names.length) faces = [{ family: a.family, src: names.map(localSrc).join(", ") }];
    out.push(...faces);
  }
  return out;
}

let fitting = null;
/** Resolves once the page's faces are in: Calibri's stand-in (calibri-fit.js) and any `@font-face` text on the page asked for. */
export async function fontsIn() {
  await fitting;
  if (typeof document !== "undefined") await document.fonts?.ready;
}

/** Prepare fonts + serializable fontSource for WorkerDocument._openBytes (main thread). */
export async function prep(fonts, fontSource) {
  // Name mappings resolve here, once, so the worker gets plain faces (and the `{limits}` entry) to load.
  const f = await expandFonts(fonts ?? _fd.f, fontSource);
  const s = typeof fontSource == "function" || fontSource == "page" ? "off" : fontSource;
  if (f?.length) await lfm(f);
  // Beside the open, never in its way: text laid out before the face is there is laid out again with it.
  if (typeof document !== "undefined" && (fontSource === false || fontSource === "off")) {
    const fit = import("./calibri-fit.js").then((m) => m.fitCalibri(f, fontSource));
    fitting = Promise.all([fitting, fit.catch((e) => console.warn("[nitro-xml] fallback font width:", e))]);
  }
  return [f, s];
}

/** Load fonts from an open-message in the worker context. */
// The first frame's chunk: fetched while the document opens rather than after it. A failure here is reported
// when frame-build is imported for the first frame.
const later = () => {/* see above */};
export async function wof(msg) {
  import("./frame-build.js").catch(later);
  // Host limits arrive as a `{limits}` entry in the fonts array (see load-url.js).
  const lim = msg.fonts?.find((f) => f && f.limits);
  if (lim) (await (await import("../bootstrap.js")).initCore()).glue.setLimits(JSON.stringify(lim.limits));
  if (msg.fonts?.length) await lfw(msg.fonts);
}
