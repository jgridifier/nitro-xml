// SPDX-License-Identifier: MIT
// Perf scoreboard: inline SVG charts from a relative history.jsonl. No libraries, no tracking.
// Under file:// browsers block fetch(), so fall back to history.jsonl.js (a script-tag copy
// written next to history.jsonl by scripts/ci/pages.sh).
'use strict';

const SVGNS = 'http://www.w3.org/2000/svg';
const METRICS = [
  { id: 'parse', label: 'Parse', unit: 'ms', keys: ['parse_ms'] },
  { id: 'first', label: 'First render', unit: 'ms', keys: ['first_render_ms', 'first_paint_ms'] },
  { id: 'full', label: 'Full render', unit: 'ms', keys: ['full_render_ms'] },
  { id: 'heap', label: 'Peak heap', unit: 'MiB', keys: ['peak_heap_used_bytes', 'JSHeapUsedSize'], scale: 1 / 1048576 },
  { id: 'wasmmem', label: 'WASM memory', unit: 'MiB', keys: ['wasm_memory_bytes'], scale: 1 / 1048576 },
  { id: 'tbt', label: 'TBT', unit: 'ms', keys: ['tbt_ms'] },
];
const FORMATS = ['xlsx', 'docx', 'pptx'];
const TIERS = ['S', 'M', 'L', 'XL'];

const $ = (id) => document.getElementById(id);
const el = (tag, attrs = {}, text) => {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v);
  if (text != null) n.textContent = text;
  return n;
};
const sv = (tag, attrs = {}, text) => {
  const n = document.createElementNS(SVGNS, tag);
  for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v);
  if (text != null) n.textContent = text;
  return n;
};

function parseJsonl(text) {
  return text.split('\n').filter((l) => l.trim()).map((l, i) => {
    try { return JSON.parse(l); } catch (e) { throw new Error(`history.jsonl line ${i + 1}: ${e.message}`); }
  });
}

function loadScript(src) {
  return new Promise((resolve, reject) => {
    const s = document.createElement('script');
    s.src = src; s.onload = resolve;
    s.onerror = () => reject(new Error(`could not load ${src}`));
    document.head.appendChild(s);
  });
}

async function loadHistory() {
  if (location.protocol === 'file:') {
    await loadScript('history.jsonl.js');
    if (typeof window.NITRO_HISTORY_JSONL !== 'string') throw new Error('history.jsonl.js did not define NITRO_HISTORY_JSONL');
    return parseJsonl(window.NITRO_HISTORY_JSONL);
  }
  const r = await fetch('history.jsonl');
  if (!r.ok) throw new Error(`history.jsonl: HTTP ${r.status}`);
  return parseJsonl(await r.text());
}

const fmtOf = (fid) => FORMATS.find((f) => fid.startsWith(f + '-') || fid.includes('-' + f + '-')) ?? 'other';
const tierOf = (r) => r.tier ?? (() => { const m = r.fixture_id.match(/^(?:xlsx|docx|pptx)-(S|M|L|XL)$/); return m ? m[1] : '—'; })();
const num = (x) => (x == null ? null : x);
const fmtNum = (v) => (v == null ? '—' : v >= 100 ? Math.round(v).toLocaleString() : v >= 10 ? v.toFixed(1) : v.toFixed(2));

function metricOf(r, m) {
  for (const k of m.keys) {
    const x = r.metrics?.[k];
    if (x && x.median != null) {
      const s = m.scale ?? 1;
      return { med: x.median * s, p95: num(x.p95) == null ? null : x.p95 * s };
    }
  }
  return null;
}

// series: engine -> [{c, med, p95}] ordered by commit date
function seriesFor(rows, fid, mode, cpu, m) {
  const out = {};
  for (const eng of ['ts', 'wasm']) {
    out[eng] = rows
      .filter((r) => r.fixture_id === fid && r.engine === eng && r.mode === mode && String(r.cpu_throttle ?? 1) === cpu)
      .sort((a, b) => (a.date < b.date ? -1 : 1))
      .map((r) => ({ c: r.commit.slice(0, 7), d: r.date.slice(0, 10), ...metricOf(r, m) }))
      .filter((p) => p.med != null);
  }
  return out;
}

