// SPDX-License-Identifier: MIT
/**
 * Docx and pptx spelling squiggles (#685; lazy, off the first-load budget).
 *
 * A read-only overlay: it reads the painted text, asks Rust (`spell-check` / `spell-tokens`) or a
 * host `spellchecker` which words are wrong, and draws red wavy underlines in a layer that is not
 * part of the document. Nothing here touches the saved file, undo history or dirty state; the one
 * edit, accepting a suggestion, goes through `docx-spell-replace` as a single undo step.
 *
 * Host controls (properties/attributes on the element):
 *   spellcheck="false" | el.spellcheck = false   turn the overlay off (the dictionary is never fetched)
 *   el.spellchecker = { check(words, lang) => string[] | Promise<string[]>, suggest?(word, lang) }
 *       `check` receives the candidate words (skip rules already applied) and returns the misspelled
 *       ones; when set it replaces the built-in dictionary.
 *   el.spellDictionaryUrl                        override the en-US word list location
 * The word list is fetched on the first pointer or key interaction, not at open.
 */
import { linesNear } from "./docx-pages.js";

const STYLE =
  ".nxs{position:absolute;z-index:3;pointer-events:none;top:0;left:0;width:100%;height:100%;overflow:hidden}" +
  ".nxs-r{position:absolute;height:3px;background:url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='6' height='3'%3E%3Cpath d='M0 2.5 1.5.5 3 2.5 4.5.5 6 2.5' fill='none' stroke='%23d13438' stroke-width='1'/%3E%3C/svg%3E\") repeat-x left bottom}" +
  ".nxs-m{position:fixed;z-index:50;min-width:180px;background:#fff;color:#201f1e;border:1px solid #c8c6c4;border-radius:4px;" +
  "box-shadow:0 4px 12px rgba(0,0,0,.2);padding:4px 0;font:13px system-ui,sans-serif}" +
  ".nxs-m button{display:block;width:100%;text-align:left;border:0;background:none;padding:6px 14px;font:inherit;color:inherit;cursor:pointer}" +
  ".nxs-m button:hover,.nxs-m button:focus{background:#e1dfdd;outline:0}" +
  ".nxs-m hr{border:0;border-top:1px solid #e1dfdd;margin:4px 0}" +
  ".nxs-m .nxs-w{font-weight:600}" +
  ".nxs-m .nxs-n{padding:6px 14px;color:#605e5c}";

const IDLE_MS = 300;
const MARGIN_PX = 300;
const MAX_PARAS_PER_PASS = 200;

/**
 * Where the word at `start..end` of `was` begins in the edited text `now`, null when the edit touched the word. Spaces
 * are left out of the comparison: an edit can move a line break, which is painted in the place of a space.
 */
