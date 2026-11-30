// SPDX-License-Identifier: MIT
// Insert/edit link box (Ctrl+K, Insert > Link) and the link hover card (#558). Lazy: only loaded
// when a link is inserted, edited or hovered. Every edit goes through the Rust `docx-link-*` ops, so
// validation (http/https/mailto only), bookmarks and undo all live in the engine.

const STYLE =
  ".nxl-dlg,.nxl-card{position:fixed;z-index:60;box-sizing:border-box;color:var(--nx-ink,#242424);background:var(--nx-bg,#fff);border:1px solid var(--nx-border,#e1dfdd);border-radius:var(--nx-radius,4px);box-shadow:0 6px 24px rgba(0,0,0,.22);font:13px/1.4 var(--nx-font-sans,system-ui,sans-serif)}" +
  ".nxl-dlg{top:20%;left:50%;transform:translateX(-50%);width:min(420px,92vw);padding:14px 16px}" +
  ".nxl-dlg h2{margin:0 0 10px;font-size:15px;font-weight:600}" +
  ".nxl-dlg label{display:block;margin:8px 0 2px;color:var(--nx-ink-muted,#605e5c)}" +
  ".nxl-dlg input,.nxl-dlg select{width:100%;box-sizing:border-box;padding:5px 7px;font:inherit;color:inherit;background:var(--nx-bg,#fff);border:1px solid var(--nx-border,#e1dfdd);border-radius:var(--nx-radius,4px)}" +
  ".nxl-dlg input:focus,.nxl-dlg select:focus,.nxl-dlg button:focus-visible,.nxl-card button:focus-visible{outline:2px solid var(--nx-accent,var(--acc,#185abd));outline-offset:1px}" +
  ".nxl-row{display:flex;gap:8px;justify-content:flex-end;margin-top:14px}" +
  ".nxl-row .nxl-gap{margin-right:auto}" +
  ".nxl-dlg button,.nxl-card button{font:inherit;color:inherit;padding:4px 12px;background:var(--nx-bg-subtle,#f3f2f1);border:1px solid var(--nx-border,#e1dfdd);border-radius:var(--nx-radius,4px);cursor:pointer}" +
  ".nxl-dlg button.nxl-ok{background:var(--nx-accent,var(--acc,#185abd));border-color:transparent;color:var(--nx-accent-contrast,#fff)}" +
  ".nxl-err{min-height:1.4em;margin-top:8px;color:var(--nx-ink,#242424);font-weight:600}" +
  ".nxl-card{padding:8px 10px;max-width:min(360px,92vw)}" +
  ".nxl-addr{margin-bottom:6px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}" +
  ".nxl-hint{color:var(--nx-ink-muted,#605e5c);font-size:12px;margin-bottom:6px}" +
  ".nxl-card .nxl-row{margin-top:0;justify-content:flex-start}";

const root = (el) => el.shadowRoot;
const mk = (tag, props = {}, kids = []) => {
  const n = Object.assign(document.createElement(tag), props);
  for (const k of kids) n.append(k);
  return n;
};
const testid = (n, id) => ((n.dataset.testid = id), n);

function ensureStyle(el) {
  const sr = root(el);
  if (sr.querySelector("style[data-nxl]")) return;
  const st = mk("style", { textContent: STYLE });
  st.dataset.nxl = "";
  sr.append(st);
}

/** Word-style friendliness: `www.x.com` -> https, `a@b.co` -> mailto. Rust still validates. */
export function normalizeAddress(raw) {
  const a = raw.trim();
  if (!a || /^[a-z][a-z0-9+.-]*:/i.test(a)) return a;
  if (/^[^\s@/]+@[^\s@/]+\.[^\s@/]+$/.test(a)) return `mailto:${a}`;
  return `https://${a}`;
}

/** Read-only shell op on the worker, bypassing the mut-frame paint wrapper (a read is not an edit). */
async function raw(el, op, arg) {
  const d = el.document;
  d._events.flushNow();
  const m = await d._request("sa", () => d._worker.postMessage({ type: "sa", op, arg }));
  return JSON.parse(m.result);
}

const msg = (e) => (e && e.message) || String(e);

