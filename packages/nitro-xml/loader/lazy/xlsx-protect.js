// SPDX-License-Identifier: MIT
/**
 * Review > Protect Sheet / Unprotect Sheet (#1466). Lazy: loaded by `xlsx-rules.js` with the first use. The engine
 * (`host-protection`) hashes and checks a password; the `protectSheet` edit carries only the hash, so a password is never
 * in an edit event, the undo history or the file. What a protected sheet refuses is decided by the engine, for typing,
 * the ribbon and `applyEdit` alike.
 */
import { hostAction } from "./autofilter.js";
import { cleanMessage, edited, openDialog, runEdit } from "./xlsx-dialog-kit.js";

/** What people may still do on the sheet, as Excel's list words it. */
const ALLOW = [
  ["formatCells", "Format cells"],
  ["formatColumns", "Format columns"],
  ["formatRows", "Format rows"],
  ["insertColumns", "Insert columns"],
  ["insertRows", "Insert rows"],
  ["insertHyperlinks", "Insert hyperlinks"],
  ["deleteColumns", "Delete columns"],
  ["deleteRows", "Delete rows"],
  ["sort", "Sort"],
  ["autoFilter", "Use AutoFilter"],
  ["pivotTables", "Use PivotTable and PivotChart"],
  ["objects", "Edit objects"],
  ["scenarios", "Edit scenarios"],
];

const ask = (el, spec = {}) => hostAction(el, "host-protection", JSON.stringify(spec));

/** A dialog whose OK runs `ok`; a refusal is shown in place and the dialog stays. */
function form(el, testid, title, html, ok) {
  const { dlg, done } = openDialog(el, {
    testid,
    title,
    html: `${html}<p class="err" role="alert" data-testid="${testid}-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="${testid}-ok">OK</button><button type="button" data-testid="${testid}-cancel">Cancel</button></div>`,
  });
  dlg.style.width = "min(380px,calc(100vw - 24px))";
  const okBtn = dlg.querySelector(".foot .ok");
  const err = dlg.querySelector(".err");
  dlg.querySelector(`[data-testid="${testid}-cancel"]`).addEventListener("click", () => dlg.close());
  let busy = false;
  okBtn.addEventListener("click", async () => {
    if (busy) return;
    busy = true;
    err.textContent = "";
    try {
      await ok(dlg);
      dlg.close();
      edited(el);
    } catch (e) {
      err.textContent = cleanMessage(e);
      dlg.querySelector("input[type=password]:not([hidden])")?.select();
    } finally {
      busy = false;
    }
  });
  dlg.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      okBtn.click();
    }
  });
  return { dlg, done };
}

const PASSWORD = (testid, label) => `<label>${label}<input type="password" autocomplete="new-password" data-testid="${testid}"></label>`;

function protect(el, at) {
  const boxes = ALLOW.map(([k, l]) => `<label style="display:flex;align-items:center;gap:6px;padding:2px 0"><input type="checkbox" data-allow="${k}" data-testid="protect-allow-${k}">${l}</label>`).join("");
  const { dlg, done } = form(
    el,
    "protect-sheet",
    "Protect Sheet",
    `<p style="margin:0 0 8px">Cells that are locked can't be changed while the sheet is protected. Every cell is locked until you turn Locked off for it in Format Cells &gt; Protection.</p>
${PASSWORD("protect-password", "Password to unprotect the sheet (optional)")}
<div data-again hidden style="margin-top:8px">${PASSWORD("protect-password-again", "Type the password again")}<p style="margin:4px 0 0;color:var(--mut,var(--nx-ink-muted,#605e5c))">If you forget it, it can't be recovered.</p></div>
<p style="margin:10px 0 4px" id="nx-prot-allow">Let people who use this sheet:</p>
<div role="group" aria-labelledby="nx-prot-allow" style="max-height:min(230px,36vh);overflow:auto;padding:4px 8px;border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r,var(--nx-radius,4px))">${boxes}</div>`,
    async (d) => {
      const allow = {};
      for (const b of d.querySelectorAll("[data-allow]")) allow[b.dataset.allow] = b.checked;
      let hash = null;
      if (first.value) {
        if (first.value !== again.value) throw new Error("The two passwords are not the same.");
        const salt = [...crypto.getRandomValues(new Uint8Array(16))];
        ({ hash } = await ask(el, { password: first.value, salt }));
      }
      await runEdit(el, { command: "protectSheet", sheet: at.sheet, allow, ...(hash ? { hash } : {}) });
    },
  );
  const first = dlg.querySelector("[data-testid=protect-password]");
  const again = dlg.querySelector("[data-testid=protect-password-again]");
  first.addEventListener("input", () => (dlg.querySelector("[data-again]").hidden = !first.value));
  first.focus();
  return done;
}

function unprotect(el, at) {
  const { dlg, done } = form(el, "unprotect-sheet", "Unprotect Sheet", PASSWORD("unprotect-password", "Password"), async (d) => {
    const { hash } = await ask(el, { check: d.querySelector("input").value });
    await runEdit(el, { command: "protectSheet", sheet: at.sheet, protect: false, hash });
  });
  dlg.querySelector("input").focus();
  return done;
}

/** The button: Protect Sheet, or Unprotect Sheet (which asks for a password only when there is one). */
export async function open(el) {
  const at = await ask(el);
  if (at.state === "2") return unprotect(el, at);
  if (!at.state) return protect(el, at);
  await runEdit(el, { command: "protectSheet", sheet: at.sheet, protect: false });
  edited(el);
}
