// SPDX-License-Identifier: MIT
// Alt KeyTips on the Office-style ribbon (#1262 slice G, #1285): a lone Alt (or F10) shows a badge on every tab, a tab's letter
// selects it and badges its controls, a control's letters run it as a click would. Esc steps back one level; a click, a
// focus change, or Alt again ends it. A control that opens a menu goes on to the menu's entries: each has a badge and its letters
// run it, submenus included (Alt H O I fits the column). Tips are in keytip-data.js; this file owns the keys, the badges and
// the ARIA hints.
//
// A ribbon menu opened any other way (a click, Enter) takes the same letters without badges, and a letter that is no entry's
// tip steps to the next entry whose name starts with it. That holds for every menu in the frame (`.dm`, `.fm`): it lives here
// once, not in each menu. Arrows, Enter and Esc stay with the menu itself.
//
// State is closed over here (nothing is stored on the element). The ribbon root carries `data-keytips="tabs|controls|menu"`
// while the mode is on, which is also what a test reads. Keys are taken in the capture phase on `window`, so they never reach a
// cell editor or a text caret while the mode is on.
import { CONTROL_TIPS, FILE_TIPS, MENU_TIPS, TAB_TIPS, assignTips } from "./keytip-data.js";
import { firstLetter, nextRow, typedLetter } from "../menu-letters.js";
import { focused } from "../frame-scope.js";

export const KEYTIPS_CSS = `
.kt{position:absolute;inset:0;z-index:60;pointer-events:none;overflow:hidden}
.kt[hidden],.kt-b[hidden]{display:none}
.kt-b{position:absolute;transform:translateX(-50%);box-sizing:border-box;min-width:16px;height:16px;padding:0 4px;border-radius:var(--rs,2px);background:var(--fg,#242424);color:var(--bg,#fff);font:600 var(--t-xs,11px)/16px var(--fnt,system-ui,sans-serif);text-align:center;box-shadow:var(--sh1,0 1px 2px rgba(0,0,0,.3))}
.kt-b[data-off]{opacity:.45}
`;

