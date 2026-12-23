// SPDX-License-Identifier: MIT
// PowerPoint's Font list (#1214): the list under the Font box shows "Theme Fonts" first (the presentation theme's
// Headings and Body faces, named "<Face> (Headings)" and "<Face> (Body)"), then "Recently Used Fonts" (this session, hidden
// while empty), then "All Fonts": every face the slides name plus the common Office faces, de-duplicated and sorted. Each
// entry is drawn in its own face. Typing in the box filters the list and completes the first face that starts with what
// was typed; Enter applies the box. The theme and the faces the slides use come from the engine (shell read `pptx-fonts`);
// the installed fonts are never asked for (no Local Font Access, no permission prompt), so a face that is not installed
// previews in the fallback face. A pick sends the face name through the box, as typing it would; a Theme Fonts pick
// sends the theme reference (`+mj-lt` / `+mn-lt`), as PowerPoint stores it, so the text follows a later theme change
// (#1245). The box shows the theme's face for such runs, and the engine names the reference (`data-pfontref`), which
// marks the Theme Fonts entry as current.

import { hostRead } from "../s.js";
import { fontNamesFor } from "../font-names.js";

/** Common Office faces, offered whether or not the deck uses them. */
export const OFFICE_FONTS = [
  "Aptos",
  "Aptos Display",
  "Aptos Narrow",
  "Arial",
  "Arial Black",
  "Arial Narrow",
  "Bahnschrift",
  "Book Antiqua",
  "Bookman Old Style",
  "Calibri",
  "Calibri Light",
  "Cambria",
  "Candara",
  "Century Gothic",
  "Comic Sans MS",
  "Consolas",
  "Constantia",
  "Corbel",
  "Courier New",
  "Franklin Gothic Book",
  "Franklin Gothic Medium",
  "Garamond",
  "Georgia",
  "Gill Sans MT",
  "Impact",
  "Lucida Console",
  "Lucida Sans Unicode",
  "Microsoft Sans Serif",
  "Palatino Linotype",
  "Rockwell",
  "Segoe UI",
  "Segoe UI Light",
  "Segoe UI Semibold",
  "Tahoma",
  "Times New Roman",
  "Trebuchet MS",
  "Verdana",
];
const RECENT_MAX = 5;
/** Faces picked or typed this session, newest first. Module scope: the session, not a document. */
const recent = [];

const byName = (a, b) => a.localeCompare(b, "en", { sensitivity: "base" }) || (a < b ? -1 : a > b ? 1 : 0);

/**
 * The list's three sections from the engine's read: `{ theme: [{ face, label }], used: string[] }` and the session's
 * recent faces. Pure, so it is checked without a browser.
 * @param {{ major: string | null, minor: string | null, used: string[] }} r
 * @param {string[]} recentFaces
 * @param {string} [query] filter: entries whose face contains it, case-insensitively
 */
/** `names`: the faces All Fonts offers beside the deck's own (the host's `fontNames`, else OFFICE_FONTS). */
export function fontSections(r, recentFaces, query = "", names = OFFICE_FONTS) {
  const theme = [];
  if (r.major) theme.push({ face: r.major, label: `${r.major} (Headings)`, ref: "+mj-lt" });
  if (r.minor) theme.push({ face: r.minor, label: `${r.minor} (Body)`, ref: "+mn-lt" });
  const all = new Map();
  // The deck's own spelling wins over the curated one.
  for (const face of [...r.used, ...names, ...theme.map((t) => t.face)]) {
    const key = face.toLowerCase();
    if (!all.has(key)) all.set(key, face);
  }
  const q = query.trim().toLowerCase();
  const keep = (face) => !q || face.toLowerCase().includes(q);
  return {
    theme: theme.filter((t) => keep(t.face)),
    recent: recentFaces.filter(keep),
    all: [...all.values()].sort(byName).filter(keep),
  };
}

/**
 * Whether a list entry is the selection's current font. A run that stores a theme reference marks the Theme Fonts entry
 * for that reference (Headings for `+mj-*`, Body for `+mn-*`); a run that names a face marks that face's entries
 * outside Theme Fonts, as PowerPoint does. Pure.
 * @param {{ face: string, group: string, ref?: string }} entry
 * @param {{ face: string, ref: string }} cur  the engine's `data-pfont` / `data-pfontref`
 */
