// SPDX-License-Identifier: MIT
/**
 * Data > Sort > Custom Sort dialog (#577): several levels, each a column and an order, and a
 * "My data has headers" switch. A native modal <dialog>, so focus stays inside it and Escape
 * cancels. Lazy: imported by `autofilter.js` the first time the command runs.
 */
import { applyChromePatch } from "./chrome-patch.js";

const STYLE = `
.xg-sd{width:min(560px,calc(100vw - 24px));border:1px solid var(--nx-border,#c8c6c4);border-radius:var(--nx-radius,4px);padding:16px 18px;
  background:var(--nx-bg,#fff);color:var(--nx-ink,#242424);font:13px/1.4 var(--nx-font-sans,"Segoe UI",system-ui,sans-serif)}
.xg-sd::backdrop{background:rgba(0,0,0,.25)}
.xg-sd h2{margin:0 0 10px;font-size:15px}
.xg-sd table{width:100%;border-collapse:collapse;margin:8px 0}
.xg-sd th{text-align:left;font-weight:600;padding:2px 4px}
.xg-sd td{padding:3px 4px}
.xg-sd select{width:100%;height:28px;font:inherit;color:inherit;background:var(--nx-bg,#fff);border:1px solid var(--nx-border,#c8c6c4);border-radius:3px}
.xg-sd button,.xg-sd select:focus-visible,.xg-sd input:focus-visible{font:inherit}
.xg-sd .bar{display:flex;gap:6px;flex-wrap:wrap;margin:6px 0}
.xg-sd .foot{display:flex;justify-content:flex-end;gap:6px;margin-top:12px}
.xg-sd button{height:28px;padding:0 12px;border:1px solid var(--nx-border,#c8c6c4);border-radius:3px;background:var(--nx-bg-subtle,#f3f2f1);color:inherit;cursor:pointer}
.xg-sd button:disabled{opacity:.55;cursor:default}
.xg-sd button:focus-visible,.xg-sd select:focus-visible,.xg-sd input:focus-visible{outline:2px solid var(--nx-accent,#107c41);outline-offset:1px}
.xg-sd .ok{background:var(--nx-accent,#107c41);border-color:transparent;color:var(--nx-accent-contrast,#fff);font-weight:600}
.xg-sd .err{color:#b3261e;min-height:1.4em;margin:4px 0 0}
`;