/**
 * Open the link box. `spec` targets the text (`caret`, `sel:...`, `run:bid:i`); `done(result)` runs
 * after an edit with the Rust response so the caller can refresh its caret and selection.
 */
export async function openLinkBox(el, { spec, done, restore }) {
  ensureStyle(el);
  const sr = root(el);
  sr.querySelector(".nxl-dlg")?.remove();
  sr.querySelector(".nxl-card")?.remove();
  let info;
  let infoError = "";
  try {
    info = await raw(el, "docx-link-info", spec);
  } catch (e) {
    infoError = msg(e);
    info = { text: "", link: null, headings: [] };
  }
  const editing = !!info.link;
  const text = mk("input", { type: "text", value: info.link ? info.link.text : info.text, id: "nxl-text" });
  const addr = mk("input", { type: "text", value: (info.link && info.link.href) || "", id: "nxl-addr", placeholder: "https://" });
  addr.setAttribute("autocomplete", "off");
  const heads = mk("select", { id: "nxl-head" }, [mk("option", { value: "", textContent: "(none)" })]);
  for (const h of info.headings || []) {
    heads.append(mk("option", { value: String(h.block), textContent: `${"  ".repeat(Math.max(0, h.level - 1))}${h.text}` }));
    if (info.link && info.link.anchor && (h.bookmarks || []).includes(info.link.anchor)) heads.value = String(h.block);
  }
  const err = mk("div", { className: "nxl-err", textContent: infoError });
  err.setAttribute("role", "alert");
  const ok = mk("button", { type: "button", className: "nxl-ok", textContent: editing ? "Save" : "Insert" });
  const cancel = mk("button", { type: "button", textContent: "Cancel" });
  const remove = mk("button", { type: "button", className: "nxl-gap", textContent: "Remove link" });
  const heading = mk("h2", { id: "nxl-title", textContent: editing ? "Edit link" : "Insert link" });
  const dlg = mk("div", { className: "nxl-dlg" }, [
    heading,
    mk("label", { htmlFor: "nxl-text", textContent: "Text to display" }), text,
    mk("label", { htmlFor: "nxl-addr", textContent: "Address (http, https or mailto)" }), addr,
    mk("label", { htmlFor: "nxl-head", textContent: "Or place in this document" }), heads,
    err,
    mk("div", { className: "nxl-row" }, editing ? [remove, cancel, ok] : [cancel, ok]),
  ]);
  dlg.setAttribute("role", "dialog");
  dlg.setAttribute("aria-modal", "true");
  dlg.setAttribute("aria-labelledby", "nxl-title");
  testid(dlg, "link-dialog"); testid(text, "link-text"); testid(addr, "link-address"); testid(heads, "link-heading");
  testid(ok, "link-ok"); testid(cancel, "link-cancel"); testid(remove, "link-remove"); testid(err, "link-error");
  sr.append(dlg);

  const close = () => { dlg.remove(); restore && restore(); };
  const fail = (e) => { err.textContent = msg(e); };
  // Typing an address and picking a heading are alternatives; the last one touched wins.
  addr.addEventListener("input", () => { if (addr.value) heads.value = ""; });
  heads.addEventListener("change", () => { if (heads.value) addr.value = ""; });
  const submit = async () => {
    const payload = { spec, text: text.value };
    if (heads.value) payload.headingBlock = Number(heads.value);
    else payload.href = normalizeAddress(addr.value);
    ok.disabled = true;
    try {
      const r = await el.shellAction("docx-link-set", JSON.stringify(payload));
      close();
      done && done(r);
    } catch (e) {
      fail(e);
    } finally {
      ok.disabled = false;
    }
  };
  ok.addEventListener("click", submit);
  cancel.addEventListener("click", close);
  remove.addEventListener("click", async () => {
    try {
      const r = await el.shellAction("docx-link-remove", spec);
      close();
      done && done(r);
    } catch (e) {
      fail(e);
    }
  });
  dlg.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape") { ev.stopPropagation(); ev.preventDefault(); close(); }
    else if (ev.key === "Enter" && ev.target.tagName !== "BUTTON") { ev.stopPropagation(); ev.preventDefault(); void submit(); }
    else if (ev.key === "Tab") {
      const f = [...dlg.querySelectorAll("input,select,button")].filter((n) => !n.disabled);
      const i = f.indexOf(sr.activeElement);
      const next = f[(i + (ev.shiftKey ? f.length - 1 : 1)) % f.length];
      ev.preventDefault();
      next.focus();
    }
    // Keep typing inside the box away from the document key handlers.
    if (ev.key !== "Tab") ev.stopPropagation();
  }, true);
  (info.text || info.link ? addr : text).focus();
  return dlg;
}

