// SPDX-License-Identifier: MIT
/** Host owns navigation, including shell-triggered links. */
export function emit(el, link) {
  el.dispatchEvent(new CustomEvent('nitro-hyperlink', {
    detail: { href: link.href ?? link.target ?? (link.location ? `#${link.location}` : ''), text: link.text ?? '' },
    bubbles: true, composed: true,
  }));
}

/**
 * The zero-based slide a link inside the deck leads to (`#next`, `#previous`, `#first`, `#last`, `#slide=3`) from slide
 * `at` of `count`; null for any other link, and for `#end`, which only ends a show. `step(at, dir)` is the next slide
 * that is shown (-1 for none).
 */
export function slideOf(href, at, count, step = (i, dir) => i + dir) {
  const n = /^#slide=(\d+)$/.exec(href);
  const to = n ? n[1] - 1 : href === "#first" ? 0 : href === "#last" ? count - 1 : href === "#next" ? step(at, 1) : href === "#previous" ? step(at, -1) : -1;
  return to >= 0 && to < count ? to : null;
}

/** Follow a link to another slide of the deck. */
async function goToSlide(el, href) {
  const { ui } = await el.document.shellAction('ui');
  const at = ui.tabs.findIndex(t => t.active);
  const to = slideOf(href, at, ui.tabs.length);
  if (to == null || to === at) return;
  await el.shellAction('sheet', String(ui.tabs[to].index));
  el._tick();
}

export function attachHyperlinks(el) {
  if (el._hyperlinksAttached) return;
  el._hyperlinksAttached = true;
  // A linked shape is followed in the viewer; in the editor a click selects it.
  const selector = '[data-nitro-href], a[href], .xg-link, [data-run]';
  const linkAt = t => t.closest?.(selector) || (el._readonly !== false ? t.closest?.('[data-nitro-shape-href]') : null);
  let pressed = null;
  el.shadowRoot.addEventListener('pointerdown', e => { pressed = linkAt(e.target); }, true);
  el.shadowRoot.addEventListener('click', async e => {
    const node = linkAt(e.target) || pressed;
    pressed = null;
    if (!node || !node.closest('.dom')) return;
    e.preventDefault();
    const block = node.closest('[data-bid]');
    const text = node.dataset.run !== undefined && block
      ? [...block.querySelectorAll(`[data-run="${node.dataset.run}"]`)].map(n => n.textContent).join('')
      : node.textContent || '';
    const href = node.dataset.nitroHref || node.getAttribute('href') || node.dataset.nitroShapeHref;
    if (href && href[0] === '#' && el.localName === 'nitro-pptx') {
      // While editing, a plain click places the caret: Ctrl+click follows, as in PowerPoint.
      if (el._readonly !== false || e.ctrlKey || e.metaKey) goToSlide(el, href).catch(err => el._emitError(err));
      return;
    }
    if (href) return emit(el, { href, text });
    let result;
    if (node.matches('.xg-link')) {
      const match = /^cell-([A-Z]+)(\d+)$/.exec(node.dataset.testid || '');
      if (!match) return;
      let col = 0;
      for (const c of match[1]) col = col * 26 + c.charCodeAt(0) - 64;
      const ui = await el.document.shellAction('ui');
      const sheet = ui.ui.tabs.find(t => t.active)?.index || 0;
      result = await el.document.shellAction('hyperlink-at', `${sheet},${+match[2] - 1},${col - 1}`);
    } else if (node.dataset.run !== undefined) {
      const block = node.closest('[data-bid]');
      if (block) result = await el.document.shellAction('hyperlink-block', `${block.dataset.bid},${node.dataset.run}`);
    }
    if (result?.p) emit(el, { ...result.p, text });
  }, true);
  el.shadowRoot.addEventListener('auxclick', e => {
    if (e.target.closest?.('a[href], [data-nitro-href]')) e.preventDefault();
  }, true);
}