/** Open the dialog for the current selection. Resolves when it closes. */
export async function open(el, { hostAction, showAlert, withBusy, focusGrid }) {
  const sr = el.shadowRoot;
  const data = await hostAction(el, "host-sort-dialog", "");
  if (!data || !Array.isArray(data.columns)) throw new Error("There is no data to sort.");
  if (!sr.querySelector("style[data-xg-sd]")) {
    const st = document.createElement("style");
    st.dataset.xgSd = "";
    st.textContent = STYLE;
    sr.appendChild(st);
  }
  sr.querySelector("dialog.xg-sd")?.remove();

  const dlg = document.createElement("dialog");
  dlg.className = "xg-sd";
  dlg.setAttribute("part", "dialog");
  dlg.setAttribute("aria-labelledby", "xg-sd-t");
  dlg.setAttribute("data-testid", "sort-dialog");
  dlg.innerHTML = `
    <h2 id="xg-sd-t">Sort</h2>
    <label><input type="checkbox" data-s="hdr" data-testid="sort-header" /> My data has headers</label>
    <table><thead><tr><th scope="col">Level</th><th scope="col">Column</th><th scope="col">Sort On</th><th scope="col">Order</th></tr></thead><tbody></tbody></table>
    <div class="bar" role="group" aria-label="Levels">
      <button type="button" data-s="add" data-testid="sort-add">Add Level</button>
      <button type="button" data-s="del" data-testid="sort-del">Delete Level</button>
      <button type="button" data-s="copy" data-testid="sort-copy">Copy Level</button>
      <button type="button" data-s="up" aria-label="Move level up" data-testid="sort-up">Move Up</button>
      <button type="button" data-s="down" aria-label="Move level down" data-testid="sort-down">Move Down</button>
    </div>
    <p class="err" role="alert" data-s="err"></p>
    <div class="foot"><button type="button" class="ok" data-s="ok" data-testid="sort-ok">OK</button><button type="button" data-s="cancel" data-testid="sort-cancel">Cancel</button></div>`;
  sr.appendChild(dlg);

  const hdr = dlg.querySelector('[data-s="hdr"]');
  const body = dlg.querySelector("tbody");
  const err = dlg.querySelector('[data-s="err"]');
  hdr.checked = !!data.header;
  // levels: [{ col, asc }]; `at` is the selected row for Delete and Move.
  const levels = [{ col: data.activeCol, asc: true }];
  let at = 0;

  const label = (c) => (hdr.checked && c.header ? c.header : `Column ${c.label}`);
  function render() {
    body.replaceChildren();
    levels.forEach((lv, i) => {
      const tr = document.createElement("tr");
      const th = document.createElement("th");
      th.scope = "row";
      const radio = document.createElement("input");
      radio.type = "radio";
      radio.name = "xg-sd-level";
      radio.checked = i === at;
      radio.setAttribute("aria-label", i ? `Then by (level ${i + 1})` : "Sort by (level 1)");
      radio.addEventListener("change", () => (at = i));
      th.append(radio, document.createTextNode(i ? " Then by" : " Sort by"));
      const colSel = document.createElement("select");
      colSel.setAttribute("aria-label", `Column, level ${i + 1}`);
      colSel.dataset.testid = `sort-col-${i}`;
      for (const c of data.columns) colSel.add(new Option(label(c), String(c.col), false, c.col === lv.col));
      colSel.addEventListener("change", () => (lv.col = Number(colSel.value)));
      // The engine sorts by cell value only (no cell colour, font colour or icon), so that is the one choice.
      const onSel = document.createElement("select");
      onSel.setAttribute("aria-label", `Sort on, level ${i + 1}`);
      onSel.dataset.testid = `sort-on-${i}`;
      onSel.add(new Option("Cell Values", "value"));
      const ordSel = document.createElement("select");
      ordSel.setAttribute("aria-label", `Order, level ${i + 1}`);
      ordSel.dataset.testid = `sort-order-${i}`;
      ordSel.add(new Option("A to Z", "asc", false, lv.asc));
      ordSel.add(new Option("Z to A", "desc", false, !lv.asc));
      ordSel.addEventListener("change", () => (lv.asc = ordSel.value === "asc"));
      const td1 = document.createElement("td");
      td1.append(colSel);
      const td2 = document.createElement("td");
      td2.append(onSel);
      const td3 = document.createElement("td");
      td3.append(ordSel);
      tr.append(th, td1, td2, td3);
      body.append(tr);
    });
    dlg.querySelector('[data-s="del"]').disabled = levels.length < 2;
    dlg.querySelector('[data-s="up"]').disabled = at < 1;
    dlg.querySelector('[data-s="down"]').disabled = at >= levels.length - 1;
  }
  render();
  hdr.addEventListener("change", render);

  const done = new Promise((resolve) => dlg.addEventListener("close", resolve, { once: true }));
  dlg.addEventListener("click", async (e) => {
    const b = e.target.closest("button");
    const k = b?.dataset.s;
    if (!k) return;
    if (k === "add") {
      const used = new Set(levels.map((l) => l.col));
      const next = data.columns.find((c) => !used.has(c.col)) || data.columns[0];
      levels.push({ col: next.col, asc: true });
      at = levels.length - 1;
      render();
      dlg.querySelector(`[data-testid="sort-col-${at}"]`)?.focus();
    } else if (k === "copy") {
      // Excel copies the selected level just below it; the column then has to be changed before OK.
      levels.splice(at + 1, 0, { ...levels[at] });
      at += 1;
      render();
      dlg.querySelector(`[data-testid="sort-col-${at}"]`)?.focus();
    } else if (k === "del" && levels.length > 1) {
      levels.splice(at, 1);
      at = Math.min(at, levels.length - 1);
      render();
    } else if ((k === "up" && at > 0) || (k === "down" && at < levels.length - 1)) {
      const to = at + (k === "up" ? -1 : 1);
      [levels[at], levels[to]] = [levels[to], levels[at]];
      at = to;
      render();
      dlg.querySelector(`[data-s="${k}"]`)?.focus();
    } else if (k === "cancel") {
      dlg.close();
    } else if (k === "ok") {
      const cols = levels.map((l) => l.col);
      if (new Set(cols).size !== cols.length) {
        err.textContent = "Each column can be used once. Change or delete the repeated level.";
        return;
      }
      err.textContent = "";
      const spec = {
        command: "sortRange",
        sheet: data.sheet,
        row: data.row,
        col: data.activeCol,
        range: data.range,
        header: hdr.checked,
        levels: levels.map((l) => ({ col: l.col, ascending: l.asc })),
      };
      try {
        const raw = await withBusy("Sorting…", () => el.document.applyEdit(JSON.stringify(spec)));
        // An empty reply is fine; a non-empty one must parse, else the catch below surfaces the error.
        const patch = raw ? JSON.parse(raw) : null;
        if (patch && el._ch) applyChromePatch(el._ch, patch);
        dlg.close();
        el._tick();
        el.dispatchEvent(new CustomEvent("nitro-edit", { bubbles: true, composed: true }));
        el._dT?.touch?.();
      } catch (ex) {
        // Excel's own wording for a refusal; the dialog stays so the choices can change.
        err.textContent = String((ex && ex.message) || ex);
      }
    }
  });
  dlg.addEventListener("keydown", (e) => {
    e.stopPropagation();
    // Enter accepts from anywhere but a button (which Enter presses) and the level radios.
    if (e.key === "Enter" && !e.target.closest("button") && e.target.type !== "radio") {
      e.preventDefault();
      dlg.querySelector('[data-s="ok"]').click();
    }
  });
  dlg.showModal();
  dlg.querySelector(`[data-testid="sort-col-0"]`).focus();
  await done;
  dlg.remove();
  focusGrid();
}