let hoverTimer = 0;
let hideTimer = 0;

/** Show the link card for the `[data-run]` span `node`, if Rust says that run is a link. */
export function hoverLink(el, node, { done, restore }) {
  clearTimeout(hideTimer);
  clearTimeout(hoverTimer);
  hoverTimer = setTimeout(async () => {
    const block = node.closest("[data-bid]");
    if (!block || !node.isConnected) return;
    const bid = block.dataset.bid;
    const run = node.dataset.run;
    const sr = root(el);
    if (sr.querySelector(".nxl-card")?.dataset.key === `${bid}:${run}`) return;
    let hit;
    try {
      hit = await raw(el, "hyperlink-block", `${bid},${run}`);
    } catch (e) {
      return void el.dispatchEvent(new CustomEvent("error", { detail: e, bubbles: true, composed: true }));
    }
    sr.querySelector(".nxl-card")?.remove();
    if (!hit || !hit.p || !node.isConnected) return;
    ensureStyle(el);
    const label = hit.p.target || `Place in this document: ${hit.p.location}`;
    const status = mk("div", { className: "nxl-hint", textContent: "Ctrl+Click to follow link" });
    const copy = testid(mk("button", { type: "button", textContent: "Copy" }), "link-copy");
    const edit = testid(mk("button", { type: "button", textContent: "Edit" }), "link-edit");
    const rm = testid(mk("button", { type: "button", textContent: "Remove" }), "link-card-remove");
    const card = mk("div", { className: "nxl-card" }, [
      testid(mk("div", { className: "nxl-addr", textContent: label, title: label }), "link-card-address"),
      status,
      mk("div", { className: "nxl-row" }, [copy, edit, rm]),
    ]);
    card.dataset.key = `${bid}:${run}`;
    testid(card, "link-card");
    const r = node.getBoundingClientRect();
    card.style.left = `${Math.max(8, Math.min(r.left, innerWidth - 380))}px`;
    card.style.top = `${r.bottom + 4}px`;
    card.addEventListener("pointerenter", () => clearTimeout(hideTimer));
    card.addEventListener("pointerleave", () => hideLink(el));
    copy.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(hit.p.target || `#${hit.p.location}`);
        status.textContent = "Copied";
      } catch (e) {
        status.textContent = `Copy failed: ${msg(e)}`;
      }
    });
    edit.addEventListener("click", () => {
      card.remove();
      void openLinkBox(el, { spec: `run:${bid}:${run}`, done, restore });
    });
    rm.addEventListener("click", async () => {
      card.remove();
      try {
        done && done(await el.shellAction("docx-link-remove", `run:${bid}:${run}`));
      } catch (e) {
        el.dispatchEvent(new CustomEvent("error", { detail: e, bubbles: true, composed: true }));
      }
    });
    // The card describes this link at this moment: any key or press outside it (undo, typing,
    // a click elsewhere) retires it so it never outlives the link it shows.
    const retire = (ev) => {
      if (ev.type === "pointerdown" && card.contains(ev.composedPath()[0])) return;
      card.remove();
      sr.removeEventListener("keydown", retire, true);
      sr.removeEventListener("pointerdown", retire, true);
    };
    sr.addEventListener("keydown", retire, true);
    sr.addEventListener("pointerdown", retire, true);
    sr.append(card);
  }, 250);
}

/** Hide the card shortly after the pointer leaves the link (unless it moved onto the card). */
export function hideLink(el) {
  clearTimeout(hoverTimer);
  clearTimeout(hideTimer);
  hideTimer = setTimeout(() => {
    const card = root(el).querySelector(".nxl-card");
    if (card && !card.matches(":hover")) card.remove();
  }, 350);
}
