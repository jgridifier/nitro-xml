// SPDX-License-Identifier: MIT
// Docx Review (#628): Previous/Next change, the Reviewing Pane and the host revision API
// (getRevisions / acceptRevision / rejectRevision / acceptAll / rejectAll). Lazy; never on the eager budget.
import { hostRead, nitroError } from "./s.js";

/** Read-only worker query (never marks the document dirty). */
async function read(el, op, arg = "") {
  const d = el.document;
  d._events.flushNow();
  const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op, arg }));
  return JSON.parse(msg.result);
}

export async function listChanges(el) {
  const r = await read(el, "review-changes");
  // The file's own Track Changes setting seeds the toggle until the host sets one (#1073); no engine command, it already starts tracked.
  if (r.tracking && el._tc === undefined) el._tc = true;
  return r.changes || [];
}

/** Scroll the page DOM to the block holding a change (no caret needed, so it works read-only). */
export function scrollToChange(el, change) {
  const dom = el._r;
  const block = dom && dom.querySelector(`[data-bid="${CSS.escape(change.bid)}"]`);
  if (!block) return false;
  const top = block.getBoundingClientRect().top - dom.getBoundingClientRect().top;
  dom.scrollTop += top - 80;
  return true;
}

/** Previous (-1) / Next (+1) change, wrapping. Selects the change's text when the page is editable and
 *  scrolls it into view either way. Returns the change jumped to. */
export async function stepChange(el, delta) {
  const list = await listChanges(el);
  if (!list.length) return null;
  const at = Number.isInteger(el._rvAt) ? el._rvAt : delta > 0 ? -1 : list.length;
  const next = (((at + delta) % list.length) + list.length) % list.length;
  el._rvAt = next;
  const change = list[next];
  el._rvSel = null;
  scrollToChange(el, change);
  if (el._nxSelectRange) {
    const dom = el._r;
    const bid = dom && dom.querySelector(`[data-bid="${CSS.escape(change.pid)}"]`) ? change.pid : change.bid;
    if (await el._nxSelectRange(bid, change.start, change.end, change.chars)) el._rvSel = { id: change.id, text: change.text };
  }
  return change;
}

/** `getRevisions()`: the document's tracked changes as `schema: 1` JSON, in document order. Works read-only. */
export async function getRevisions(el) {
  if (!el.document) throw nitroError("no_document", "getRevisions() needs a loaded document");
  const r = await hostRead(el, "host-revisions", "");
  return {
    schema: 1,
    format: "docx",
    count: r.count,
    revisions: r.revisions.map((x) => ({
      id: x.id,
      kind: x.kind,
      author: x.author,
      date: x.date ?? null,
      text: x.text,
      color: x.color,
      paragraphMark: x.paragraphMark,
      block: x.bid,
    })),
  };
}

/** `acceptRevision(id)` / `rejectRevision(id)` (with `id`) and `acceptAll()` / `rejectAll()` (without): one undo step.
 *  Rejects with NitroError `no_document`, `bad_argument`, `unsupported`, `read_only`, `revision_not_found`,
 *  `no_revisions`, `revision_unresolvable` (a paragraph-mark change that cannot be written faithfully). */
export async function resolveRevision(el, action, ...rest) {
  const all = rest.length === 0;
  const verb = all ? `${action}All` : `${action}Revision`;
  if (!el.document) throw nitroError("no_document", `${verb}() needs a loaded document`);
  let id;
  if (!all) {
    id = rest[0];
    if (typeof id === "number" && Number.isInteger(id)) id = String(id);
    if (typeof id !== "string" || !id) throw nitroError("bad_argument", `${verb}: id must be a revision id from getRevisions()`);
  }
  const { cmd } = await hostRead(el, "host-review-check", JSON.stringify({ action, id }));
  try {
    await el.shellAction("cmd", cmd);
  } catch (e) {
    throw nitroError("edit_failed", e && e.message ? e.message : String(e), e);
  }
}

const KIND = { insert: "Inserted", delete: "Deleted", moveTo: "Moved to", moveFrom: "Moved from", formatChange: "Formatted", paragraphChange: "Paragraph formatted" };

/**
 * Mount the Reviewing Pane into an <aside>. `act(cmd)` runs a chrome command; `edit` shows
 * per-item Accept / Reject. `signal` ends the listeners on the element.
 */
export function mountReviewPane({ pane, el, edit, signal }) {
  pane.innerHTML = `<div class="rv-head"><strong>Revisions</strong><span class="rv-count"></span></div><div class="rv-list" role="list"></div>`;
  const list = pane.querySelector(".rv-list");
  const count = pane.querySelector(".rv-count");
  let busy = false;
  async function refresh() {
    if (busy || pane.hidden) return;
    busy = true;
    try {
      const rows = await listChanges(el);
      count.textContent = rows.length ? `${rows.length} change${rows.length === 1 ? "" : "s"}` : "";
      list.replaceChildren();
      if (!rows.length) {
        const empty = document.createElement("p");
        empty.className = "rv-empty";
        empty.textContent = "No tracked changes";
        list.append(empty);
      }
      rows.forEach((r, i) => {
        const item = document.createElement("div");
        item.className = "rv-item";
        item.setAttribute("role", "listitem");
        item.dataset.id = r.id;
        const head = document.createElement("button");
        head.type = "button";
        head.className = "rv-open";
        head.style.setProperty("--rv", r.color);
        const who = document.createElement("span");
        who.className = "rv-who";
        who.textContent = `${r.author || "Unknown"} · ${KIND[r.kind] || r.kind}${r.paragraphMark ? " paragraph mark" : ""}`;
        const when = document.createElement("span");
        when.className = "rv-when";
        when.textContent = r.date ? r.date.replace("T", " ").replace(/:\d\dZ$/, "") : "";
        const txt = document.createElement("span");
        txt.className = "rv-text";
        txt.textContent = r.text.length > 90 ? r.text.slice(0, 90) + "…" : r.text;
        head.append(who, when, txt);
        head.addEventListener("click", () => {
          el._rvAt = i;
          scrollToChange(el, r);
        });
        item.append(head);
        if (edit) {
          const bar = document.createElement("div");
          bar.className = "rv-actions";
          for (const [label, cmd] of [["Accept", "accept"], ["Reject", "reject"]]) {
            const b = document.createElement("button");
            b.type = "button";
            b.textContent = label;
            b.setAttribute("aria-label", `${label} change by ${r.author || "Unknown"}`);
            b.addEventListener("click", async () => {
              try {
                await el.shellAction("cmd", `review.${cmd}-id=${r.id}`);
              } catch (e) {
                el._emitError && el._emitError(e);
              }
              busy = false;
              await refresh();
            });
            bar.append(b);
          }
          item.append(bar);
        }
        list.append(item);
      });
    } catch (e) {
      el._emitError && el._emitError(e);
    } finally {
      busy = false;
    }
  }
  const again = () => void refresh();
  el.addEventListener("nitro-change", again, { signal });
  el.addEventListener("nitro-track-changes", again, { signal });
  return { refresh };
}