export function placeOf(was, now, start, end) {
  if (was === now) return start;
  const bare = (s) => s.replace(/\s+/g, "");
  const a = bare(was);
  const b = bare(now);
  const max = Math.min(a.length, b.length);
  let head = 0;
  while (head < max && a[head] === b[head]) head++;
  let tail = 0;
  while (tail < max - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++;
  const word = was.slice(start, end);
  let nth = bare(was.slice(0, start)).length;
  if (nth + word.length > head) {
    if (nth < a.length - tail) return null;
    nth += b.length - a.length;
  }
  let at = -1;
  for (let left = nth; left >= 0; ) if (!/\s/.test(now[++at])) left--;
  const letter = /[\p{L}\p{N}'’]/u;
  const whole = now.startsWith(word, at) && !letter.test(now[at - 1] || "") && !letter.test(now[at + word.length] || "");
  return whole ? at : null;
}

export function attach(el) {
  if (el._nxs) return;
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  const dom = sr && sr.querySelector(".dom");
  if (!v || !dom) return;
  el._nxs = 1;
  const ac = new AbortController();
  const listen = (t, type, fn, o) => t.addEventListener(type, fn, { ...(o || {}), signal: ac.signal });

  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);
  const layer = document.createElement("div");
  layer.className = "nxs";
  layer.part = "spell";
  v.appendChild(layer);
  const lines = layer.appendChild(document.createElement("div"));

  const pptx = el.tagName === "NITRO-PPTX";
  let engaged = false;
  let dictState = 0; // 0 none, 1 loading, 2 ready, 3 failed
  let timer = 0;
  let gen = 0;
  let marks = []; // [{ bid, start, end, word, rects:[{l,t,w,h}] , text }]
  let drawnAt = [0, 0]; // the surface's scroll position when `marks` were drawn
  let menu = null;
  let order = []; // bids of the last checked paragraphs, document order
  const ignored = new Set(); // lower-cased, for the host-checker path
  const cache = new Map(); // paragraph text -> misspelled tokens
  /** Fallback proofing language when neither the run nor the document says: host `lang` attribute, else en-US. */
  const fallbackLang = () => el.spellLang || el.getAttribute("lang") || "en-US";
  const isEn = (l) => /^en(-|_|$)/i.test(l);
  const enabled = () => el.getAttribute("spellcheck") !== "false" && el.spellcheck !== false;
  const host = () => (el.spellchecker && typeof el.spellchecker.check === "function" ? el.spellchecker : null);
  /** Read-only worker query: bypasses the mut-frame wrapper (which strips payloads), never marks dirty. */
  const shell = async (op, arg) => {
    const d = el.document;
    if (!d || !d._worker) return {};
    d._events && d._events.flushNow && d._events.flushNow();
    const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op, arg: String(arg) }));
    return JSON.parse(msg.result || "{}");
  };
  // docx: the line-break separator is virtual; pptx: "\n" between paragraphs is a real counted char.
  const plain = (s) => (pptx ? s : s.replace(/\n/g, ""));
  const cpLen = (s) => {
    let n = 0;
    for (const _ of s) n++;
    return n;
  };

  const ensureDict = async () => {
    if (dictState || host() || !enabled()) return;
    dictState = 1;
    try {
      const url = el.spellDictionaryUrl || new URL("./dict/en-US.txt", import.meta.url);
      const res = await fetch(url);
      if (!res.ok) throw new Error(`dictionary ${res.status}`);
      await shell("spell-dict", await res.text());
      dictState = 2;
      cache.clear();
      schedule(0);
    } catch (e) {
      dictState = 3;
      el.dispatchEvent(new CustomEvent("nitro-error", { detail: { code: "spell_dictionary", message: String(e && e.message || e) }, bubbles: true }));
    }
  };

  /** Painted paragraphs near the viewport: [{ bid, text, segs:[{ node, start }] }] (UTF-16 offsets). */
  /** pptx: one paragraph per text shape; the shape's flat text joins its paragraphs with a real "\n". */
  const visiblePptxParas = () => {
    const vp = dom.getBoundingClientRect();
    const out = [];
    for (const shape of dom.querySelectorAll('[data-pptx-kind="text"], [data-pptx-kind="shape"]')) {
      const id = shape.dataset.elementId;
      const sr0 = shape.getBoundingClientRect();
      if (!id || sr0.bottom < vp.top - MARGIN_PX || sr0.top > vp.bottom + MARGIN_PX) continue;
      const p = { bid: id, text: "", segs: [], near: true };
      shape.querySelectorAll(".pptxv-para").forEach((para, i) => {
        if (i) p.text += "\n";
        for (const sp of para.querySelectorAll("span")) {
          const n = sp.firstChild;
          if (sp.hasAttribute("data-pptx-bullet-marker") || !n || n.nodeType !== 3 || !n.data) continue;
          p.segs.push({ node: n, start: p.text.length });
          p.text += n.data;
        }
      });
      if (p.text.trim()) out.push(p);
    }
    return out.slice(0, MAX_PARAS_PER_PASS);
  };

  const visibleParas = () => {
    if (pptx) return visiblePptxParas();
    const vp = dom.getBoundingClientRect();
    const top = vp.top - MARGIN_PX;
    const bottom = vp.bottom + MARGIN_PX;
    const byBid = new Map();
    // Only the pages around the viewport: a paragraph that runs onto the next page is still whole, and the
    // cost stays O(visible) however long the document is.
    for (const line of linesNear(dom)) {
      const block = line.closest("[data-bid]");
      const lr = line.getBoundingClientRect();
      const near = lr.bottom >= top && lr.top <= bottom;
      let p = byBid.get(block.dataset.bid);
      if (!p) {
        p = { bid: block.dataset.bid, text: "", segs: [], near: false };
        byBid.set(block.dataset.bid, p);
      }
      p.near = p.near || near;
      // Wrapped lines drop the break space: keep words on different lines apart for the checker.
      // The separator is virtual: addressing (`plain`) strips it again.
      if (p.segs.length && p.lastLine !== line) p.text += "\n";
      p.lastLine = line;
      for (const c of line.children) {
        const n = c.tagName === "SPAN" ? c.firstChild : null;
        if (n && n.nodeType === 3 && n.data) {
          p.segs.push({ node: n, start: p.text.length });
          p.text += n.data;
        }
      }
    }
    return [...byBid.values()].filter((p) => p.near && p.text.trim()).slice(0, MAX_PARAS_PER_PASS);
  };

  const keyOf = (p) => p.lang + "\u0000" + p.text;
  const misspelled = async (paras) => {
    const todo = paras.filter((p) => !cache.has(keyOf(p)));
    if (todo.length) {
      const h = host();
      if (h) {
        const r = await shell("spell-tokens", JSON.stringify(todo.map((p) => p.text)));
        const toks = r.t || [];
        const byLang = new Map(); // lang -> Set of words
        todo.forEach((p, i) => {
          let set = byLang.get(p.lang);
          if (!set) byLang.set(p.lang, (set = new Set()));
          for (const t of toks[i] || []) if (!ignored.has(t[2].toLowerCase())) set.add(t[2]);
        });
        const bad = new Map();
        for (const [l, set] of byLang) {
          let list = [];
          try {
            list = (set.size && (await h.check([...set], l))) || [];
          } catch (e) {
            el.dispatchEvent(new CustomEvent("nitro-error", { detail: { code: "spell_host", message: String((e && e.message) || e) }, bubbles: true }));
          }
          bad.set(l, new Set(list));
        }
        todo.forEach((p, i) => cache.set(keyOf(p), (toks[i] || []).filter((t) => bad.get(p.lang).has(t[2]))));
      } else if (dictState === 2) {
        const en = todo.filter((p) => isEn(p.lang));
        const r = en.length ? await shell("spell-check", JSON.stringify(en.map((p) => p.text))) : {};
        todo.forEach((p) => cache.set(keyOf(p), []));
        en.forEach((p, i) => cache.set(keyOf(p), (r.t || [])[i] || []));
      }
    }
    return paras.map((p) => cache.get(keyOf(p)) || []);
  };

  /** Proofing language per paragraph: first run's `w:lang`, else the document default, else the host fallback. */
  const assignLangs = async (paras) => {
    const r = paras.length ? await shell("spell-lang", JSON.stringify(paras.map((p) => p.bid))) : {};
    paras.forEach((p, i) => {
      p.lang = (el.spellLang || (r.p && r.p[i]) || r.d || fallbackLang()).replace("_", "-");
    });
  };

  const rangeRects = (p, start, end) => {
    const at = (off) => {
      for (let i = p.segs.length - 1; i >= 0; i--) {
        const s = p.segs[i];
        if (off >= s.start) return [s.node, Math.min(off - s.start, s.node.data.length)];
      }
      return null;
    };
    const a = at(start);
    // End offsets sit between characters: attach them to the segment that contains the last char.
    const b = at(Math.max(start, end - 1));
    if (!a || !b) return [];
    const rng = document.createRange();
    try {
      rng.setStart(a[0], a[1]);
      rng.setEnd(b[0], Math.min(b[1] + (end - Math.max(start, end - 1)), b[0].data.length));
    } catch (_) {
      return [];
    }
    return [...rng.getClientRects()].filter((r) => r.width >= 1 && r.height >= 1);
  };

  /** Draw the underlines of `found` (`[paragraph, start, end, word]`, offsets into the paragraph as painted now). */
  const draw = (found) => {
    const vr = v.getBoundingClientRect();
    marks = [];
    for (const [p, start, end, word] of found) {
      const rects = rangeRects(p, start, end).map((r) => ({ l: r.left - vr.left, t: r.bottom - vr.top - 3, w: r.width, h: 3, cl: r.left, ct: r.top, cr: r.right, cb: r.bottom }));
      if (rects.length) marks.push({ r0: 0, bid: p.bid, lang: p.lang, start, end, word, text: p.text, rects });
    }
    lines.textContent = lines.style.transform = "";
    drawnAt = [dom.scrollLeft, dom.scrollTop];
    for (const m of marks) {
      m.r0 = lines.children.length;
      for (const q of m.rects) {
        const d = lines.appendChild(document.createElement("div"));
        d.className = "nxs-r";
        d.style.cssText = `left:${q.l}px;top:${q.t}px;width:${q.w}px`;
      }
    }
    el._nxSpell = marks.map((m) => ({ r0: m.r0, bid: m.bid, word: m.word, start: m.start, end: m.end }));
  };

  /**
   * The text was just repainted: move each underline with its word before the frame shows. The check itself waits for
   * a pause in the typing; until then a word the edit touched has no underline.
   */
  let moving = 0;
  const follow = () => {
    moving = 0;
    if (!marks.length || !enabled()) return;
    const now = new Map(visibleParas().map((p) => [p.bid, p]));
    const found = [];
    for (const m of marks) {
      const p = now.get(m.bid);
      if (!p) continue;
      p.lang = m.lang;
      const start = placeOf(m.text, p.text, m.start, m.end);
      if (start !== null) found.push([p, start, start + m.end - m.start, m.word]);
    }
    draw(found);
  };

  const run = async () => {
    timer = 0;
    const mine = ++gen;
    if (!enabled()) {
      draw([]);
      return;
    }
    const paras = visibleParas();
    await assignLangs(paras);
    if (mine !== gen) return;
    if (!host() && dictState !== 2) {
      // Fetch the dictionary only when some visible text is English (non-en docs rely on a host checker).
      if (engaged && !dictState && paras.some((p) => isEn(p.lang))) void ensureDict();
      return;
    }
    const res = await misspelled(paras);
    if (mine !== gen) return;
    draw(paras.flatMap((p, i) => res[i].map(([a, b, word]) => [p, a, b, word])));
    order = paras.map((p) => p.bid);
    const langs = new Set(paras.map((p) => p.lang));
    el.dispatchEvent(new CustomEvent("nitro-spell", { detail: { count: marks.length, lang: langs.size === 1 ? [...langs][0] : paras.length ? [...langs][0] : fallbackLang() }, bubbles: true }));
  };

  function schedule(ms = IDLE_MS) {
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => {
      // A check belongs to the document it started on. If that document is replaced or disposed while a query is in
      // flight, its rejection ("document disposed") is stale: drop it rather than report it against the new document.
      const d = el._d;
      const mine = gen + 1;
      run().catch((e) => {
        if (el._d !== d || !d || !d._worker || gen !== mine) return;
        el.dispatchEvent(new CustomEvent("nitro-error", { detail: { code: "spell_check", message: String((e && e.message) || e) }, bubbles: true }));
      });
    }, ms);
  }

  const closeMenu = () => {
    if (menu) menu.remove();
    menu = null;
  };

  const suggestions = async (word, langOf) => {
    const h = host();
    if (h) {
      try {
        return (typeof h.suggest === "function" ? await h.suggest(word, langOf) : []) || [];
      } catch (_) {
        return [];
      }
    }
    return (await shell("spell-suggest", word)).s || [];
  };

  const replaceMark = async (m, word) => {
    const total = cpLen(plain(m.text));
    const s = cpLen(plain(m.text.slice(0, m.start)));
    const e = cpLen(plain(m.text.slice(0, m.end)));
    word = word.replace(/:/g, "");
    if (pptx) await el.shellAction("pptx-spell-replace", `${m.bid}:${s}:${e}:${word}`);
    else await el.shellAction("docx-spell-replace", `${m.bid}:${s}:${total}:${m.bid}:${e}:${total}:${word}`);
    cache.clear();
    schedule(0);
  };

  const ignoreAll = async (m) => {
    ignored.add(m.word.toLowerCase());
    await shell("spell-ignore", m.word);
    cache.clear();
    schedule(0);
  };

  const addWord = async (m) => {
    const r = await shell("spell-add", m.word);
    ignored.add(m.word.toLowerCase());
    el.dispatchEvent(new CustomEvent("nitro-spell-add", { detail: { word: m.word, words: r.user || [m.word] }, bubbles: true }));
    cache.clear();
    schedule(0);
  };

  const openMenu = async (m, x, y) => {
    closeMenu();
    const sug = (await suggestions(m.word, m.lang)).slice(0, 5);
    const d = document.createElement("div");
    d.className = "nxs-m";
    d.setAttribute("role", "menu");
    const item = (label, fn, cls) => {
      const b = document.createElement("button");
      b.type = "button";
      b.setAttribute("role", "menuitem");
      if (cls) b.className = cls;
      b.textContent = label;
      b.addEventListener("click", () => {
        closeMenu();
        void fn();
      });
      d.appendChild(b);
    };
    if (sug.length) sug.forEach((w) => item(w, () => replaceMark(m, w), "nxs-w"));
    else {
      const n = document.createElement("div");
      n.className = "nxs-n";
      n.textContent = "No spelling suggestions";
      d.appendChild(n);
    }
    d.appendChild(document.createElement("hr"));
    item("Ignore All", () => ignoreAll(m));
    if (!host() || el.spellchecker.addWord !== false) item("Add to Dictionary", () => addWord(m));
    d.style.left = x + "px";
    d.style.top = y + "px";
    sr.appendChild(d);
    menu = d;
    const first = d.querySelector("button");
    if (first) first.focus({ preventScroll: true });
  };

  listen(el, "contextmenu", (ev) => {
    if (!enabled() || !marks.length || el.getAttribute("contextmenu") === "browser") return;
    const x = ev.clientX;
    const y = ev.clientY;
    const hit = marks.find((m) => m.rects.some((r) => x >= r.cl - 1 && x <= r.cr + 1 && y >= r.ct - 1 && y <= r.cb + 1));
    if (!hit) return;
    ev.preventDefault();
    ev.stopPropagation();
    void openMenu(hit, x, y);
  }, { capture: true });
  listen(document, "pointerdown", (ev) => {
    if (menu && !ev.composedPath().includes(menu)) closeMenu();
  }, { capture: true });
  listen(sr, "keydown", (ev) => {
    if (menu && ev.key === "Escape") {
      closeMenu();
      ev.stopPropagation();
    }
  }, { capture: true });

  /** F7: caret to the next flagged word after the caret (wrapping), scrolled into view, suggestions open. */
  const nextIssue = async () => {
    if (!enabled() || !marks.length) return false;
    const r = await el.shellAction(pptx ? "pptx-caret" : "docx-caret", "");
    const k = r && r.k;
    const ci = k ? order.indexOf(k[0]) : -1;
    const cc = k ? k[1] | 0 : 0;
    const after = (m) => {
      const mi = order.indexOf(m.bid);
      return ci < 0 || mi > ci || (mi === ci && cpLen(plain(m.text.slice(0, m.start))) >= cc);
    };
    const m = marks.find(after) || marks[0];
    const total = cpLen(plain(m.text));
    const end = cpLen(plain(m.text.slice(0, m.end)));
    await el.shellAction(pptx ? "pptx-caret" : "docx-caret", pptx ? `${m.bid}:${end}` : `${m.bid}:${end}:${total}`);
    const q = m.rects[0];
    const dr = dom.getBoundingClientRect();
    if (q.ct < dr.top + 40 || q.cb > dr.bottom - 40) dom.scrollTop += q.ct - dr.top - dr.height / 3;
    schedule(0);
    const vq = (await new Promise((res) => requestAnimationFrame(() => res(m.rects[0])))) || q;
    void openMenu(m, vq.cl, vq.cb + 4);
    return true;
  };
  listen(el, "keydown", (ev) => {
    if (ev.key !== "F7" || ev.ctrlKey || ev.altKey || ev.metaKey) return;
    ev.preventDefault();
    ev.stopPropagation();
    engage();
    void nextIssue();
  }, { capture: true });
  el._spellNext = nextIssue;

  const engage = () => {
    if (engaged) return;
    engaged = true;
    schedule(0);
  };
  for (const t of ["pointerdown", "keydown", "focusin"]) listen(el, t, engage, { capture: true });

  const mo = new MutationObserver(() => {
    gen++; // a check of the text as it was no longer fits what is painted
    if (marks.length && !moving) moving = requestAnimationFrame(follow);
    schedule();
  });
  mo.observe(dom, { subtree: true, childList: true, characterData: true });
  listen(dom, "scroll", () => {
    lines.style.transform = `translate(${drawnAt[0] - dom.scrollLeft}px,${drawnAt[1] - dom.scrollTop}px)`;
    schedule(150);
  }, { passive: true });
  listen(window, "resize", () => schedule(150));
  if (host()) schedule(IDLE_MS);

  el._spellParas = () => visibleParas().map((p) => [p.bid, p.text]);
  el._spellRefresh = () => {
    cache.clear();
    schedule(0);
  };
  el._detachSpell = () => {
    ac.abort();
    mo.disconnect();
    clearTimeout(timer);
    cancelAnimationFrame(moving);
    closeMenu();
    st.remove();
    layer.remove();
    el._nxs = 0;
    el._nxSpell = null;
  };
}