const plain = (t) => t.replace(/ \(.*/, "");
const PREFIX = "ribbon-command-";
const idOf = (b) => (b.dataset.testid || "").replace(PREFIX, "");
/** The arrow half of a split button, or a chevron with no label: it only gets a tip when one is fixed. */
const companion = (b) => b.matches(".split-arrow, [data-sp=arrow]") || (b.classList.contains("dd") && !b.querySelector(":scope > span"));
/** A menu of the ribbon. The font list is not one: what is typed there filters it (font-list.js). */
const MENU = ".dm, .fm";
/** Gallery tiles, swatches, bare values and Undo steps: no tip, as in Office. A letter still steps to one by its name. */
const TILE = ".tx, .cfi, .lgi, .tgi, .sgi, .sw, .uhm *";
/** How long letters wait for a menu whose code or list is still loading (Alt H L, then H typed at once). */
const OPENING_MS = 2000;
/** What a menu entry is called: not its icon, its sample or the small print under it. */
const entryLabel = (b) => b.getAttribute("aria-label") || b.querySelector(":scope > span")?.textContent || [...b.childNodes].find((n) => n.nodeType === 3 && n.data.trim())?.data.trim() || "";
/** The chip a control is folded into when its group is narrowed to one (fit.js level 3, or the narrow-frame query) and closed. */
const foldChip = (b) => {
  const g = b.closest(".rg");
  const c = g && !g.dataset.open ? g.querySelector(":scope > .rgc") : null;
  return c && getComputedStyle(c).display !== "none" ? c : null;
};
/** On screen, or folded into a chip that is: a narrow window must not take a control's tip away. */
const shown = (b) => !b.hidden && !b.closest("[hidden]") && (b.offsetParent !== null || !!foldChip(b));

/**
 * @param {{ root: HTMLElement, refocus?: () => void, page?: boolean }} o the ribbon frame (`.ox`); its `data-app` names the format.
 *   page: Alt pressed while nothing on the page has the focus is for this frame too (false for a frame among other content).
 *   `refocus` gives the keyboard to the document, called on leaving the tips when nothing else has it.
 * @returns {{ destroy(): void }}
 */
export function attachKeyTips({ root, refocus, page = true }) {
  const format = root.dataset.app;
  const $$ = (s) => [...root.querySelectorAll(s)];
  const layer = document.createElement("div");
  layer.className = "kt";
  layer.hidden = true;
  layer.setAttribute("aria-hidden", "true");
  layer.dataset.testid = "keytips";
  const style = document.createElement("style");
  style.textContent = KEYTIPS_CSS;
  root.append(style, layer);

  let mode = "off"; // off | tabs | controls | menu
  let typed = ""; // the letters typed so far at this level
  let tabName = ""; // the tab whose controls are badged
  let altAlone = false; // Alt went down and nothing else has happened since
  let items = []; // the badged targets of this level: { node, tip }
  let menu = null; // the badged menu (mode "menu")
  let opening = null; // a tip was pressed whose menu is not up yet: { until, keys }

  const tabLabel = (b) => (b.classList.contains("file") ? "File" : b.dataset.t);
  /** Tips of the tab strip: File, then every tab button there is now (a contextual tab exists only while its context holds). */
  const tabTips = () => {
    const nodes = $$(".tabs .file, .tabs [role=tab][data-t]");
    const tips = assignTips(nodes.map((b) => ({ id: tabLabel(b), label: tabLabel(b) })), TAB_TIPS);
    return nodes.map((node, i) => ({ node, tip: tips[i] }));
  };
  /** Tips of the controls drawn for `name`. Hidden controls count too, so a tip does not move when one comes or goes. */
  const controlTips = (name) => {
    const nodes = $$(".rbn-in .rb").filter((b) => !b.classList.contains("fba"));
    const fixed = CONTROL_TIPS[format]?.[name];
    // A big split button has one tip: where its arrow has Office's (Paste's V, Insert's I), the face above needs none.
    const face = (b) => b.classList.contains("split-main") && !!fixed?.[idOf(b.nextElementSibling)];
    const entries = nodes.map((b) => ({ id: idOf(b), label: plain(b.getAttribute("aria-label") || ""), skipAuto: companion(b) || face(b) }));
    const tips = assignTips(entries, fixed);
    return nodes.map((node, i) => ({ node, tip: tips[i] }));
  };
  /** The entries of a menu: its own, not those of a flyout inside it. */
  const rowsOf = (m) => [...m.querySelectorAll("[role^=menuitem]")].filter((b) => b.closest(MENU) === m);
  const menuTips = (m) => {
    const nodes = rowsOf(m);
    const entries = nodes.map((b) => ({ id: b.dataset.f ? `file.${b.dataset.f}` : idOf(b), label: entryLabel(b), skipAuto: b.matches(TILE) }));
    const tips = assignTips(entries, m.matches(".fm") ? FILE_TIPS : MENU_TIPS[format]);
    return nodes.map((node, i) => ({ node, tip: tips[i] }));
  };
  const menuShown = (m) => m.isConnected && m.getClientRects().length > 0;
  const selectedTab = () => root.querySelector("[role=tab][data-t][aria-selected=true]")?.dataset.t || "";

  /** aria-keyshortcuts on the tabs and the selected tab's controls, where the control has no shortcut of its own. */
  const annotate = () => {
    const tabs = tabTips();
    const hint = (node, tip, keys) => {
      if (node.hasAttribute("aria-keyshortcuts") && !node.dataset.keytip) return;
      node.dataset.keytip = tip;
      node.setAttribute("aria-keyshortcuts", keys);
    };
    for (const { node, tip } of tabs) tip && hint(node, tip, `Alt+${tip}`);
    const name = selectedTab();
    const tab = tabs.find((t) => t.node.dataset.t === name);
    if (!tab || !tab.tip) return;
    for (const { node, tip } of controlTips(name)) tip && hint(node, tip, `Alt+${tab.tip} ${tip}`);
  };

  const render = () => {
    layer.replaceChildren();
    const rr = root.getBoundingClientRect();
    const box = mode === "menu" ? menu.getBoundingClientRect() : null;
    items = (box ? menuTips(menu) : mode === "tabs" ? tabTips() : controlTips(tabName)).filter((x) => x.tip && shown(x.node));
    const stacked = new Map(); // chip -> badges already put under it
    for (const { node, tip } of items) {
      const chip = foldChip(node);
      // A folded control has no box: its badge hangs under the group's chip, one row per control.
      const r = (chip || node).getBoundingClientRect();
      const row = chip ? stacked.get(chip) || 0 : 0;
      chip && stacked.set(chip, row + 1);
      const b = document.createElement("span");
      b.className = "kt-b";
      b.dataset.testid = "keytip-badge";
      b.dataset.tip = tip;
      b.textContent = tip;
      b.hidden = !tip.startsWith(typed);
      if (node.disabled) b.dataset.off = "1";
      if (box) {
        // On a menu entry the badge sits at its icon's lower corner; one scrolled out of the menu's box shows none.
        b.style.left = `${r.left + 26 - rr.left}px`;
        b.style.top = `${r.bottom - rr.top - 15}px`;
        if (r.bottom > box.bottom + 1 || r.top < box.top - 1) b.hidden = true;
      } else {
        b.style.left = `${r.left + r.width / 2 - rr.left}px`;
        b.style.top = `${r.bottom - rr.top - 9 + row * 18}px`;
      }
      layer.append(b);
    }
    layer.hidden = false;
    root.dataset.keytips = mode;
  };
  const off = () => {
    altAlone = false;
    if (mode === "off") return;
    mode = "off";
    typed = "";
    items = [];
    menu = null;
    layer.replaceChildren();
    layer.hidden = true;
    delete root.dataset.keytips;
  };
  /** Nothing that is typed into has the keyboard: it is nowhere, or on a ribbon control outside a menu or an open group. */
  const idle = () => {
    const at = focused(root);
    return !at || at === document.body || (!!at.closest(".rib, .qat") && !at.closest(`${MENU}, .rg[data-open]`));
  };
  /** Leave the tips for the document, as Office does: arrows and typing go to the sheet or slide again. */
  const leave = () => {
    off();
    if (idle()) refocus?.();
  };
  const on = () => {
    if (!root.querySelector(".rbn")) return;
    mode = "tabs";
    typed = "";
    render();
  };
  /** Esc: the letters typed at this level, then the controls' tips, then the tabs' tips. */
  const back = () => {
    if (typed) {
      typed = "";
      return render();
    }
    if (mode === "controls") {
      mode = "tabs";
      return render();
    }
    leave();
  };
  const activate = (node) => {
    if (node.disabled) return;
    if (mode === "tabs") {
      if (node.classList.contains("file")) {
        off();
        return openWith(node);
      }
      tabName = node.dataset.t;
      typed = "";
      mode = "controls";
      node.click();
      return render();
    }
    off();
    foldChip(node)?.click(); // open the group's popup so the control has a box (a menu anchors to it)
    // A typed box takes the caret (Office's FF and FS); every other control is a click, so a refused command reaches the
    // host through the ribbon's own error path exactly as a mouse click does.
    if (node.localName === "input") {
      node.focus();
      node.select();
    } else {
      openWith(node);
      // A command that opened nothing leaves the keyboard where it was. Where that was nowhere (a page just opened) or on the
      // ribbon, the document takes it, so the next arrow key or letter is not lost. A menu or gallery has taken it already.
      if (idle()) refocus?.();
    }
  };
  /** Click `node`; if that puts up a menu, now or once its code has loaded, the tips go on in it (`onFocusIn`). */
  function openWith(node) {
    opening = { until: performance.now() + OPENING_MS, keys: [] };
    node.click();
    if (mode === "menu" && !menuShown(menu)) off();
    if (mode === "menu" || node.getAttribute("aria-haspopup") !== "menu") opening = null;
  }
  /** Every menu focuses its first entry as it opens, and a submenu does too: that is when its badges go up. */
  const showMenu = (m) => {
    if (mode === "menu" && m === menu && items[0]?.node.isConnected) return; // an arrow key inside it
    const keys = opening ? opening.keys : [];
    opening = null;
    mode = "menu";
    menu = m;
    typed = "";
    render();
    // Letters typed while the menu was loading, once its opener has finished putting it up.
    keys.length && queueMicrotask(() => keys.forEach((ch) => mode === "menu" && menuLetter(menu, ch)));
  };
  /** A letter in an open menu: its tip runs the entry (a submenu opens); else it steps to an entry by the start of its name. */
  const menuLetter = (m, ch) => {
    const badged = mode === "menu" && m === menu;
    const next = (badged ? typed : "") + ch;
    const hits = menuTips(m).filter((x) => x.tip.startsWith(next));
    const exact = hits.find((x) => x.tip === next);
    if (exact) {
      if (exact.node.disabled) return;
      typed = "";
      if (badged) openWith(exact.node);
      else exact.node.click();
    } else if (hits.length && badged) {
      typed = next;
      render();
    } else if (!(badged && typed)) nextRow(rowsOf(m), ch, focused(root), (b) => firstLetter(entryLabel(b)))?.focus();
  };
  const press = (ch) => {
    const next = typed + ch;
    const hits = items.filter((x) => x.tip.startsWith(next));
    if (!hits.length) return; // an unmatched key does nothing, and the mode stays, as in Office
    const exact = hits.find((x) => x.tip === next);
    if (exact) return activate(exact.node);
    typed = next;
    render();
  };

  /** Focus is in the frame (or nowhere, when the page is the editor: `page`), and not in a menu or dialog that owns its keys. */
  const inScope = (e) => {
    const path = e.composedPath();
    if (path.some((n) => n.matches?.(`${MENU}, .cfd, [role=dialog], [role=menu]`))) return false;
    return path.includes(root) || (page && (path[0] === document.body || path[0] === document.documentElement));
  };
  /** The ribbon menu an event happened in (a flyout before the menu it hangs from), or undefined. */
  const menuAt = (e) => {
    const m = e.composedPath().find((n) => n.matches?.(MENU));
    return m && root.contains(m) && !m.matches(".flm") ? m : undefined;
  };
  const plainKey = (e) => !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey;

  const onKeyDown = (e) => {
    if (e.isComposing) return;
    const take = () => {
      e.preventDefault();
      e.stopImmediatePropagation();
    };
    const ch = typedLetter(e);
    if (opening && e.key !== "Shift") {
      if (ch && performance.now() < opening.until) {
        take();
        return void opening.keys.push(ch);
      }
      opening = null;
    }
    const m = menuAt(e);
    if (m) {
      altAlone = false;
      if (ch) {
        take();
        menuLetter(m, ch);
      } else if (e.key === "Backspace" && mode === "menu" && typed) {
        take();
        typed = typed.slice(0, -1);
        render();
      }
      return;
    }
    if (mode === "menu") off(); // its menu went away without handing the keyboard on
    if (mode === "off") {
      if (e.key === "Alt") altAlone = e.repeat ? altAlone : inScope(e) && !e.ctrlKey && !e.metaKey && !e.shiftKey;
      else {
        altAlone = false;
        if (e.key === "F10" && plainKey(e) && !e.repeat && inScope(e)) {
          e.preventDefault();
          e.stopImmediatePropagation();
          on();
        }
      }
      return;
    }
    if (e.key === "Alt") {
      altAlone = true;
      return;
    }
    if (e.key === "Shift" || e.key === "Control" || e.key === "Meta" || e.key === "CapsLock") return;
    altAlone = false;
    if (e.ctrlKey || e.metaKey || e.altKey) return off(); // a real shortcut: let it through
    if (e.key === "Escape") {
      take();
      return back();
    }
    if (e.key === "F10") {
      take();
      return leave();
    }
    if (e.key === "Backspace") {
      take();
      typed = typed.slice(0, -1);
      return render();
    }
    if (e.key.length === 1) {
      take();
      return press(e.key.toUpperCase());
    }
    if (e.key === "ArrowLeft" || e.key === "ArrowRight" || e.key === "ArrowDown") {
      // Office hands the arrows to the ribbon: the keyboard focus lands on the selected tab.
      take();
      off();
      return root.querySelector("[role=tab][data-t][aria-selected=true]")?.focus();
    }
    off();
  };
  const onKeyUp = (e) => {
    if (e.key !== "Alt" || !altAlone) return;
    altAlone = false;
    // The browser's own use of a lone Alt (Windows' and Firefox's menu bar) is suppressed only for the release we handled.
    e.preventDefault();
    if (mode === "off") on();
    else leave();
  };
  const onPointer = () => {
    opening = null;
    off();
  };
  const onFocusIn = (e) => {
    const m = menuAt(e);
    if (m && (opening || mode === "menu")) showMenu(m);
    else if (mode === "menu" || (mode !== "off" && !e.composedPath().includes(root))) off();
  };
  // The document hands the keyboard on inside itself (the grid to its text input), and then no `focusin` leaves it: what tells
  // that a menu was left is the entry losing the focus to something that is no menu.
  const onFocusOut = (e) => {
    const to = e.relatedTarget;
    if (mode === "menu" && to && menuAt(e) && !to.closest?.(MENU)) off();
  };
  const onBlur = onPointer;
  const onScroll = () => mode === "menu" && render(); // the badges follow a long menu's rows

  // Focus moving between two controls of one shadow root never shows on the document: there, listen on the frame.
  const focusRoot = root.getRootNode() === document ? document : root;
  window.addEventListener("keydown", onKeyDown, true);
  window.addEventListener("keyup", onKeyUp, true);
  window.addEventListener("pointerdown", onPointer, true);
  window.addEventListener("blur", onBlur);
  focusRoot.addEventListener("focusin", onFocusIn, true);
  focusRoot.addEventListener("focusout", onFocusOut, true);
  root.addEventListener("scroll", onScroll, true);
  const rbnIn = root.querySelector(".rbn-in");
  const strip = root.querySelector("[role=tablist]");
  const mo = new MutationObserver(annotate);
  rbnIn && mo.observe(rbnIn, { childList: true });
  strip && mo.observe(strip, { childList: true });
  annotate();

  return {
    destroy() {
      off();
      mo.disconnect();
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("pointerdown", onPointer, true);
      window.removeEventListener("blur", onBlur);
      focusRoot.removeEventListener("focusin", onFocusIn, true);
      focusRoot.removeEventListener("focusout", onFocusOut, true);
      root.removeEventListener("scroll", onScroll, true);
      layer.remove();
      style.remove();
    },
  };
}
