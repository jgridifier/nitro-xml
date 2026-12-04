// SPDX-License-Identifier: MIT
// Docx Review (#628): Previous/Next change and the Reviewing Pane. Lazy; never on the eager budget.

/** Read-only worker query (never marks the document dirty). */
async function read(el, op, arg = "") {
  const d = el.document;
  d._events.flushNow();
  const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op, arg }));
  return JSON.parse(msg.result);
}

export async function listChanges(el) {
  return (await read(el, "review-changes")).changes || [];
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

/** Previous (-1) / Next (+1) change, wrapping. Returns the change jumped to. */
export async function stepChange(el, delta) {
  const list = await listChanges(el);
  if (!list.length) return null;
  const at = Number.isInteger(el._rvAt) ? el._rvAt : delta > 0 ? -1 : list.length;
  const next = (((at + delta) % list.length) + list.length) % list.length;
  el._rvAt = next;
  scrollToChange(el, list[next]);
  return list[next];
}

const KIND = { insert: "Inserted", delete: "Deleted", moveTo: "Moved to", moveFrom: "Moved from" };

/**
 * Mount the Reviewing Pane into an <aside>. `act(cmd)` runs a chrome command; `edit` shows
 * per-item Accept / Reject.
 */
export function mountReviewPane({ pane, el, edit }) {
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
        who.textContent = `${r.author || "Unknown"} · ${KIND[r.kind] || r.kind}`;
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
  el.addEventListener("nitro-change", again);
  el.addEventListener("nitro-track-changes", again);
  return { refresh };
}
