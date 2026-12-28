// SPDX-License-Identifier: MIT
// Docx Navigation pane (#607): Headings, Pages, and Results tabs.
// Loaded via dynamic import() from the Office ribbon frame; never on the eager budget.

const svgUp = '<svg viewBox="0 0 24 24" aria-hidden="true" focusable="false" style="width:14px;height:14px;fill:none;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;stroke-linejoin:round"><path d="M18 15l-6-6-6 6"/></svg>';
const svgDown = '<svg viewBox="0 0 24 24" aria-hidden="true" focusable="false" style="width:14px;height:14px;fill:none;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;stroke-linejoin:round"><path d="M6 9l6 6 6-6"/></svg>';
const svgClose = '<svg viewBox="0 0 24 24" aria-hidden="true" focusable="false" style="width:14px;height:14px;fill:none;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;stroke-linejoin:round"><path d="M6 6l12 12M18 6L6 18"/></svg>';

const TABS = ['Headings', 'Pages', 'Results'];

/**
 * Mount the navigation pane into an already-created <aside class="nav-pane"> element.
 * @param {{ pane: HTMLElement, el: HTMLElement, act: (op:string, arg?:string)=>Promise<any>, back: () => void }} opts
 *   `back` gives the keyboard back to the document.
 */
export function mountNavPane(opts) {
  const { pane, el, act, back } = opts;

  // Build pane structure
  pane.innerHTML = `
<div class="nav-tabs" role="tablist" aria-label="Navigation tabs">
  ${TABS.map((t, i) => `<button type="button" role="tab" class="nav-tab" id="nx-nt-${i}" aria-controls="nx-np-${i}" aria-selected="${i === 0 ? 'true' : 'false'}" tabindex="${i === 0 ? 0 : -1}">${t}</button>`).join('')}
</div>
<div class="nav-panels">
  ${TABS.map((_, i) => `<div class="nav-panel" id="nx-np-${i}" role="tabpanel" aria-labelledby="nx-nt-${i}"${i > 0 ? ' hidden' : ''}></div>`).join('')}
</div>`;

  const tabs = [...pane.querySelectorAll('[role=tab]')];
  const panels = TABS.map((_, i) => pane.querySelector(`#nx-np-${i}`));

  /** Surface async failures on the element's error event instead of dropping them. */
  /** Read-only worker query: bypasses the mut-frame wrapper (which strips the payload) and never marks the doc dirty. */
  async function hostRead(op, arg = '') {
    const d = el.document;
    d._events.flushNow();
    const msg = await d._request('sa', () => d._worker.postMessage({ type: 'sa', op, arg }));
    return JSON.parse(msg.result);
  }

  const report = (p) => p.catch((e) => el._emitError(e));

  let activeTab = 0;
  let headings = [];
  let currentBid = '';

  // ---- tab switching ----
  function selectTab(i, focus) {
    activeTab = i;
    tabs.forEach((t, j) => {
      const on = j === i;
      t.setAttribute('aria-selected', String(on));
      t.tabIndex = on ? 0 : -1;
      if (on && focus) t.focus();
    });
    panels.forEach((p, j) => { p.hidden = j !== i; });
    if (i === 0) void report(refreshHeadings());
    else if (i === 1) void report(refreshPages());
    else if (i === 2) focusResultsSearch();
  }

  // ---- keyboard roving tabindex on tab strip ----
  pane.querySelector('.nav-tabs').addEventListener('keydown', (e) => {
    const idx = tabs.indexOf(e.target);
    if (idx < 0) return;
    if (e.key === 'ArrowRight') { e.preventDefault(); selectTab((idx + 1) % TABS.length, true); }
    else if (e.key === 'ArrowLeft') { e.preventDefault(); selectTab((idx - 1 + TABS.length) % TABS.length, true); }
    else if (e.key === 'Home') { e.preventDefault(); selectTab(0, true); }
    else if (e.key === 'End') { e.preventDefault(); selectTab(TABS.length - 1, true); }
  });
  pane.querySelector('.nav-tabs').addEventListener('click', (e) => {
    const t = e.target.closest('[role=tab]');
    if (t) selectTab(tabs.indexOf(t), false);
  });

  // Keyed reconcile: keep each item's <button> node across refreshes so a click that is
  // in flight while the debounced refresh runs still lands on a live element.
  // items: [{ key, cls, data, sig, fill, current }]; fill(b) rebuilds content when sig changes.
  function syncList(panel, items) {
    const old = new Map();
    for (const c of Array.from(panel.children)) {
      if (c.tagName === 'BUTTON' && !old.has(c.dataset.key)) old.set(c.dataset.key, c);
      else c.remove();
    }
    let prev = null;
    for (const it of items) {
      let b = old.get(it.key);
      if (b) old.delete(it.key);
      else {
        b = document.createElement('button');
        b.type = 'button';
        b.dataset.key = it.key;
      }
      b.className = it.cls;
      for (const k in it.data) b.dataset[k] = it.data[k];
      if (b.dataset.sig !== it.sig) { b.dataset.sig = it.sig; it.fill(b); }
      if (it.current === undefined) b.removeAttribute('aria-current');
      else b.setAttribute('aria-current', it.current);
      const want = prev ? prev.nextSibling : panel.firstChild;
      if (want !== b) panel.insertBefore(b, want);
      prev = b;
    }
    for (const b of old.values()) b.remove();
  }

  // ---- Headings tab ----
  async function refreshHeadings() {
    if (activeTab !== 0) return;
    const res = await hostRead('nav-headings');
    headings = (res && res.headings) || [];
    renderHeadings();
  }

  function renderHeadings() {
    const p = panels[0];
    if (!headings.length) {
      p.innerHTML = '<p class="nav-empty">No headings found in this document.</p>';
      return;
    }
    syncList(p, headings.map((h) => {
      const text = h.text || '(empty heading)';
      return {
        key: h.id, cls: 'nav-h-item', data: { bid: h.id, lv: h.level },
        sig: text, fill: (b) => { b.textContent = text; },
        current: h.id === currentBid ? 'true' : undefined,
      };
    }));
  }

  panels[0].addEventListener('click', (e) => {
    const b = e.target.closest('.nav-h-item');
    if (b) void report(jumpToBid(b.dataset.bid));
  });
  // Items are <button>s, so Enter already fires the click handler above.

  async function jumpToBid(bid) {
    if (!bid) return;
    currentBid = bid;
    // Update aria-current without full re-render
    panels[0].querySelectorAll('.nav-h-item').forEach((b) => {
      b.setAttribute('aria-current', b.dataset.bid === bid ? 'true' : 'false');
    });
    // Move the model caret to the start of the heading, then scroll it into view.
    await act('docx-caret', `${bid}:0:0`);
    const dom = el._r;
    const block = dom && dom.querySelector(`[data-bid="${CSS.escape(bid)}"]`);
    if (block) {
      const domRect = dom.getBoundingClientRect();
      const blockRect = block.getBoundingClientRect();
      dom.scrollTop += blockRect.top - domRect.top - 24;
    }
  }

  // ---- Pages tab ----
  async function refreshPages() {
    if (activeTab !== 1) return;
    const r = await act('ui');
    const tabs = (r && r.ui && r.ui.tabs) || [];
    syncList(panels[1], tabs.map((t, i) => {
      const name = t.name || `Page ${i + 1}`;
      return {
        key: String(t.index), cls: 'nav-pg-item', data: { g: t.index },
        sig: `${i + 1}\u0000${name}`,
        fill: (b) => {
          const n = document.createElement('span');
          n.className = 'n';
          n.textContent = String(i + 1);
          b.replaceChildren(n, document.createTextNode(name));
        },
        current: t.active ? 'true' : undefined,
      };
    }));
  }

  async function jumpToPage(g) {
    await act('sheet', g);
    await refreshPages();
    const page = el._r && el._r.querySelector('[data-nitro-current]');
    if (page) el._r.scrollTop += page.getBoundingClientRect().top - el._r.getBoundingClientRect().top;
  }

  // Items are <button>s, so Enter already fires the click handler.
  panels[1].addEventListener('click', (e) => {
    const b = e.target.closest('.nav-pg-item');
    if (b) void report(jumpToPage(b.dataset.g));
  });

  // ---- Results tab ----
  const resultsPanel = panels[2];

  const srchDiv = document.createElement('div');
  srchDiv.className = 'nav-srch';
  const srchInput = document.createElement('input');
  srchInput.type = 'search';
  srchInput.autocomplete = 'off';
  srchInput.placeholder = 'Search document';
  srchInput.setAttribute('aria-label', 'Search in document');
  srchDiv.appendChild(srchInput);
  resultsPanel.appendChild(srchDiv);

  const srchRow = document.createElement('div');
  srchRow.className = 'nav-srch-row';

  const prevBtn = document.createElement('button');
  prevBtn.type = 'button';
  prevBtn.className = 'nav-srch-prev';
  prevBtn.setAttribute('aria-label', 'Find previous');
  prevBtn.disabled = true;
  prevBtn.innerHTML = svgUp;

  const nextBtn = document.createElement('button');
  nextBtn.type = 'button';
  nextBtn.className = 'nav-srch-next';
  nextBtn.setAttribute('aria-label', 'Find next');
  nextBtn.disabled = true;
  nextBtn.innerHTML = svgDown;

  const statusSpan = document.createElement('span');
  statusSpan.className = 'nav-srch-st';
  statusSpan.setAttribute('aria-live', 'polite');

  const closeBtn = document.createElement('button');
  closeBtn.type = 'button';
  closeBtn.className = 'nav-srch-close';
  closeBtn.setAttribute('aria-label', 'Clear search');
  closeBtn.innerHTML = svgClose;

  srchRow.append(prevBtn, nextBtn, statusSpan, closeBtn);
  resultsPanel.appendChild(srchRow);

  const resList = document.createElement('div');
  resList.className = 'nav-res-list';
  resList.setAttribute('role', 'list');
  resList.setAttribute('aria-label', 'Search results');
  resultsPanel.appendChild(resList);

  let findOpened = false;
  let lastQuery = '';

  async function runFind(query) {
    if (!findOpened) {
      findOpened = true;
      await act('find-open');
    }
    await act('find-query', query);
    // Read ui state for status and matches
    const r = await act('ui');
    const f = r && r.ui && r.ui.find;
    if (f) {
      statusSpan.textContent = f.status || (f.count ? `${f.count} result${f.count === 1 ? '' : 's'}` : query ? 'No results' : '');
      const hasResults = f.count > 0;
      prevBtn.disabled = !hasResults;
      nextBtn.disabled = !hasResults;
      renderResults(f, query);
    }
  }

  function renderResults(f, query) {
    const frag = document.createDocumentFragment();
    const needle = query.toLowerCase();
    (f.matches || []).forEach((m, i) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'nav-res-item';
      b.setAttribute('role', 'listitem');
      if (i === f.index) b.setAttribute('aria-current', 'true');
      const at = m.text.toLowerCase().indexOf(needle);
      if (at < 0) b.textContent = m.text;
      else {
        const mk = document.createElement('mark');
        mk.textContent = m.text.slice(at, at + query.length);
        b.append(m.text.slice(0, at), mk, m.text.slice(at + query.length));
      }
      b.addEventListener('click', () => void report(gotoResult(i)));
      frag.appendChild(b);
    });
    resList.replaceChildren(frag);
  }

  /** Step the engine's find cursor to result `to` by the shortest direction. */
  async function gotoResult(to) {
    const r = await act('ui');
    const f = r.ui.find;
    const n = f.count;
    const from = f.index ?? 0;
    const fwd = (to - from + n) % n;
    const back = n - fwd;
    for (let k = fwd <= back ? fwd : back; k > 0; k--) await act(fwd <= back ? 'find-next' : 'find-prev');
    const after = await act('ui');
    renderResults(after.ui.find, lastQuery);
  }

  async function stepFind(action) {
    await act(action);
    const r = await act('ui');
    renderResults(r.ui.find, lastQuery);
  }

  async function closeFindPane() {
    if (findOpened) {
      findOpened = false;
      await act('find-close');
    }
    srchInput.value = '';
    lastQuery = '';
    statusSpan.textContent = '';
    prevBtn.disabled = true;
    nextBtn.disabled = true;
    resList.innerHTML = '';
  }

  srchInput.addEventListener('input', async () => {
    const q = srchInput.value;
    lastQuery = q;
    await report(q ? runFind(q) : closeFindPane());
  });

  srchInput.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      void report(stepFind(e.shiftKey ? 'find-prev' : 'find-next'));
    } else if (e.key === 'Escape') {
      e.preventDefault();
      void report(closeFindPane());
      // As in Word: the keyboard goes back to the text, and Ctrl+S and typing with it.
      back();
    }
    e.stopPropagation();
  });
  srchInput.addEventListener('keyup', (e) => e.stopPropagation());

  nextBtn.addEventListener('click', () => void report(stepFind('find-next')));
  prevBtn.addEventListener('click', () => void report(stepFind('find-prev')));
  closeBtn.addEventListener('click', () => void report(closeFindPane()));

  function focusResultsSearch() {
    if (activeTab === 2) {
      // Small delay to allow hidden→visible transition
      setTimeout(() => srchInput.focus(), 50);
    }
  }

  // ---- live update: the chrome fragment re-renders after edits, style changes and undo ----
  const ch = el._ch;
  let moTimer = 0;
  function scheduleRefresh() {
    clearTimeout(moTimer);
    moTimer = setTimeout(() => {
      if (activeTab === 0) void report(refreshHeadings());
      else if (activeTab === 1) void report(refreshPages());
    }, 120);
  }

  const mo = new MutationObserver(scheduleRefresh);
  if (ch) mo.observe(ch, { childList: true, subtree: false });
  // Layout settles after load and repaints replace the page container: page count and
  // heading text change without the chrome fragment being re-rendered.
  if (el._r) mo.observe(el._r, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ['data-page-count'] });

  // Also observe DOM for heading position tracking
  const domEl = el._r;
  let ioTimer = 0;
  if (domEl && typeof IntersectionObserver !== 'undefined') {
    // Track which heading is currently visible
    function findVisibleHeading() {
      if (activeTab !== 0 || !headings.length) return;
      const domRect = domEl.getBoundingClientRect();
      const threshold = domRect.top + 60;
      let visible = '';
      for (const h of headings) {
        const block = domEl.querySelector(`[data-bid="${CSS.escape(h.id)}"]`);
        if (!block) continue;
        const r = block.getBoundingClientRect();
        if (r.top <= threshold) visible = h.id;
        else break;
      }
      if (visible && visible !== currentBid) {
        currentBid = visible;
        panels[0].querySelectorAll('.nav-h-item').forEach((b) => {
          b.setAttribute('aria-current', b.dataset.bid === visible ? 'true' : 'false');
        });
        // Scroll the active heading into view in the nav pane
        const activeBtn = panels[0].querySelector(`.nav-h-item[data-bid="${CSS.escape(visible)}"]`);
        if (activeBtn) activeBtn.scrollIntoView({ block: 'nearest' });
      }
    }
    domEl.addEventListener('scroll', () => {
      clearTimeout(ioTimer);
      ioTimer = setTimeout(findVisibleHeading, 80);
    }, { passive: true });
  }

  // Initial load
  void report(refreshHeadings());

  return {
    /** Switch to a named tab ('Headings', 'Pages', 'Results') and optionally focus. */
    switchTo(name, focus = false) {
      const i = TABS.indexOf(name);
      if (i >= 0) selectTab(i, focus);
    },
    /** Focus the Results search input (Ctrl+F handler). */
    focusSearch() {
      selectTab(2, false);
      setTimeout(() => srchInput.focus(), 50);
    },
    /** Refresh all visible state (call after edit/undo/redo). */
    refresh() { scheduleRefresh(); },
    destroy() {
      mo.disconnect();
      clearTimeout(moTimer);
      clearTimeout(ioTimer);
      if (findOpened) void report(act('find-close'));
    },
  };
}