const STYLE = {
  ts: { stroke: '#000', dash: '5 3', band: '#d8dde3' },
  wasm: { stroke: '#0b1f3a', dash: null, band: '#9ea8b5' },
};

function chart(m, series, commits) {
  const W = 340, H = 190, L = 44, R = 10, T = 10, B = 28;
  const svg = sv('svg', { viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': `${m.label} per commit, ${m.unit}` });
  const all = [...series.ts, ...series.wasm];
  if (!all.length) {
    svg.appendChild(sv('text', { x: W / 2, y: H / 2, 'text-anchor': 'middle' }, 'not yet measured'));
    return svg;
  }
  const hi = Math.max(...all.map((p) => p.p95 ?? p.med)) || 1;
  const x = (c) => L + (commits.length < 2 ? (W - L - R) / 2 : (commits.indexOf(c) / (commits.length - 1)) * (W - L - R));
  const y = (v) => T + (1 - v / hi) * (H - T - B);
  for (let i = 0; i <= 4; i++) {
    const v = (hi * i) / 4;
    svg.appendChild(sv('line', { x1: L, x2: W - R, y1: y(v), y2: y(v), stroke: '#d8dde3' }));
    svg.appendChild(sv('text', { x: L - 4, y: y(v) + 3, 'text-anchor': 'end' }, fmtNum(v)));
  }
  const step = Math.max(1, Math.ceil(commits.length / 6));
  commits.forEach((c, i) => {
    if (i % step === 0 || i === commits.length - 1) svg.appendChild(sv('text', { x: x(c), y: H - 12, 'text-anchor': 'middle' }, c));
  });
  for (const eng of ['wasm', 'ts']) {
    const pts = series[eng];
    if (!pts.length) continue;
    const st = STYLE[eng];
    const band = pts.filter((p) => p.p95 != null);
    if (band.length > 1) {
      const d = band.map((p, i) => `${i ? 'L' : 'M'}${x(p.c)},${y(p.p95)}`).join('')
        + [...band].reverse().map((p) => `L${x(p.c)},${y(p.med)}`).join('') + 'Z';
      svg.appendChild(sv('path', { d, fill: st.band, 'fill-opacity': '0.55', stroke: 'none' }));
    }
    if (pts.length > 1) {
      const line = sv('polyline', { fill: 'none', stroke: st.stroke, 'stroke-width': 1.8, points: pts.map((p) => `${x(p.c)},${y(p.med)}`).join(' ') });
      if (st.dash) line.setAttribute('stroke-dasharray', st.dash);
      svg.appendChild(line);
    }
    for (const p of pts) {
      const dot = sv('circle', { cx: x(p.c), cy: y(p.med), r: 3, fill: eng === 'ts' ? '#fff' : st.stroke, stroke: st.stroke, 'stroke-width': 1.5 });
      dot.appendChild(sv('title', {}, `${eng} ${p.c} (${p.d}): median ${fmtNum(p.med)} ${m.unit}${p.p95 != null ? ', p95 ' + fmtNum(p.p95) : ''}`));
      svg.appendChild(dot);
    }
  }
  return svg;
}

function renderCharts(rows, sel) {
  const box = $('charts');
  box.replaceChildren();
  if (!sel.fixture) { box.appendChild(el('p', { class: 'note' }, 'No fixture matches these filters.')); return; }
  const commits = [...new Map(rows.filter((r) => r.fixture_id === sel.fixture)
    .sort((a, b) => (a.date < b.date ? -1 : 1)).map((r) => [r.commit.slice(0, 7), 1])).keys()];
  for (const m of METRICS) {
    const s = seriesFor(rows, sel.fixture, sel.mode, sel.cpu, m);
    const fig = el('figure');
    const cap = el('figcaption', {}, `${m.label} `);
    cap.appendChild(el('small', {}, `(${m.unit}) · ${sel.fixture}`));
    fig.append(cap, chart(m, s, commits));
    box.appendChild(fig);
  }
}

// Sizes are read from an optional `sizes` object on history rows: { ts|wasm|wasm_loader: {raw,gzip,brotli} }.
function renderSizes(rows) {
  const box = $('sizes');
  box.replaceChildren();
  const withSizes = rows.filter((r) => r.sizes).sort((a, b) => (a.date < b.date ? -1 : 1));
  if (!withSizes.length) {
    box.appendChild(el('p', { class: 'note' }, 'Not yet recorded: history rows carry no `sizes` field. perf/sizes.mjs measures JS bundle and .wasm gzip/brotli; TODO(#9 follow-up): perf/history-append.mjs must copy them into each row.'));
    return;
  }
  const last = withSizes.at(-1);
  const t = el('table');
  const head = el('tr');
  for (const h of ['Artifact', 'Raw (B)', 'gzip (B)', 'brotli (B)']) head.appendChild(el('th', {}, h));
  t.appendChild(head);
  for (const [name, s] of Object.entries(last.sizes)) {
    const tr = el('tr');
    tr.appendChild(el('td', {}, name));
    for (const k of ['raw', 'gzip', 'brotli']) tr.appendChild(el('td', { class: 'r' }, s?.[k] == null ? '—' : s[k].toLocaleString()));
    t.appendChild(tr);
  }
  const wrap = el('div', { class: 'scroll' });
  wrap.appendChild(t);
  box.append(el('p', { class: 'muted' }, `Commit ${last.commit.slice(0, 7)} (${last.date.slice(0, 10)})`), wrap);
}

function fillSelect(id, values, keep) {
  const s = $(id);
  const cur = keep ?? s.value;
  s.replaceChildren(...values.map((v) => el('option', { value: v }, v)));
  if (values.includes(cur)) s.value = cur;
}

function main(rows) {
  const meta = rows.map((r) => ({ ...r, _fmt: r.format ?? fmtOf(r.fixture_id), _tier: tierOf(r) }));
  const uniq = (xs, order) => [...new Set(xs)].sort((a, b) => (order ? order.indexOf(a) - order.indexOf(b) : String(a).localeCompare(String(b))));
  fillSelect('f-format', uniq(meta.map((r) => r._fmt), [...FORMATS, 'other']), 'xlsx');
  fillSelect('f-mode', uniq(meta.map((r) => r.mode)), 'cold');
  fillSelect('f-cpu', uniq(meta.map((r) => String(r.cpu_throttle ?? 1)), null), '1');

  const update = (changed) => {
    const fmt = $('f-format').value;
    if (changed !== 'f-tier' && changed !== 'f-fixture') {
      fillSelect('f-tier', ['all', ...uniq(meta.filter((r) => r._fmt === fmt).map((r) => r._tier), [...TIERS, '—'])]);
    }
    const tier = $('f-tier').value;
    if (changed !== 'f-fixture') {
      const fx = uniq(meta.filter((r) => r._fmt === fmt && (tier === 'all' || r._tier === tier)).map((r) => r.fixture_id));
      const depth = (f) => new Set(meta.filter((r) => r.fixture_id === f).map((r) => r.commit)).size;
      fillSelect('f-fixture', fx, [...fx].sort((a, b) => depth(b) - depth(a))[0]);
    }
    renderCharts(meta, { fixture: $('f-fixture').value, mode: $('f-mode').value, cpu: $('f-cpu').value });
  };
  for (const id of ['f-format', 'f-tier', 'f-mode', 'f-cpu', 'f-fixture']) $(id).addEventListener('change', () => update(id));
  update();
  renderSizes(rows);

  const commits = new Set(rows.map((r) => r.commit));
  const engines = uniq(rows.map((r) => r.engine));
  const st = $('status');
  st.textContent = `${commits.size} commits · ${new Set(rows.map((r) => r.fixture_id)).size} fixtures · engines: ${engines.join(', ')}`
    + (engines.includes('wasm') ? '' : ' · WASM not yet measured: only the TS baseline is plotted.');
  $('gen').textContent = 'Source: history.jsonl (perf-data) · ts = upstream ChristopherVR/ooxml @ e66aaec · wasm = Nitro XML Rust/WASM';
}

loadHistory().then(main).catch((e) => {
  const st = $('status');
  st.className = 'note err';
  st.textContent = `Could not load perf history: ${e.message}`;
});
