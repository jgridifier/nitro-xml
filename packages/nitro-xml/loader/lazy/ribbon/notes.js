// SPDX-License-Identifier: MIT
// Bind Rust-rendered speaker-notes controls; document text and history live in Rust.
export function bindSpeakerNotes(root, host, changed) {
  let pane, input, toggle, resize, error;
  let group = 0, lastInput = 0, slide = -1, pending = 0;
  let queue = Promise.resolve();
  const report = e => {
    error.hidden = false;
    error.textContent = `Could not update notes: ${e.message || e}`;
    host.dispatchEvent(new CustomEvent('nitro-error', { detail: e, bubbles: true }));
  };
  const paint = result => {
    if (result?.h != null && host._ch) host._ch.innerHTML = result.h;
    host._tick();
  };
  function commit() {
    if (input.readOnly) return;
    const now = performance.now();
    if (now - lastInput > 1000) group++;
    lastInput = now;
    const spec = JSON.stringify({ command: 'setNotesText', slideIndex: slide, text: input.value, group: String(group) });
    pending++;
    queue = queue.then(async () => {
      paint(await host._d.applyEdit(spec));
      changed();
      error.hidden = true;
    }).catch(report).finally(() => { pending--; sync(); });
  }
  function height(value) {
    const max = Math.max(70, Math.floor(root.querySelector('.stage').clientHeight * .6));
    const next = Math.max(70, Math.min(max, value));
    pane.style.height = next + 'px';
    resize.setAttribute('aria-valuemax', String(max));
    resize.setAttribute('aria-valuenow', String(next));
  }
  function mount(template) {
    toggle = template.content.querySelector('[data-notes-toggle]').cloneNode(true);
    pane = template.content.querySelector('.speaker-notes').cloneNode(true);
    input = pane.querySelector('textarea');
    resize = pane.querySelector('.notes-resize');
    error = pane.querySelector('.notes-error');
    root.querySelector('.sb .grow').before(toggle);
    root.querySelector('.stage').append(pane);
    toggle.addEventListener('click', () => {
      pane.hidden = !pane.hidden;
      toggle.setAttribute('aria-expanded', String(!pane.hidden));
      if (!pane.hidden) { height(parseFloat(pane.style.height) || 130); input.focus(); }
      group++;
    });
    input.addEventListener('input', e => { if (!e.isComposing) commit(); });
    input.addEventListener('compositionend', commit);
    input.addEventListener('blur', () => group++);
    input.addEventListener('keydown', e => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && ['z', 'y'].includes(e.key.toLowerCase())) {
        e.preventDefault();
        group++;
        const id = e.key.toLowerCase() === 'y' || e.shiftKey ? 'edit.redo' : 'edit.undo';
        pending++;
        queue = queue.then(async () => { paint(await host.shellAction('cmd', id)); changed(); })
          .catch(report).finally(() => { pending--; sync(); });
      }
    });
    resize.addEventListener('keydown', e => {
      if (!['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(e.key)) return;
      e.preventDefault();
      const next = e.key === 'Home' ? 70 : e.key === 'End' ? Infinity : pane.clientHeight + (e.key === 'ArrowUp' ? 10 : -10);
      height(next);
    });
    let drag;
    resize.addEventListener('pointerdown', e => {
      if (e.button !== 0) return;
      drag = { y: e.clientY, height: pane.clientHeight };
      resize.setPointerCapture(e.pointerId);
      e.preventDefault();
    });
    resize.addEventListener('pointermove', e => { if (drag) height(drag.height + drag.y - e.clientY); });
    resize.addEventListener('pointerup', () => { drag = null; });
    resize.addEventListener('pointercancel', () => { drag = null; });
  }
  function sync() {
    const template = host._ch?.querySelector('template[data-pptx-notes]');
    if (!template) { if (toggle) toggle.disabled = true; return; }
    if (!pane) mount(template);
    toggle.disabled = false;
    const source = template.content.querySelector('textarea');
    const nextSlide = Number(source.dataset.slide);
    if (pending) return;
    if (slide !== nextSlide) { slide = nextSlide; group++; }
    if (input.value !== source.value) input.value = source.value;
    input.readOnly = source.readOnly;
  }
  return { sync };
}
