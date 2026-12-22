// SPDX-License-Identifier: MIT
// Alt KeyTips on the Office-style ribbon (#1262 slice G, #1285): a lone Alt (or F10) shows a badge on every tab, a tab's letter
// selects it and badges its controls, a control's letters run it as a click would. Esc steps back one level; a click, a
// focus change, or Alt again ends it. Tips are in keytip-data.js; this file owns the keys, the badges and the ARIA hints.
//
// State is closed over here (nothing is stored on the element). The ribbon root carries `data-keytips="tabs|controls"` while
// the mode is on, which is also what a test reads. Keys are taken in the capture phase on `window`, so they never reach a
// cell editor or a text caret while the mode is on.
import { CONTROL_TIPS, TAB_TIPS, assignTips } from "./keytip-data.js";

export const KEYTIPS_CSS = `
.kt{position:absolute;inset:0;z-index:60;pointer-events:none;overflow:hidden}
.kt[hidden],.kt-b[hidden]{display:none}
.kt-b{position:absolute;transform:translateX(-50%);box-sizing:border-box;min-width:16px;height:16px;padding:0 4px;border-radius:var(--rs,2px);background:var(--fg,#242424);color:var(--bg,#fff);font:600 var(--t-xs,11px)/16px var(--fnt,system-ui,sans-serif);text-align:center;box-shadow:var(--sh1,0 1px 2px rgba(0,0,0,.3))}
.kt-b[data-off]{opacity:.45}
`;

const plain = (t) => t.replace(/ \(.*/, "");
const PREFIX = "ribbon-command-";
/** The arrow half of a split button, or a chevron with no label: it only gets a tip when one is fixed. */
const companion = (b) => b.matches(".split-arrow, [data-sp=arrow]") || (b.classList.contains("dd") && !b.querySelector(":scope > span"));
/** The chip a control is folded into when its group is narrowed to one (fit.js level 3, or the narrow-frame query) and closed. */
const foldChip = (b) => {
  const g = b.closest(".rg");
  const c = g && !g.dataset.open ? g.querySelector(":scope > .rgc") : null;
  return c && getComputedStyle(c).display !== "none" ? c : null;
};
/** On screen, or folded into a chip that is: a narrow window must not take a control's tip away. */
const shown = (b) => !b.hidden && !b.closest("[hidden]") && (b.offsetParent !== null || !!foldChip(b));

/**
 * @param {{ root: HTMLElement, refocus?: () => void }} o the ribbon frame (`.ox`); its `data-app` names the format.
 *   `refocus` gives the keyboard to the document, called on leaving the tips when nothing else has it.
 * @returns {{ destroy(): void }}
 */
export function attachKeyTips({ root, refocus }) {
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

  let mode = "off"; // off | tabs | controls
  let typed = ""; // the letters typed so far at this level
  let tabName = ""; // the tab whose controls are badged
  let altAlone = false; // Alt went down and nothing else has happened since
  let items = []; // the badged targets of this level: { node, tip }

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
    const entries = nodes.map((b) => ({ id: (b.dataset.testid || "").replace(PREFIX, ""), label: plain(b.getAttribute("aria-label") || ""), skipAuto: companion(b) }));
    const tips = assignTips(entries, CONTROL_TIPS[format]?.[name]);
    return nodes.map((node, i) => ({ node, tip: tips[i] }));
  };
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
    items = (mode === "tabs" ? tabTips() : controlTips(tabName)).filter((x) => x.tip && shown(x.node));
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
      b.style.left = `${r.left + r.width / 2 - rr.left}px`;
      b.style.top = `${r.bottom - rr.top - 9 + row * 18}px`;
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
    layer.replaceChildren();
    layer.hidden = true;
    delete root.dataset.keytips;
  };
  /** Leave the tips for the document, as Office does: arrows and typing go to the sheet or slide again. */
  const leave = () => {
    off();
    const at = document.activeElement;
    if (!at || at === document.body) refocus?.();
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
        return node.click();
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
      node.click();
      // A command that opened nothing leaves the keyboard where it was. Where that was nowhere (a page just opened), the document
      // takes it, so the next arrow key or letter is not lost. A menu or gallery has taken it already.
      const at = document.activeElement;
      if (!at || at === document.body) refocus?.();
    }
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

  /** Focus is in the frame (or nowhere), and not in a menu or dialog that owns its keys. */
  const inScope = (e) => {
    const path = e.composedPath();
    if (path.some((n) => n.matches?.(".dm, .fm, .cfd, [role=dialog], [role=menu]"))) return false;
    return path.includes(root) || path[0] === document.body || path[0] === document.documentElement;
  };
  const plainKey = (e) => !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey;

  const onKeyDown = (e) => {
    if (e.isComposing) return;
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
    const take = () => {
      e.preventDefault();
      e.stopImmediatePropagation();
    };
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
  const onPointer = () => off();
  const onFocusIn = (e) => mode !== "off" && !e.composedPath().includes(root) && off();
  const onBlur = () => off();

  window.addEventListener("keydown", onKeyDown, true);
  window.addEventListener("keyup", onKeyUp, true);
  window.addEventListener("pointerdown", onPointer, true);
  window.addEventListener("blur", onBlur);
  document.addEventListener("focusin", onFocusIn, true);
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
      document.removeEventListener("focusin", onFocusIn, true);
      layer.remove();
      style.remove();
    },
  };
}
