// SPDX-License-Identifier: MIT
// Shared replace controls load with the editing input proxy; no eager loader bytes.
export function attachReplace(el) {
  if (el._replaceAttached) return;
  el._replaceAttached = true;
  const root = el.shadowRoot;
  let expanded = false, replacement = '', message = '', busy = false, matchCase = false, wholeWord = false;
  const style = document.createElement('style');
  style.textContent = '.nx-replace{flex-basis:100%;display:flex;align-items:center;gap:.4rem;flex-wrap:wrap}.nx-replace input[type=text]{min-width:8rem}.nx-replace input[type=checkbox]{min-width:0;flex:none}.nx-replace label{display:inline-flex;align-items:center;gap:.2rem}.nx-replace-status{font:inherit}';
  root.append(style);
  const render = () => {
    const find = root.querySelector('.b [data-a="find-open"]');
    if (find && !root.querySelector('[data-replace-open]')) {
      const button = document.createElement('button');
      button.type = 'button'; button.textContent = 'Replace';
      button.dataset.replaceOpen = '';
      button.onclick = open;
      find.after(button);
    }
    const bar = root.querySelector('.f');
    if (!bar || bar.querySelector('[data-replace-toggle]')) return;
    const toggle = document.createElement('button');
    toggle.type = 'button';
    toggle.textContent = 'Replace';
    toggle.dataset.replaceToggle = '';
    toggle.setAttribute('aria-expanded', String(expanded));
    toggle.onclick = () => { expanded = !expanded; void syncOptions(); };
    bar.querySelector('.q').after(toggle);
    if (!expanded) return;
    const row = document.createElement('div');
    row.className = 'nx-replace';
    row.innerHTML = '<input type="text" aria-label="Replace with" placeholder="Replace with"><button type="button">Replace</button><button type="button">Replace all</button><label><input type="checkbox" data-case>Match case</label><label><input type="checkbox" data-word>Whole word</label><span class="nx-replace-status" role="status" aria-live="polite"></span>';
    const input = row.querySelector('input');
    input.value = replacement;
    input.oninput = () => { replacement = input.value; };
    const caseInput = row.querySelector('[data-case]'), wordInput = row.querySelector('[data-word]');
    caseInput.checked = matchCase; wordInput.checked = wholeWord;
    caseInput.onchange = () => { matchCase = caseInput.checked; void syncOptions(); };
    wordInput.onchange = () => { wholeWord = wordInput.checked; void syncOptions(); };
    row.querySelector('[role=status]').textContent = message;
    row.querySelectorAll('button').forEach((button, i) => {
      button.disabled = busy || el.readonly;
      button.onclick = () => replace(i === 1);
    });
    row.addEventListener('keydown', e => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') {
        e.preventDefault(); e.stopPropagation(); message = '';
        void el.shellAction('cmd', e.shiftKey ? 'edit.redo' : 'edit.undo');
      } else if (e.key === 'Escape') {
        e.preventDefault(); e.stopPropagation(); void el.shellAction('find-close');
      } else if (e.key === 'Enter') {
        e.preventDefault(); e.stopPropagation(); void replace(false);
      } else e.stopPropagation();
    });
    bar.append(row);
  };
  const refresh = () => {
    root.querySelector('[data-replace-toggle]')?.remove();
    root.querySelector('.nx-replace')?.remove();
    render();
  };
  const syncOptions = async () => {
    message = '';
    busy = true;
    refresh();
    try {
      await el.shellAction('replace-opts', `case=${+matchCase}&word=${+wholeWord}`);
    } catch (error) { message = error.message || String(error); }
    finally { busy = false; refresh(); }
  };
  const replace = async all => {
    if (busy || el.readonly || !el.document) return;
    const query = root.querySelector('.f .q')?.value || '';
    if (!query) return;
    busy = true;
    message = '';
    try {
      const result = await el.document.applyEdit(JSON.stringify({
        command: all ? 'search.replaceAll' : 'search.replaceOne', query, replacement,
        caseSensitive: matchCase, wholeWord,
        index: Math.max(0, (parseInt(root.querySelector('.fs')?.textContent, 10) || 1) - 1),
      }));
      const data = typeof result === 'string' ? JSON.parse(result) : result;
      await el.shellAction('find-query', query);
      message = `Replaced ${data.replaced}`;
    } catch (error) { message = error.message || String(error); }
    finally {
      busy = false; refresh();
      root.querySelector('[aria-label="Replace with"]')?.focus();
    }
  };
  const open = () => {
    expanded = true;
    void el.shellAction('find-open').then(async () => {
      await syncOptions(); root.querySelector('[aria-label="Replace with"]')?.focus();
    }).catch(error => { message = error.message || String(error); refresh(); });
  };
  el.addEventListener('keydown', e => {
    if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === 'h') {
      e.preventDefault(); e.stopImmediatePropagation();
      open();
    }
  }, true);
  root.addEventListener('input', e => {
    if (e.target.matches('.f .q')) {
      message = '';
      const status = root.querySelector('.nx-replace-status');
      if (status) status.textContent = '';
    }
  });
  new MutationObserver(render).observe(el._ch, { childList: true, subtree: true });
  render();
}
