// SPDX-License-Identifier: MIT
/**
 * Presenter View UI (current slide, next slide, speaker notes, timer, counter, prev/next). Pure view: it
 * only receives `state` messages and sends `cmd` messages, so the same code runs in a popup window
 * (its own script, a same-origin postMessage channel to the opener) and in-page (direct calls).
 * `pptx-presenter.js` owns the show side. Keys follow PowerPoint: N / Right / Space / PageDown / Enter
 * next, P / Left / PageUp previous, B and W black and white screen, number + Enter go to a slide, Esc end.
 */
const CSS = `
.pv{box-sizing:border-box;display:grid;grid-template-columns:minmax(0,3fr) minmax(0,2fr);grid-template-rows:minmax(0,1fr) auto;gap:12px;
height:100%;padding:12px;background:var(--nx-pv-bg,#1b1b1b);color:var(--nx-pv-fg,#f3f3f3);font:14px/1.45 var(--nx-font,system-ui,sans-serif)}
.pv *{box-sizing:border-box}
.pv [hidden]{display:none!important}
.pv-main{display:flex;flex-direction:column;gap:8px;min-width:0;min-height:0}
.pv-side{display:flex;flex-direction:column;gap:10px;min-width:0;min-height:0}
.pv-h{margin:0;font-size:12px;font-weight:600;letter-spacing:.04em;text-transform:uppercase;color:var(--nx-pv-muted,#a8a8a8)}
.pv-slide{position:relative;overflow:hidden;background:#000;border:1px solid var(--nx-pv-border,#3a3a3a);border-radius:var(--nx-radius,4px);width:100%}
.pv-main .pv-slide{max-height:100%;margin:0 auto}
.pv-slide[data-blank]{outline:2px solid var(--nx-pv-accent,#ff8f3d)}
.pv-end{display:flex;align-items:center;justify-content:center;aspect-ratio:16/9;color:var(--nx-pv-muted,#a8a8a8);background:#000;border-radius:var(--nx-radius,4px)}
.pv-notes{flex:1;min-height:0;overflow:auto;white-space:pre-wrap;padding:8px 10px;background:var(--nx-pv-panel,#262626);border:1px solid var(--nx-pv-border,#3a3a3a);border-radius:var(--nx-radius,4px)}
.pv-notes:empty::before{content:"No notes for this slide";color:var(--nx-pv-muted,#a8a8a8)}
.pv-bar{grid-column:1/-1;display:flex;flex-wrap:wrap;align-items:center;gap:8px}
.pv-bar .pv-grow{flex:1}
.pv button{font:inherit;color:inherit;background:var(--nx-pv-panel,#262626);border:1px solid var(--nx-pv-border,#3a3a3a);border-radius:var(--nx-radius,4px);padding:4px 12px;cursor:pointer;min-height:30px}
.pv button:hover{background:var(--nx-pv-hover,#333)}
.pv button:focus-visible{outline:2px solid var(--nx-pv-accent,#ff8f3d);outline-offset:1px}
.pv button[aria-pressed=true]{border-color:var(--nx-pv-accent,#ff8f3d)}
.pv-timer{font:600 20px/1 var(--nx-font-mono,ui-monospace,monospace);font-variant-numeric:tabular-nums;min-width:5.5ch}
.pv-count{min-width:7ch;text-align:center}
.pv-msg{color:var(--nx-pv-muted,#a8a8a8);font-size:12px}
`;

const pad = (n) => String(n).padStart(2, "0");
const fmt = (s) => `${Math.floor(s / 3600)}:${pad(Math.floor(s / 60) % 60)}:${pad(s % 60)}`;

