// SPDX-License-Identifier: MIT
// Insert > SmartArt (#1442): PowerPoint's SmartArt gallery with its Text Pane. Pick a layout, type the outline (a line
// an item; Tab makes a sub-point and Shift+Tab brings it back, as in PowerPoint's Text Pane) and the preview lays the
// diagram out as you type. Insert adds it to the slide; with a diagram selected the dialog opens on its layout and text
// and Update changes both, one undo step either way. The worker lays out the preview (`smartart-preview`) and reads the
// selection (`pptx-smartart`); the engine checks the outline and owns the refusal text, which stays in the dialog.

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

/** The six layouts when the engine does not list them (an older worker). */
export const SMARTART_LAYOUTS = [
  { key: "blockList", name: "Basic Block List", text: "Text\nText\nText\nText\nText" },
  { key: "verticalBlockList", name: "Vertical Block List", text: "Text\nText\nText" },
  { key: "process", name: "Basic Process", text: "Text\nText\nText" },
  { key: "cycle", name: "Basic Cycle", text: "Text\nText\nText" },
  { key: "orgChart", name: "Organization Chart", text: "Manager\n\tReport 1\n\tReport 2\n\tReport 3" },
  { key: "venn", name: "Basic Venn", text: "Text\nText\nText" },
];

/**
 * Tab and Shift+Tab in the Text Pane: every line the selection [start, end) touches moves one level in (`dir` 1) or
 * out (`dir` -1). Returns the new text and selection.
 */
export function shiftLevels(text, start, end, dir) {
  const lineStart = text.lastIndexOf("\n", Math.max(0, start - 1)) + 1;
  const stop = end > start && text[end - 1] === "\n" ? end - 1 : end;
  const nl = text.indexOf("\n", stop);
  const lineEnd = nl === -1 ? text.length : nl;
  const lines = text.slice(lineStart, lineEnd).split("\n");
  let delta0 = 0;
  let total = 0;
  const moved = lines.map((line, i) => {
    let next = line;
    if (dir > 0) next = "\t" + line;
    else if (line.startsWith("\t")) next = line.slice(1);
    else if (line.startsWith("  ")) next = line.slice(2);
    if (i === 0) delta0 = next.length - line.length;
    total += next.length - line.length;
    return next;
  });
  const out = text.slice(0, lineStart) + moved.join("\n") + text.slice(lineEnd);
  const s = Math.max(lineStart, start + delta0);
  return { text: out, start: s, end: Math.max(s, end + total) };
}

/** The command an Insert or Update sends. */
export function smartartCommand(layout, text, update) {
  return `${update ? "smartart.text" : "insert.smartart"}=${JSON.stringify({ layout, text })}`;
}

async function sa(el, op, arg) {
  const d = el && el._d;
  if (!d) return null;
  const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op, arg: arg || "" }));
  return msg.result;
}

/**
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {(id: string) => Promise<unknown>} apply runs a command id
 * @param {HTMLElement} [opener] gets focus back when the dialog closes
 * @param {HTMLElement} el the nitro-pptx element
 */
export async function openSmartArtDialog(root, apply, opener, el) {
  root.querySelector(".cfd")?.remove();
  const d = el && el._d;
  d && d._events && d._events.flushNow && d._events.flushNow();
  let info = { selected: null, layouts: [] };
  try {
    info = JSON.parse((await sa(el, "pptx-smartart", "")) || "{}");
  } catch {
    // An engine without the op: the dialog still inserts.
    info = { selected: null, layouts: [] };
  }
  const layouts = Array.isArray(info.layouts) && info.layouts.length ? info.layouts : SMARTART_LAYOUTS;
  const update = !!(info.selected && info.selected.layout);
  let layout = update ? info.selected.layout : layouts[0].key;
  const box = document.createElement("div");
  box.className = "cfd";
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-modal", "true");
  box.setAttribute("aria-label", update ? "Edit SmartArt" : "SmartArt");
  box.dataset.testid = "smartart-dialog";
  box.innerHTML = `<div class="cfd-b sa-b">
  <h2>${update ? "Edit SmartArt" : "Choose a SmartArt Graphic"}</h2>
  <div class="sa-gal" role="radiogroup" aria-label="Layout" data-testid="sa-layouts">${layouts
    .map((l) => `<button type="button" class="sa-lay" role="radio" data-l="${esc(l.key)}" aria-checked="${l.key === layout}">${esc(l.name)}</button>`)
    .join("")}</div>
  <div class="sa-main">
    <label>Text Pane<textarea data-k="txt" data-testid="sa-text" rows="8" spellcheck="true" placeholder="One item a line. Tab makes a sub-point."></textarea></label>
    <div class="sa-prev" data-p data-testid="sa-preview" aria-hidden="true"></div>
  </div>
  <p class="eq-tip">Enter adds an item, Tab makes it a sub-point, Shift+Tab brings it back.</p>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="sa-insert">${update ? "Update" : "Insert"}</button><button type="button" data-a="cancel" data-testid="sa-close">Close</button></div></div>`;
  root.appendChild(box);
  const txt = box.querySelector('[data-k="txt"]');
  const prev = box.querySelector("[data-p]");
  const err = box.querySelector("[data-e]");
  const ok = box.querySelector('[data-a="ok"]');
  const starter = (key) => (layouts.find((l) => l.key === key) || {}).text || "Text\nText\nText";
  txt.value = update ? info.selected.text : starter(layout);
  // The starter text is replaced when another layout is picked; typed text stays.
  let typed = update;
  let seq = 0;
  let timer = 0;
  const preview = () => {
    clearTimeout(timer);
    timer = setTimeout(async () => {
      const mine = ++seq;
      ok.disabled = !txt.value.trim();
      try {
        const svg = await sa(el, "smartart-preview", JSON.stringify({ layout, text: txt.value, width: 360, height: 220 }));
        // A later keystroke's preview wins.
        if (mine === seq && typeof svg === "string" && svg.startsWith("<svg")) prev.innerHTML = svg;
      } catch {
        if (mine === seq) prev.textContent = "";
      }
    }, 60);
  };
  const close = () => {
    clearTimeout(timer);
    box.remove();
    opener?.focus();
  };
  const submit = async () => {
    if (!txt.value.trim()) return;
    ok.disabled = true;
    err.textContent = "";
    try {
      await apply(smartartCommand(layout, txt.value, update));
    } catch (e) {
      err.textContent = e && e.message ? e.message : String(e);
      ok.disabled = false;
      return;
    }
    close();
  };
  txt.addEventListener("input", () => {
    typed = true;
    preview();
  });
  box.addEventListener("click", (e) => {
    e.stopPropagation();
    const l = e.target.closest?.("[data-l]");
    if (l) {
      layout = l.dataset.l;
      for (const b of box.querySelectorAll("[data-l]")) b.setAttribute("aria-checked", String(b.dataset.l === layout));
      if (!typed) txt.value = starter(layout);
      return preview();
    }
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "cancel") close();
    else if (a === "ok") void submit();
  });
  box.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Tab" && e.target === txt) {
      e.preventDefault();
      const r = shiftLevels(txt.value, txt.selectionStart, txt.selectionEnd, e.shiftKey ? -1 : 1);
      txt.value = r.text;
      txt.setSelectionRange(r.start, r.end);
      typed = true;
      preview();
    } else if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      void submit();
    }
  });
  preview();
  txt.focus();
}
