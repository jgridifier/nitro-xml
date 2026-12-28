// SPDX-License-Identifier: MIT
// Find and Replace for editable Excel, PowerPoint and Word (lazy: off the eager budget). Ctrl+F opens the dialog on its
// Find tab, Ctrl+H on its Replace tab, and the ribbon's Find button opens it too. Word's Ctrl+F stays the Navigation
// pane (or the find bar without the ribbon); its Replace button and Ctrl+H open this. The dialog only asks questions and
// shows answers: every scan and every write runs in the engine (`fr-xlsx-*` / `fr-pptx-*` / `fr-docx-*` shell ops), so a
// 100k-cell sheet never touches the DOM, and Replace All is one undo step. Read-only documents and `mode="view"`
// keep the find bar (lazy/view/find.js, the Rust bar); this file is not attached to them.
//   xlsx: Within (sheet / workbook), Search (rows / columns), Look in (formulas / values), Match case,
//         Match entire cell contents; Find Next, Find All (a list; click a row to go there), Replace, Replace All.
//   pptx: Match case, Find whole words only; Find Next selects the slide, the shape and the text range;
//         Replace and Replace All keep the formatting of the replaced text's first run.
//   docx: the same two options, over the body and its tables; Find Next starts at the caret, and with Track Changes on a
//         replacement is a tracked deletion and insertion.

const STYLE = `
.nx-fr{position:absolute;top:8px;right:24px;z-index:50;box-sizing:border-box;width:min(440px,calc(100% - 32px));max-height:calc(100% - 16px);overflow:auto;background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)));color:var(--fg,var(--nx-ink,#242424));border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r2,var(--nx-radius-lg,6px));box-shadow:var(--sh4,var(--nx-elev-4,0 8px 24px rgba(0,0,0,.28)));font:var(--t-md,var(--nx-text-md,13px))/1.4 var(--fnt,var(--nx-font-sans,"Segoe UI",system-ui,sans-serif))}
.nx-fr[hidden]{display:none}
@keyframes nx-in{from{opacity:0;transform:translateY(-4px)}}
.nx-fr:not([hidden]){animation:nx-in var(--d2,var(--nx-dur-2,150ms)) var(--ez-out,var(--nx-ease-out,cubic-bezier(.1,.9,.2,1)))}
.nx-fr-tabs button,.nx-fr-btns button,.nx-fr-list tbody tr{transition:background-color var(--d1,var(--nx-dur-1,80ms)) linear,border-color var(--d1,var(--nx-dur-1,80ms)) linear}
@media(prefers-reduced-motion:reduce){.nx-fr:not([hidden]){animation-duration:.01ms}.nx-fr-tabs button,.nx-fr-btns button,.nx-fr-list tbody tr{transition-duration:.01ms}}
.nx-fr-tabs{display:flex;align-items:center;gap:2px;padding:6px 8px 0;border-bottom:1px solid var(--bd,var(--nx-border,#e1dfdd))}
.nx-fr-tabs button{font:inherit;color:inherit;background:none;border:0;border-bottom:2px solid transparent;padding:4px 10px;cursor:pointer}
.nx-fr-tabs button[aria-selected=true]{border-bottom-color:var(--acc,var(--nx-accent,#185abd));font-weight:600}
.nx-fr-tabs .nx-fr-x{margin-left:auto;font-size:16px;line-height:1}
.nx-fr-body{display:grid;gap:8px;padding:10px 12px 12px}
.nx-fr-body label.nx-fr-f{display:grid;grid-template-columns:96px 1fr;align-items:center;gap:8px}
.nx-fr-body input[type=text],.nx-fr-body select{font:inherit;box-sizing:border-box;min-width:0;padding:3px 6px;color:inherit;background:var(--bg,var(--nx-bg,#fff));border:1px solid var(--bd,var(--nx-border,#8a8886));border-radius:var(--r,var(--nx-radius,4px))}
.nx-fr:not([data-mode=replace]) [data-r]{display:none}
.nx-fr-opts{display:grid;grid-template-columns:1fr 1fr;gap:6px 12px}
.nx-fr-opts label{display:flex;align-items:center;gap:6px}
.nx-fr-opts label.nx-fr-s{display:grid;grid-template-columns:auto 1fr;gap:6px}
.nx-fr-btns{display:flex;flex-wrap:wrap;gap:6px;justify-content:flex-end}
.nx-fr-btns button{min-width:84px;padding:4px 10px;font:inherit;color:inherit;background:var(--bg,var(--nx-bg,#fff));border:1px solid var(--bd,var(--nx-border,#8a8886));border-radius:var(--r,var(--nx-radius,4px));cursor:pointer}
.nx-fr-btns button[data-primary]{background:var(--acc,var(--nx-accent,#185abd));border-color:var(--acc,var(--nx-accent,#185abd));color:var(--acf,var(--nx-accent-contrast,#fff))}
.nx-fr button:focus-visible,.nx-fr input:focus-visible,.nx-fr select:focus-visible,.nx-fr-list tr:focus-visible{outline:2px solid var(--acc,var(--nx-accent,#185abd));outline-offset:1px}
.nx-fr-status{min-height:1.4em;color:var(--mut,var(--nx-ink-muted,#605e5c));overflow-wrap:anywhere}
.nx-fr-list{max-height:180px;overflow:auto;border:1px solid var(--bd,var(--nx-border,#e1dfdd))}
.nx-fr-list table{width:100%;border-collapse:collapse;font-size:12px}
.nx-fr-list th{position:sticky;top:0;text-align:left;background:var(--bg,var(--nx-bg,#f3f2f1));padding:2px 6px;border-bottom:1px solid var(--bd,var(--nx-border,#e1dfdd))}
.nx-fr-list td{padding:2px 6px;max-width:160px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.nx-fr-list tbody tr{cursor:pointer}
.nx-fr-list tbody tr:hover,.nx-fr-list tbody tr[aria-selected=true]{background:var(--sel,var(--nx-sel,color-mix(in srgb,var(--nx-accent,var(--acc,#185abd)) 14%,transparent)))}
`;