export function isCurrentEntry(entry, cur) {
  const ref = (cur.ref || "").toLowerCase();
  if (ref.startsWith("+")) return entry.group === "theme" && !!entry.ref && entry.ref.slice(0, 4) === ref.slice(0, 4);
  return entry.group !== "theme" && !!cur.face && entry.face.toLowerCase() === cur.face.toLowerCase();
}

/** The first face that starts with `typed` (case-insensitive), searching the sections in list order. */
export function completeFace(sections, typed) {
  const q = typed.toLowerCase();
  if (!q) return null;
  const faces = [...sections.theme.map((t) => t.face), ...sections.recent, ...sections.all];
  return faces.find((f) => f.toLowerCase().startsWith(q)) || null;
}

/**
 * @param {{ root: HTMLElement, el: any, ch: () => Element | null, boxes: () => any,
 *   refocus: () => void, fail: (e: unknown) => void }} o  `boxes()`: the font-box.js controller
 */
export function attachFontList(o) {
  const pop = document.createElement("div");
  // `dm` keeps keys and presses in it away from the document; `flm` is this list.
  pop.className = "dm flm";
  pop.setAttribute("role", "menu");
  pop.setAttribute("aria-label", "Font");
  pop.hidden = true;
  pop.dataset.testid = "font-list";
  o.root.append(pop);
  let opener = null; // the list button beside the box
  let read = null; // the engine's read for this opening
  let sections = null;
  let opening = null; // the open in flight or done for `opener`

  const input = () => o.root.querySelector('input.fbi[data-box="font"]');
  const current = () => {
    const s = o.ch() && o.ch().querySelector("[data-pfont]");
    return { face: s ? s.dataset.pfont || "" : "", ref: s ? s.dataset.pfontref || "" : "" };
  };

  function entry(face, label, group, ref) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "fli";
    b.tabIndex = -1;
    b.setAttribute("role", "menuitem");
    b.setAttribute("aria-label", label);
    b.title = label;
    b.dataset.face = face;
    b.dataset.group = group;
    if (ref) b.dataset.ref = ref;
    b.style.fontFamily = `${JSON.stringify(face)}, sans-serif`;
    b.textContent = label;
    if (isCurrentEntry({ face, group, ref }, current())) b.dataset.current = "1";
    return b;
  }
  function group(name, entries) {
    if (!entries.length) return null;
    const g = document.createElement("div");
    g.setAttribute("role", "group");
    g.setAttribute("aria-label", name);
    const h = document.createElement("div");
    h.className = "flm-h";
    h.setAttribute("aria-hidden", "true");
    h.textContent = name;
    g.append(h, ...entries);
    return g;
  }
  function render(query) {
    sections = fontSections(read, recent, query, fontNamesFor(o.el, OFFICE_FONTS));
    const parts = [
      group("Theme Fonts", sections.theme.map((t) => entry(t.face, t.label, "theme", t.ref))),
      group("Recently Used Fonts", sections.recent.map((f) => entry(f, f, "recent"))),
      group("All Fonts", sections.all.map((f) => entry(f, f, "all"))),
    ].filter(Boolean);
    pop.replaceChildren(...parts);
    if (!parts.length) {
      const none = document.createElement("div");
      none.className = "flm-h";
      none.textContent = "No matching fonts";
      pop.append(none);
    }
  }
  const entries = () => [...pop.querySelectorAll("button.fli")];

  /** Read what the deck says, once per opening: the theme faces and the faces on the slides. */
  async function load() {
    read = await hostRead(o.el, "pptx-fonts", "");
    if (!read || !Array.isArray(read.used)) throw new Error("the font list read returned no faces");
  }
  function place(btn) {
    const r = (btn.closest(".fb") || btn).getBoundingClientRect();
    const b = o.root.getBoundingClientRect();
    pop.hidden = false;
    pop.style.left = Math.max(0, Math.min(r.left - b.left, b.width - pop.offsetWidth)) + "px";
    pop.style.top = r.bottom - b.top + "px";
  }
  function close(focus) {
    if (!opener) return;
    const b = opener;
    opener = null;
    opening = null;
    read = null;
    sections = null;
    pop.hidden = true;
    b.setAttribute("aria-expanded", "false");
    focus && input().focus();
  }
  /** Open the list under the box; `focus` moves into it (the arrow, ArrowDown), else focus stays in the box (typing). */
  function open(btn, focus, query) {
    // Keys typed while the read is in flight join it.
    if (opener === btn) return opening;
    close(false);
    opener = btn;
    opening = (async () => {
      try {
        await load();
      } catch (e) {
        if (opener === btn) close(false);
        return o.fail(e);
      }
      if (opener !== btn) return;
      render(query);
      place(btn);
      if (focus) (pop.querySelector("button.fli[data-current]") || pop.querySelector("button.fli"))?.focus();
      // Expanded once the list is drawn and holds focus (the read is async): what a keyboard user acts on next.
      btn.setAttribute("aria-expanded", "true");
    })();
    return opening;
  }

  /** Complete what was typed with the first face that starts with it, the rest selected so the next key replaces it. */
  function complete(box, typed) {
    const face = sections && completeFace(sections, typed);
    if (!face || face.length === typed.length) return;
    box.value = face;
    box.setSelectionRange(typed.length, face.length);
  }
  o.root.addEventListener("input", (e) => {
    const box = e.target;
    if (!box.classList || !box.classList.contains("fbi") || box.dataset.box !== "font") return;
    const typed = box.value;
    const adding = !e.inputType || e.inputType.startsWith("insert");
    const done = () => {
      if (!read || box.value !== typed || o.root.getRootNode().activeElement !== box) return;
      render(typed);
      if (adding) complete(box, typed);
    };
    if (opener && read) return done();
    void open(box.nextElementSibling, false, typed).then(done);
  });

  // Keys in the box while its list is open: ArrowDown enters the list, Escape closes it and puts the value back, Tab leaves.
  // Capture phase on the frame root, ahead of the box's own handling (font-box.js), which this stops only when it acts.
  o.root.addEventListener(
    "keydown",
    (e) => {
      const box = e.target;
      if (!opener || !box.classList || !box.classList.contains("fbi") || box.dataset.box !== "font") return;
      if (e.key === "ArrowDown") {
        e.preventDefault();
        e.stopPropagation();
        (pop.querySelector("button.fli[data-current]") || pop.querySelector("button.fli"))?.focus();
      } else if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        close(false);
        o.boxes().revert(box);
        o.refocus();
      } else if (e.key === "Tab" || e.key === "Enter") close(false);
    },
    true,
  );

  pop.addEventListener("click", (e) => {
    const t = e.target.closest("button.fli");
    if (!t) return;
    // The root's own menu handling must not also act on a press in this menu.
    e.stopPropagation();
    const face = t.dataset.face;
    const ref = t.dataset.ref;
    close(false);
    o.boxes().apply(input(), face, ref);
  });
  pop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    const t = e.target.closest("button.fli");
    if (!t) return;
    if (e.key === "Escape") {
      e.preventDefault();
      return close(true);
    }
    if (e.key === "Tab") return close(false);
    // Typing while in the list goes to the box: it filters the list.
    if ((e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) || e.key === "Backspace") return void input().focus();
    const list = entries();
    const i = list.indexOf(t);
    let to = null;
    if (e.key === "ArrowDown") to = list[(i + 1) % list.length];
    else if (e.key === "ArrowUp") to = list[(i - 1 + list.length) % list.length];
    else if (e.key === "Home") to = list[0];
    else if (e.key === "End") to = list[list.length - 1];
    if (!to) return;
    e.preventDefault();
    to.focus();
  });
  const onPointer = (e) => opener && !e.composedPath().some((n) => n === pop || n === opener || n === input()) && close(false);
  document.addEventListener("pointerdown", onPointer);

  return {
    /** A press on the list button beside the Font box: open the list and go into it, or close it (a second press). */
    press(btn) {
      if (opener === btn) return close(false);
      void open(btn, true, "");
    },
    close: () => close(false),
    /** The engine took a face from the box or its list: it leads Recently Used Fonts. */
    note(box, value) {
      if (box !== "font") return;
      const at = recent.findIndex((f) => f.toLowerCase() === value.toLowerCase());
      if (at >= 0) recent.splice(at, 1);
      recent.unshift(value);
      recent.length = Math.min(recent.length, RECENT_MAX);
    },
    destroy() {
      document.removeEventListener("pointerdown", onPointer);
      pop.remove();
    },
  };
}