/** Paint a snapshot `{html, css, w, h}` into `box` scaled to its width. */
function paint(box, snap) {
  const doc = box.ownerDocument;
  const root = box.shadowRoot || box.attachShadow({ mode: "open" });
  if (!snap) {
    root.replaceChildren();
    return;
  }
  const style = doc.createElement("style");
  style.textContent = snap.css;
  const wrap = doc.createElement("div");
  wrap.style.cssText = "position:absolute;left:0;top:0;transform-origin:0 0;pointer-events:none";
  wrap.innerHTML = snap.html;
  root.replaceChildren(style, wrap);
  box._snap = snap;
  box.style.aspectRatio = `${snap.w} / ${snap.h}`;
  fit(box);
}
function fit(box) {
  const s = box._snap;
  const w = box.clientWidth;
  if (!s || !w || !box.shadowRoot) return;
  box.shadowRoot.lastElementChild.style.transform = `scale(${w / s.w})`;
}

/**
 * Build the view in `root` (an element of `doc`). `send(msg)` delivers commands to the show.
 * @returns {{recv(msg:object):void, dispose():void}}
 */
export function mountView(root, send, { keyTarget } = {}) {
  const doc = root.ownerDocument;
  const style = doc.createElement("style");
  style.textContent = CSS;
  const el = (tag, cls, text) => {
    const n = doc.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
  };
  const btn = (label, title, cmd, extra = {}) => {
    const b = el("button", "", label);
    b.type = "button";
    b.title = title;
    b.setAttribute("aria-label", title);
    // Keep focus where it is: Space and Enter must reach the key handler, not re-click this button.
    b.addEventListener("mousedown", (e) => e.preventDefault());
    if (cmd !== "none") b.addEventListener("click", () => send({ t: "cmd", cmd, ...extra }));
    return b;
  };
  const pv = el("div", "pv");
  pv.setAttribute("role", "application");
  pv.setAttribute("aria-label", "Presenter View");
  const cur = el("div", "pv-slide");
  cur.setAttribute("data-testid", "pv-current");
  cur.setAttribute("aria-label", "Current slide");
  const main = el("div", "pv-main");
  main.append(el("h2", "pv-h", "Current slide"), cur);
  const next = el("div", "pv-slide");
  next.setAttribute("data-testid", "pv-next");
  next.setAttribute("aria-label", "Next slide");
  const end = el("div", "pv-end", "End of slide show");
  end.hidden = true;
  const msg = el("div", "pv-msg");
  msg.setAttribute("role", "status");
  const notes = el("div", "pv-notes");
  notes.setAttribute("data-testid", "pv-notes");
  notes.setAttribute("aria-label", "Speaker notes");
  notes.tabIndex = 0;
  let size = 18;
  notes.style.fontSize = `${size}px`;
  const smaller = el("button", "", "A−");
  const larger = el("button", "", "A+");
  for (const [b, d, t] of [[smaller, -2, "Smaller notes text"], [larger, 2, "Larger notes text"]]) {
    b.type = "button";
    b.title = t;
    b.setAttribute("aria-label", t);
    b.addEventListener("mousedown", (e) => e.preventDefault());
    b.addEventListener("click", () => {
      size = Math.max(10, Math.min(48, size + d));
      notes.style.fontSize = `${size}px`;
    });
  }
  const nh = el("div", "pv-bar");
  nh.style.gridColumn = "auto";
  nh.append(el("h2", "pv-h pv-grow", "Notes"), smaller, larger);
  const side = el("div", "pv-side");
  side.append(el("h2", "pv-h", "Next slide"), next, end, msg, nh, notes);

  const timer = el("span", "pv-timer", "0:00:00");
  timer.setAttribute("data-testid", "pv-timer");
  timer.setAttribute("role", "timer");
  const pause = btn("Pause", "Pause the timer", "none");
  const reset = btn("Reset", "Reset the timer", "none");
  const count = el("span", "pv-count", "");
  count.setAttribute("data-testid", "pv-count");
  count.setAttribute("aria-live", "polite");
  const black = btn("Black", "Black screen (B)", "black");
  const white = btn("White", "White screen (W)", "white");
  const bar = el("div", "pv-bar");
  bar.append(timer, pause, reset, el("span", "pv-grow"), btn("◀ Prev", "Previous (P)", "prev"), count, btn("Next ▶", "Next (N)", "next"), black, white, btn("End show", "End show (Esc)", "end"));
  pv.append(main, side, bar);
  root.replaceChildren(style, pv);

  // Timer: elapsed since the view opened, pausable and resettable; wall-clock based, so a throttled
  // background window does not drift.
  let acc = 0;
  let since = Date.now();
  let paused = false;
  const secs = () => Math.floor((acc + (paused ? 0 : Date.now() - since)) / 1000);
  const tick = () => {
    timer.textContent = fmt(secs());
  };
  const iv = doc.defaultView.setInterval(tick, 250);
  pause.addEventListener("click", () => {
    if (paused) since = Date.now();
    else acc += Date.now() - since;
    paused = !paused;
    pause.textContent = paused ? "Resume" : "Pause";
    pause.title = paused ? "Resume the timer" : "Pause the timer";
    pause.setAttribute("aria-label", pause.title);
    pause.setAttribute("aria-pressed", String(paused));
    tick();
  });
  reset.addEventListener("click", () => {
    acc = 0;
    since = Date.now();
    tick();
  });

  let num = "";
  const onKey = (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const k = e.key;
    const lk = k.toLowerCase();
    let cmd = null;
    if (k === "Escape") cmd = { cmd: "end" };
    else if (k === "ArrowRight" || k === "ArrowDown" || k === " " || k === "PageDown" || lk === "n") cmd = { cmd: "next" };
    else if (k === "ArrowLeft" || k === "ArrowUp" || k === "PageUp" || lk === "p") cmd = { cmd: "prev" };
    else if (lk === "b" || k === ".") cmd = { cmd: "black" };
    else if (lk === "w" || k === ",") cmd = { cmd: "white" };
    else if (k === "Home") cmd = { cmd: "goto", n: 0 };
    else if (k === "End") cmd = { cmd: "goto", n: Infinity };
    else if (/^[0-9]$/.test(k)) {
      num = (num + k).slice(0, 4);
      msg.textContent = `Go to slide ${num} (Enter)`;
      e.preventDefault();
      return;
    } else if (k === "Enter") {
      cmd = num ? { cmd: "goto", n: Number(num) - 1 } : { cmd: "next" };
      num = "";
      msg.textContent = "";
    } else return;
    e.preventDefault();
    send({ t: "cmd", ...cmd });
  };
  const kt = keyTarget || doc;
  if (keyTarget !== false) kt.addEventListener("keydown", onKey);
  const ro = new doc.defaultView.ResizeObserver(() => {
    fit(cur);
    fit(next);
  });
  ro.observe(cur);
  ro.observe(next);

  return {
    recv(m) {
      if (m.t !== "state") return;
      count.textContent = `${m.at + 1} / ${m.count}`;
      notes.textContent = m.notes;
      for (const [b, c] of [[black, "black"], [white, "white"]]) b.setAttribute("aria-pressed", String(m.blank === c));
      m.blank ? cur.setAttribute("data-blank", m.blank) : cur.removeAttribute("data-blank");
      if (m.cur !== undefined) paint(cur, m.cur);
      if (m.next === "end") {
        next.hidden = true;
        end.hidden = false;
      } else {
        end.hidden = true;
        next.hidden = false;
        if (m.next !== undefined) paint(next, m.next);
      }
      msg.textContent = m.error || (m.step && m.step.count ? `Build ${m.step.index} of ${m.step.count} on this slide` : "");
      tick();
    },
    dispose() {
      doc.defaultView.clearInterval(iv);
      ro.disconnect();
      if (keyTarget !== false) kt.removeEventListener("keydown", onKey);
    },
  };
}

/** Popup entry: the opener sets `window.__nxPresenter = { origin }` and loads this module as the page script. */
const boot = typeof window !== "undefined" && window.__nxPresenter;
if (boot) {
  const root = document.body;
  const opener = window.opener;
  const origin = boot.origin;
  const view = mountView(root, (m) => opener.postMessage(m, origin));
  window.addEventListener("message", (e) => {
    if (e.origin !== origin || e.source !== opener) return;
    view.recv(e.data);
  });
  window.addEventListener("pagehide", () => {
    view.dispose();
    opener.postMessage({ t: "closed" }, origin);
  });
  opener.postMessage({ t: "ready" }, origin);
}