const XLSX_OPTS = `
<label class="nx-fr-s">Within:<select data-k="within" data-testid="fr-within"><option value="sheet">Sheet</option><option value="workbook">Workbook</option></select></label>
<label class="nx-fr-s">Search:<select data-k="order" data-testid="fr-order"><option value="rows">By Rows</option><option value="columns">By Columns</option></select></label>
<label class="nx-fr-s">Look in:<select data-k="lookIn" data-testid="fr-lookin"><option value="formulas">Formulas</option><option value="values">Values</option></select></label>
<span></span>
<label><input type="checkbox" data-k="matchCase" data-testid="fr-match-case">Match case</label>
<label><input type="checkbox" data-k="matchEntire" data-testid="fr-match-entire">Match entire cell contents</label>`;
const TEXT_OPTS = `
<label><input type="checkbox" data-k="matchCase" data-testid="fr-match-case">Match case</label>
<label><input type="checkbox" data-k="wholeWord" data-testid="fr-whole-word">Find whole words only</label>`;
const btn = (act, label, extra = "") => `<button type="button" data-act="${act}" data-testid="fr-${act}"${extra}>${label}</button>`;
const XLSX_BTNS = btn("replaceAll", "Replace All", " data-r") + btn("replace", "Replace", " data-r") + btn("findAll", "Find All") + btn("findNext", "Find Next", " data-primary") + btn("close", "Close");
const TEXT_BTNS = btn("replaceAll", "Replace All", " data-r") + btn("replace", "Replace", " data-r") + btn("findNext", "Find Next", " data-primary") + btn("close", "Close");

const plural = (n, one, many = one + "s") => `${n} ${n === 1 ? one : many}`;
const cpLen = (s) => [...s].length;

export function attach(el) {
  const fmt = el.localName === "nitro-xlsx" ? "xlsx" : el.localName === "nitro-pptx" ? "pptx" : el.localName === "nitro-docx" ? "docx" : null;
  const sr = el.shadowRoot;
  if (!fmt || !sr || el._nxFr) return;
  el._nxFr = 1;
  const inner = el.shellAction.bind(el);
  const o = { find: "", replace: "", within: "sheet", order: "rows", lookIn: "formulas", matchCase: false, matchEntire: false, wholeWord: false };
  let panel = null;
  let cur = null; // the match the last Find Next stopped on
  let tail = Promise.resolve(); // one command at a time: each one moves the selection or the document

  const q = (s) => panel.querySelector(s);
  const status = (text, count) => {
    const s = q(".nx-fr-status");
    s.textContent = text;
    if (count == null) s.removeAttribute("data-count");
    else s.setAttribute("data-count", String(count));
  };
  const fail = (e) => {
    status(String((e && e.message) || e));
    el._emitError(e);
  };
  const queue = (fn) => (tail = tail.then(fn).catch(fail));

  /** A read-only engine question, on the channel that neither dirties the document nor repaints. */
  const ask = async (op, args) => {
    const d = el._d;
    const arg = JSON.stringify(args);
    const raw = d.handle ? d.handle.shellAction(op, arg) : (await d._request("cell-text", () => d._worker.postMessage({ type: "cell-text", va: op, arg }))).result;
    return JSON.parse(raw).v;
  };
  /** A command that moves the selection or edits; the engine's answer rides in `fr`. */
  const run = async (op, args) => (await inner(op, JSON.stringify(args))).fr;

  const xlsxSpec = () => ({ query: o.find, scope: o.within, lookIn: o.lookIn, order: o.order, matchCase: o.matchCase, matchEntire: o.matchEntire });
  const textSpec = () => ({ query: o.find, matchCase: o.matchCase, wholeWord: o.wholeWord });
  const spec = fmt === "xlsx" ? xlsxSpec : textSpec;

  const noMatch = () => status("We couldn't find what you were looking for.", 0);
  /** The index of the sheet / slide the document is showing now. */
  const slideNow = async () => {
    const tab = (((await inner("ui")) || {}).ui?.tabs || []).find((t) => t.active);
    if (!tab) throw new Error("The document reports no active sheet or slide.");
    return tab.index;
  };

  // ---- xlsx ----
  const xlsxStep = async (action) => {
    const r = await run("fr-xlsx-step", { ...xlsxSpec(), action, target: null });
    cur = r.hit;
    q(".nx-fr-list").hidden = true;
    if (!r.hit) return noMatch();
    status(`${r.hit.sheetName}!${r.hit.ref}: ${plural(r.total, "cell")} found`, r.total);
  };
  const xlsxAll = async () => {
    const r = await ask("fr-xlsx-find", { ...xlsxSpec(), action: "all" });
    cur = null;
    const list = q(".nx-fr-list");
    if (!r.total) {
      list.hidden = true;
      return noMatch();
    }
    const shown = r.hits.length < r.total ? ` (showing the first ${r.hits.length})` : "";
    status(`${plural(r.total, "cell")} found${shown}`, r.total);
    const table = document.createElement("table");
    table.setAttribute("role", "grid");
    table.setAttribute("aria-label", "Search results");
    table.innerHTML = "<thead><tr><th>Sheet</th><th>Cell</th><th>Value</th><th>Formula</th></tr></thead>";
    const body = document.createElement("tbody");
    for (const h of r.hits) {
      const tr = document.createElement("tr");
      tr.tabIndex = 0;
      tr.setAttribute("role", "row");
      tr.dataset.testid = "fr-hit";
      tr.dataset.ref = h.ref;
      tr.dataset.sheet = String(h.sheet);
      tr.dataset.row = String(h.row);
      tr.dataset.col = String(h.col);
      for (const t of [h.sheetName, h.ref, h.formula ? "" : h.text, h.formula || ""]) {
        const td = document.createElement("td");
        td.textContent = t;
        td.title = t;
        tr.appendChild(td);
      }
      body.appendChild(tr);
    }
    table.appendChild(body);
    list.replaceChildren(table);
    list.hidden = false;
  };
  const xlsxGoto = async (tr) => {
    for (const r of q(".nx-fr-list").querySelectorAll("tr[aria-selected]")) r.removeAttribute("aria-selected");
    tr.setAttribute("aria-selected", "true");
    const t = { sheet: +tr.dataset.sheet, row: +tr.dataset.row, col: +tr.dataset.col };
    const r = await run("fr-xlsx-step", { ...xlsxSpec(), action: "at", target: t });
    cur = r.hit;
  };
  const xlsxReplaceOne = async () => {
    // Like Excel: when the selection is the match the last Find Next found, replace it, then move on.
    const sel = ((await inner("ui")) || {}).ui?.selection;
    const here = cur && (sel === cur.ref || sel === `${cur.ref}:${cur.ref}`) && (await slideNow()) === cur.sheet;
    if (here) {
      const r = await run("fr-xlsx-replace", { ...xlsxSpec(), replacement: o.replace, target: { sheet: cur.sheet, row: cur.row, col: cur.col } });
      q(".nx-fr-list").hidden = true;
      const n = r.replacements;
      await xlsxStep("next");
      if (n) status(`Replaced ${plural(n, "occurrence")}. ${q(".nx-fr-status").textContent}`, n);
      return;
    }
    await xlsxStep("next");
  };
  const xlsxReplaceAll = async () => {
    const r = await run("fr-xlsx-replace", { ...xlsxSpec(), replacement: o.replace, target: null });
    cur = null;
    q(".nx-fr-list").hidden = true;
    const left = r.skippedFormulas ? ` ${plural(r.skippedFormulas, "formula cell")} matching the shown value ${r.skippedFormulas === 1 ? "was" : "were"} left alone (set Look in to Formulas to edit formulas).` : "";
    if (!r.replacements) return status(`We couldn't find anything to replace.${left}`, 0);
    status(`All done. We made ${plural(r.replacements, "replacement")} in ${plural(r.cells, "cell")}.${left}`, r.replacements);
  };

  // ---- pptx ----
  const key = (h) => [h.slide, h.element, h.start];
  const after = (a, b) => (a[0] - b[0] || a[1] - b[1] || a[2] - b[2]) > 0;
  const pptxGoto = async (h) => {
    if ((await slideNow()) !== h.slide) await inner("sheet", String(h.slide));
    if (h.notes) {
      // A match in the speaker notes: show the slide's notes pane with the match selected (Find searches notes too).
      if (!el._nxNotesPane) throw new Error("Selecting found notes text needs the notes pane, which is not attached.");
      return el._nxNotesPane.reveal(h.start, h.end);
    }
    await inner("select", h.shape);
    if (!el._nxPptxSelectRange) throw new Error("Selecting found text needs the text editor, which is not attached.");
    await el._nxPptxSelectRange(h.shape, h.start, h.end);
  };
  /** Notes typed a moment ago are still in the pane's send window: the engine has to hold them before it searches or replaces. */
  const flushNotes = async () => {
    if (el._nxNotesPane) await el._nxNotesPane.flush();
  };
  const pptxStep = async (dir, from) => {
    await flushNotes();
    const r = await ask("fr-pptx-find", textSpec());
    if (!r.total) {
      cur = null;
      return noMatch();
    }
    const at = from || (cur ? key(cur) : [await slideNow(), -1, -1]);
    const list = dir > 0 ? r.hits : [...r.hits].reverse();
    const pick = list.find((h) => (dir > 0 ? after(key(h), at) : after(at, key(h)))) || list[0];
    cur = pick;
    await pptxGoto(pick);
    status(`${plural(r.total, "match", "matches")} found`, r.total);
  };
  const pptxReplaceOne = async () => {
    if (!cur) return pptxStep(1);
    const done = cur;
    await flushNotes();
    const r = await run("fr-pptx-replace", { ...textSpec(), replacement: o.replace, target: { slide: done.slide, shape: done.shape, start: done.start } });
    if (done.notes && el._nxNotesPane) await el._nxNotesPane.refresh();
    if (!r.replacements) return pptxStep(1);
    // Continue after the text just written, so a replacement that contains the query is not found again.
    const next = [done.slide, done.element, done.start + Math.max(cpLen(o.replace), 1) - 1];
    await pptxStep(1, next);
    status(`Replaced ${plural(r.replacements, "occurrence")}. ${q(".nx-fr-status").textContent}`, r.replacements);
  };
  const pptxReplaceAll = async () => {
    await flushNotes();
    const r = await run("fr-pptx-replace", { ...textSpec(), replacement: o.replace, target: null });
    if (el._nxNotesPane) await el._nxNotesPane.refresh();
    cur = null;
    if (!r.replacements) return status("We couldn't find anything to replace.", 0);
    status(`All done. We made ${plural(r.replacements, "replacement")}.`, r.replacements);
  };

  // ---- docx ----
  const sameHit = (a, b) => !!a && !!b && a.block === b.block && a.start === b.start;
  /** The matches, and the one the last Find Next selected if it still is (the caret is right after it). */
  const docxFind = async () => {
    const r = await ask("fr-docx-find", textSpec());
    const at = r.here == null ? null : r.hits[r.here];
    return { ...r, here: sameHit(cur, at) ? at : null };
  };
  const docxStep = async (dir) => {
    const r = await docxFind();
    if (!r.total) {
      cur = null;
      return noMatch();
    }
    cur = r.hits[(dir > 0 ? r.next : r.next - (r.here ? 2 : 1) + 2 * r.total) % r.total];
    if (!el._nxSelectRange) throw new Error("Selecting found text needs the text editor, which is not attached.");
    if (!(await el._nxSelectRange(cur.bid, cur.from, cur.to, cur.chars))) throw new Error("The page holding the match is not drawn yet.");
    status(`${plural(r.total, "match", "matches")} found`, r.total);
  };
  const docxReplace = async (target) => {
    const r = await inner("fr-docx-replace", JSON.stringify({ ...textSpec(), replacement: o.replace, target }));
    cur = null;
    if (r.fr.replacements && el._nxAfterPaste) el._nxAfterPaste(r.k);
    await el._d.tick(); // the new text is painted before the next match is selected in it
    return r.fr;
  };
  const kept = (n) => (n ? ` ${plural(n, "match", "matches")} could not be changed here: accept or reject the tracked changes around ${n === 1 ? "it" : "them"} first.` : "");
  const docxReplaceOne = async () => {
    // Like Word: replace the match that is selected, then move on; with none selected, find the next one.
    const { here } = await docxFind();
    if (!here) return docxStep(1);
    const r = await docxReplace({ block: here.block, start: here.start });
    await docxStep(1);
    status(r.replacements ? `Replaced 1 occurrence. ${q(".nx-fr-status").textContent}` : kept(r.refused).trim(), r.replacements);
  };
  const docxReplaceAll = async () => {
    const r = await docxReplace(null);
    if (!r.replacements && !r.refused) return status("We couldn't find anything to replace.", 0);
    status(`All done. We made ${plural(r.replacements, "replacement")}.${kept(r.refused)}`, r.replacements);
  };

  const ACTIONS = {
    xlsx: {
      findNext: () => xlsxStep("next"),
      findPrev: () => xlsxStep("prev"),
      findAll: xlsxAll,
      replace: xlsxReplaceOne,
      replaceAll: xlsxReplaceAll,
    },
    pptx: { findNext: () => pptxStep(1), findPrev: () => pptxStep(-1), replace: pptxReplaceOne, replaceAll: pptxReplaceAll },
    docx: { findNext: () => docxStep(1), findPrev: () => docxStep(-1), replace: docxReplaceOne, replaceAll: docxReplaceAll },
  }[fmt];

  function build() {
    const v = sr.querySelector(".v");
    if (panel && panel.isConnected) return v;
    if (!v) throw new Error("Find and Replace needs the document surface.");
    const st = document.createElement("style");
    st.textContent = STYLE;
    sr.appendChild(st);
    panel = document.createElement("div");
    panel.className = "nx-fr";
    panel.hidden = true;
    el.dispatchEvent(new CustomEvent("nx-find-dialog"));
    panel.setAttribute("role", "dialog");
    panel.setAttribute("part", "dialog find-replace");
    panel.setAttribute("aria-label", "Find and Replace");
    panel.dataset.testid = "find-replace-dialog";
    panel.dataset.nxUi = "";
    panel.innerHTML =
      `<div class="nx-fr-tabs" role="tablist"><button type="button" role="tab" data-tab="find" data-testid="fr-tab-find">Find</button><button type="button" role="tab" data-tab="replace" data-testid="fr-tab-replace">Replace</button><button type="button" class="nx-fr-x" data-act="close" aria-label="Close" data-testid="fr-x">×</button></div>` +
      `<div class="nx-fr-body"><label class="nx-fr-f">Find what:<input type="text" data-k="find" data-testid="fr-find-what" autocomplete="off" spellcheck="false"></label>` +
      `<label class="nx-fr-f" data-r>Replace with:<input type="text" data-k="replace" data-testid="fr-replace-with" autocomplete="off" spellcheck="false"></label>` +
      `<div class="nx-fr-opts">${fmt === "xlsx" ? XLSX_OPTS : TEXT_OPTS}</div>` +
      `<div class="nx-fr-btns">${fmt === "xlsx" ? XLSX_BTNS : TEXT_BTNS}</div>` +
      `<div class="nx-fr-status" role="status" aria-live="polite" data-testid="fr-status"></div><div class="nx-fr-list" hidden></div></div>`;
    for (const f of panel.querySelectorAll("[data-k]")) {
      const k = f.dataset.k;
      if (f.type === "checkbox") f.checked = o[k];
      else f.value = o[k];
      f.addEventListener("input", () => {
        o[k] = f.type === "checkbox" ? f.checked : f.value;
        if (k !== "replace") cur = null; // another query: Find Next starts again from the selection
      });
    }
    for (const t of ["click", "dblclick", "wheel"]) panel.addEventListener(t, (e) => e.stopPropagation());
    panel.addEventListener("click", (e) => {
      const tab = e.target.closest("[data-tab]");
      if (tab) return show(tab.dataset.tab);
      const act = e.target.closest("[data-act]");
      if (act) return act.dataset.act === "close" ? close() : void queue(ACTIONS[act.dataset.act]);
      const row = e.target.closest("[data-testid=fr-hit]");
      if (row) void queue(() => xlsxGoto(row));
    });
    panel.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "s") {
        // Save works from the dialog too, as in Office.
        e.preventDefault();
        void queue(() => el.shellAction("cmd", "file.save"));
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        close();
      } else if (e.key === "Enter" && e.target.matches("input[type=text]")) {
        e.preventDefault();
        void queue(e.target.dataset.k === "replace" && panel.dataset.mode === "replace" ? ACTIONS.replace : e.shiftKey ? ACTIONS.findPrev : ACTIONS.findNext);
      } else if (e.key === "Enter" && e.shiftKey && !e.target.closest("[data-tab],[data-act=replace],[data-act=replaceAll],[data-act=close],tr[data-testid=fr-hit]")) {
        // Office: Shift+Enter is Find Previous wherever focus is in the dialog (a focused Find Next button included),
        // so cancel the button's own activation. Replace, Replace All, Close and the tabs keep Enter/Shift+Enter.
        e.preventDefault();
        void queue(ACTIONS.findPrev);
      } else if (e.key === "Enter" && e.target.matches("tr[data-testid=fr-hit]")) {
        e.preventDefault();
        void queue(() => xlsxGoto(e.target));
      }
    });
    v.appendChild(panel);
    return v;
  }

  function show(mode) {
    panel.dataset.mode = mode;
    for (const t of panel.querySelectorAll("[data-tab]")) t.setAttribute("aria-selected", String(t.dataset.tab === mode));
  }

  /** `query`: a search the host typed elsewhere (the header search box); it becomes the one query, with the caret after it. */
  function open(mode, query) {
    build();
    show(mode);
    panel.hidden = false;
    const f = q("[data-k=find]");
    if (typeof query === "string") {
      f.value = o.find = query;
      cur = null;
    }
    f.focus();
    if (typeof query === "string") f.setSelectionRange(query.length, query.length);
    else f.select();
    // A ribbon click hands focus back to the document right after the command ran: take it again if it was stolen.
    requestAnimationFrame(() => {
      if (!panel.contains(sr.activeElement)) f.focus();
    });
    el.dispatchEvent(new CustomEvent("nx-find-dialog"));
  }

  function close() {
    if (!panel || panel.hidden) return;
    panel.hidden = true;
    (el._nxpTa || sr.querySelector(".v")).focus({ preventScroll: true });
  }

  // The grid and the slide take pointer events on the surface (the slide captures the pointer on pointerdown, which
  // would steal this dialog's clicks): stop them before they reach the surface.
  for (const t of ["pointerdown", "pointerup", "mousedown", "mouseup"]) sr.addEventListener(t, (e) => panel && e.composedPath().includes(panel) && e.stopPropagation(), true);

  // Escape closes the open dialog even when a ribbon click handed the focus back to the document after it opened.
  el.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "Escape" || !panel || panel.hidden) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      close();
    },
    true,
  );

  // Ctrl+F / Ctrl+H anywhere in the document (capture: before the grid, the slide or the input proxy sees the key).
  el.addEventListener(
    "keydown",
    (e) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
      const k = e.key.toLowerCase();
      if (k !== "h" && (k !== "f" || fmt === "docx")) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      open(k === "f" ? "find" : "replace");
    },
    true,
  );

  // The ribbon's Find button (`find-open` with `dialog`) opens this dialog, not the Rust find bar. In a presentation every
  // way into Find is this dialog (one find UI, one query); the workbook's ribbon search box still uses the bar.
  if (fmt !== "docx") el.shellAction = async (op, arg = "") => {
    if (op === "find-close" && panel && !panel.hidden) {
      close();
      return inner("ui");
    }
    if (op === "find-open" && (arg === "dialog" || fmt === "pptx")) {
      open("find");
      return inner("ui");
    }
    return inner(op, arg);
  };
  el._nxFrOpen = open;
  /** The header search box: open Find with what was typed and go to the first match after the selection. */
  el._nxFrSearch = (query) => {
    open("find", query);
    return queue(ACTIONS.findNext);
  };
}
