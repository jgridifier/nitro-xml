// SPDX-License-Identifier: MIT
// Enough DOM to mount the real Office frame in node (office-frame.test.mjs): innerHTML, shadow roots, slots, focus, custom
// events with the browser's path and retargeting, and attribute observers. No layout: everything not hidden has one box.

const kebab = (s) => s.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());
const VOID = new Set(["input", "br", "hr", "img", "path", "circle", "rect", "line"]);
const unescape = (s) => s.replace(/&#(\d+);/g, (_, n) => String.fromCharCode(n)).replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");

/** Split on `sep` outside brackets, parentheses and quotes. */
function split(s, sep) {
  const out = [];
  let depth = 0;
  let quote = "";
  let cur = "";
  for (const c of s) {
    if (quote) quote = c === quote ? "" : quote;
    else if (c === '"' || c === "'") quote = c;
    else if (c === "[" || c === "(") depth++;
    else if (c === "]" || c === ")") depth--;
    if (c === sep && !depth && !quote) {
      out.push(cur);
      cur = "";
    } else cur += c;
  }
  return [...out, cur].map((x) => x.trim()).filter(Boolean);
}
const PART = /^(?:#([\w-]+)|\.([\w-]+)|\[([\w-]+)(?:([\^*~$]?=)(?:"([^"]*)"|'([^']*)'|([^\]"'\s]*)))?\s*i?\]|:(not|is|has)\(((?:[^()]|\([^()]*\))*)\)|:([\w-]+)|(\*|[\w-]+))/;
function compound(el, sel, scope) {
  for (let rest = sel; rest; ) {
    const m = PART.exec(rest);
    if (!m) throw new Error(`shadow-dom: selector "${sel}"`);
    rest = rest.slice(m[0].length);
    const [, id, cls, attr, op, v1, v2, v3, fn, arg, pseudo, tag] = m;
    let ok;
    if (id) ok = el.getAttribute("id") === id;
    else if (cls) ok = el.classList.contains(cls);
    else if (attr) {
      const have = el.getAttribute(attr);
      const want = v1 ?? v2 ?? v3;
      ok = have !== null && (!op || { "=": have === want, "^=": have.startsWith(want), "*=": have.includes(want), "~=": have.split(" ").includes(want), "$=": have.endsWith(want) }[op]);
    } else if (fn === "has") ok = !!el.querySelector(arg.replace(/^>/, ":scope>"));
    else if (fn) ok = matches(el, arg, scope) === (fn === "is");
    else if (pseudo) ok = pseudo === "scope" ? el === scope : false;
    else ok = tag === "*" || el.localName === tag;
    if (!ok) return false;
  }
  return true;
}
function matches(el, selector, scope) {
  return split(selector, ",").some((one) => {
    const steps = split(one.replace(/\s*>\s*(?![^([]*[\])])/g, " > "), " ");
    const at = (n, i) => {
      if (n?.nodeType !== 1 || !compound(n, steps[i], scope)) return false;
      if (!i) return true;
      if (steps[i - 1] === ">") return at(n.parentNode, i - 2);
      for (let p = n.parentNode; p; p = p.parentNode) if (at(p, i - 1)) return true;
      return false;
    };
    return at(el, steps.length - 1);
  });
}

class Node extends EventTarget {
  constructor(doc, nodeType) {
    super();
    Object.assign(this, { ownerDocument: doc, nodeType, parentNode: null, childNodes: [], listeners: [] });
  }
  addEventListener(type, fn, opt) {
    const o = typeof opt === "object" && opt ? opt : { capture: !!opt };
    if (!fn || o.signal?.aborted) return;
    const l = { type, fn, capture: !!o.capture, once: !!o.once };
    this.listeners.push(l);
    o.signal?.addEventListener("abort", () => (this.listeners = this.listeners.filter((x) => x !== l)));
  }
  removeEventListener(type, fn, opt) {
    const capture = typeof opt === "object" && opt ? !!opt.capture : !!opt;
    this.listeners = this.listeners.filter((l) => l.type !== type || l.fn !== fn || l.capture !== capture);
  }
  dispatchEvent(e) {
    return this.ownerDocument.send(this, e);
  }
  get children() {
    return this.childNodes.filter((n) => n.nodeType === 1);
  }
  get firstChild() {
    return this.childNodes[0] ?? null;
  }
  get firstElementChild() {
    return this.children[0] ?? null;
  }
  get lastElementChild() {
    return this.children.at(-1) ?? null;
  }
  get nextElementSibling() {
    const l = this.parentNode?.children ?? [];
    return l[l.indexOf(this) + 1] ?? null;
  }
  get previousElementSibling() {
    const l = this.parentNode?.children ?? [];
    return l[l.indexOf(this) - 1] ?? null;
  }
  get childElementCount() {
    return this.children.length;
  }
  get parentElement() {
    return this.parentNode?.nodeType === 1 ? this.parentNode : null;
  }
  get isConnected() {
    let n = this;
    while (n) {
      if (n === this.ownerDocument) return true;
      n = n.parentNode || n.host;
    }
    return false;
  }
  getRootNode() {
    let n = this;
    while (n.parentNode) n = n.parentNode;
    return n;
  }
  contains(n) {
    for (; n; n = n.parentNode) if (n === this) return true;
    return false;
  }
  insertBefore(n, ref) {
    if (typeof n === "string") n = Object.assign(new Node(this.ownerDocument, 3), { data: n });
    if (n.parentNode) n.parentNode.removeChild(n);
    n.parentNode = this;
    this.childNodes.splice(ref ? this.childNodes.indexOf(ref) : this.childNodes.length, 0, n);
    return n;
  }
  appendChild(n) {
    return this.insertBefore(n, null);
  }
  append(...nodes) {
    for (const n of nodes) Node.prototype.insertBefore.call(this, n, null);
  }
  prepend(...nodes) {
    const first = this.firstChild;
    for (const n of nodes) this.insertBefore(n, first);
  }
  removeChild(n) {
    // A node that leaves its place loses the focus, wherever it goes next.
    if (n.contains(this.ownerDocument.deepFocus)) this.ownerDocument.deepFocus = null;
    this.childNodes.splice(this.childNodes.indexOf(n), 1);
    n.parentNode = null;
    return n;
  }
  remove() {
    this.parentNode?.removeChild(this);
  }
  replaceChildren(...nodes) {
    for (const c of [...this.childNodes]) this.removeChild(c);
    this.append(...nodes);
  }
  get textContent() {
    return this.nodeType === 3 ? this.data : this.childNodes.map((n) => n.textContent).join("");
  }
  set textContent(v) {
    if (this.nodeType === 3) this.data = String(v);
    else this.replaceChildren(...(v === "" || v == null ? [] : [String(v)]));
  }
  querySelectorAll(s) {
    const out = [];
    const walk = (n) => n.children.forEach((c) => (matches(c, s, this) && out.push(c), walk(c)));
    walk(this);
    return out;
  }
  querySelector(s) {
    return this.querySelectorAll(s)[0] ?? null;
  }
  set innerHTML(html) {
    this.replaceChildren();
    let at = this;
    for (const m of html.matchAll(/<!--[\s\S]*?-->|<\/([\w-]+)>|<([\w-]+)((?:\s+[\w:-]+(?:=(?:"[^"]*"|'[^']*'|[^\s>"']+))?)*)\s*(\/?)>|([^<]+)/g)) {
      const [, close, open, attrs, self, text] = m;
      if (text) at.append(unescape(text));
      else if (close) at = at.localName === close ? at.parentNode : at;
      else if (open) {
        const el = at.ownerDocument.createElement(open);
        for (const a of attrs.matchAll(/([\w:-]+)(?:=(?:"([^"]*)"|'([^']*)'|([^\s>"']+)))?/g)) el.setAttribute(a[1], unescape(a[2] ?? a[3] ?? a[4] ?? ""));
        at.append(el);
        if (!self && !VOID.has(open)) at = el;
      }
    }
  }
}

class Shadow extends Node {
  constructor(host) {
    super(host.ownerDocument, 11);
    this.host = host;
  }
  get activeElement() {
    for (let n = this.ownerDocument.deepFocus; n; n = n.getRootNode().host) if (n.getRootNode() === this) return n;
    return null;
  }
}

const reflect = (proto, names, bool) => {
  for (const [prop, attr] of Object.entries(names))
    Object.defineProperty(proto, prop, {
      get() {
        return bool ? this.hasAttribute(attr) : this.getAttribute(attr) ?? "";
      },
      set(v) {
        if (bool) this.toggleAttribute(attr, !!v);
        else this.setAttribute(attr, v);
      },
    });
};

export class El extends Node {
  constructor(doc, localName) {
    super(doc, 1);
    Object.assign(this, { localName, tagName: localName.toUpperCase(), attrs: new Map(), shadowRoot: null, scrollTop: 0, scrollLeft: 0, value: "" });
    const css = new Map();
    this.style = new Proxy(
      { setProperty: (k, v) => void css.set(k, v), removeProperty: (k) => css.delete(k), getPropertyValue: (k) => css.get(k) ?? "" },
      { set: (t, k, v) => (css.set(k, v), (t[k] = v), true) },
    );
    this.dataset = new Proxy(
      {},
      {
        get: (_, k) => this.getAttribute("data-" + kebab(String(k))) ?? undefined,
        set: (_, k, v) => (this.setAttribute("data-" + kebab(k), v), true),
        has: (_, k) => this.hasAttribute("data-" + kebab(String(k))),
        deleteProperty: (_, k) => (this.removeAttribute("data-" + kebab(k)), true),
      },
    );
    const list = () => (this.getAttribute("class") ?? "").split(/\s+/).filter(Boolean);
    this.classList = {
      contains: (c) => list().includes(c),
      add: (...c) => this.setAttribute("class", [...new Set([...list(), ...c])].join(" ")),
      remove: (...c) => this.setAttribute("class", list().filter((x) => !c.includes(x)).join(" ")),
      toggle: (c, on = !list().includes(c)) => this.classList[on ? "add" : "remove"](c),
    };
  }
  attachShadow() {
    return (this.shadowRoot = new Shadow(this));
  }
  get assignedSlot() {
    const walk = (n) => n.children.map((c) => (c.localName === "slot" ? c : walk(c))).find(Boolean) ?? null;
    return this.parentNode?.shadowRoot ? walk(this.parentNode.shadowRoot) : null;
  }
  getAttribute(n) {
    return this.attrs.has(n) ? this.attrs.get(n) : null;
  }
  hasAttribute(n) {
    return this.attrs.has(n);
  }
  setAttribute(n, v) {
    this.attrs.set(n, String(v));
    this.ownerDocument.attributeChanged(this, n);
  }
  removeAttribute(n) {
    if (this.attrs.delete(n)) this.ownerDocument.attributeChanged(this, n);
  }
  toggleAttribute(n, on = !this.attrs.has(n)) {
    if (on) this.attrs.has(n) || this.setAttribute(n, "");
    else this.removeAttribute(n);
    return on;
  }
  matches(s) {
    return matches(this, s, this);
  }
  closest(s) {
    for (let n = this; n?.nodeType === 1; n = n.parentNode) if (n.matches(s)) return n;
    return null;
  }
  get offsetParent() {
    return this.isConnected && !this.closest("[hidden]") ? this.ownerDocument.body : null;
  }
  getClientRects() {
    return this.offsetParent ? [{}] : [];
  }
  getBoundingClientRect() {
    return { left: 0, top: 0, right: 900, bottom: 600, width: 900, height: 600 };
  }
  get clientWidth() {
    return 900;
  }
  get clientHeight() {
    return 600;
  }
  get scrollWidth() {
    return 900;
  }
  scrollIntoView() {}
  focus() {
    this.ownerDocument.deepFocus = this;
    this.dispatchEvent(new CustomEvent("focusin", { bubbles: true, composed: true }));
  }
  click(detail = 0) {
    if (!this.disabled) this.dispatchEvent(Object.assign(new Event("click", { bubbles: true, composed: true, cancelable: true }), { press: detail }));
  }
}
reflect(El.prototype, { id: "id", className: "class", title: "title", type: "type", accept: "accept" });
reflect(El.prototype, { hidden: "hidden", disabled: "disabled" }, true);
Object.defineProperty(El.prototype, "tabIndex", {
  get() {
    return Number(this.getAttribute("tabindex") ?? -1);
  },
  set(v) {
    this.setAttribute("tabindex", v);
  },
});

/** A fresh page, installed as the globals the loader reads. `flush()` lets observers, microtasks and dynamic imports run. */
export function page() {
  const observers = new Set();
  const win = new Node(null, 0);
  const doc = new Node(null, 9);
  win.ownerDocument = doc.ownerDocument = doc;
  Object.assign(doc, { deepFocus: null, createElement: (n) => new El(doc, n), createElementNS: (_, n) => new El(doc, n), fonts: null });
  doc.documentElement = new El(doc, "html");
  doc.body = new El(doc, "body");
  doc.append(doc.documentElement);
  doc.documentElement.append(doc.body);
  Object.defineProperty(doc, "activeElement", {
    get() {
      let n = doc.deepFocus;
      while (n && n.getRootNode() !== doc) n = n.getRootNode().host;
      return n ?? doc.body;
    },
  });
  doc.attributeChanged = (target, attributeName) => {
    for (const o of observers) if (o.seen.some((s) => s.target === target && s.attributes && (!s.attributeFilter || s.attributeFilter.includes(attributeName)))) o.queue({ type: "attributes", target, attributeName });
  };
  /** The browser's dispatch: up through slots and shadow hosts, each listener seeing the target its own tree may see. */
  doc.send = (target, e) => {
    const path = [];
    for (let n = target; n; ) {
      path.push(n);
      n = n.assignedSlot || n.parentNode || (n.nodeType === 11 && (e.composed || n !== target.getRootNode()) ? n.host : null);
    }
    if (path.at(-1) === doc) path.push(win);
    const seenFrom = (node) => {
      let t = target;
      const above = (r) => {
        for (let n = node; n; n = n.parentNode || n.host) if (n === r) return true;
        return false;
      };
      while (t.getRootNode().nodeType === 11 && !above(t.getRootNode())) t = t.getRootNode().host;
      return t;
    };
    let stop = 0;
    const over = {
      composedPath: () => path,
      stopPropagation: () => void (stop ||= 1),
      stopImmediatePropagation: () => void (stop = 2),
    };
    for (const k of Object.keys(over)) Object.defineProperty(e, k, { value: over[k], configurable: true });
    if (e.press !== undefined) Object.defineProperty(e, "detail", { value: e.press });
    const run = (node, capture) => {
      if (stop) return;
      Object.defineProperty(e, "target", { value: node === win ? doc.activeElement && seenFrom(doc) : seenFrom(node), configurable: true });
      for (const l of [...node.listeners]) if (l.type === e.type && l.capture === capture && stop < 2) l.fn.call ? l.fn.call(node, e) : l.fn.handleEvent(e);
      if (!capture && typeof node["on" + e.type] === "function") node["on" + e.type](e);
    };
    for (const n of [...path].reverse()) run(n, true);
    for (const n of path) if (n === target || n.shadowRoot || e.bubbles) run(n, false);
    return !e.defaultPrevented;
  };
  class Observer {
    constructor(fn) {
      Object.assign(this, { fn, seen: [], records: [] });
    }
    observe(target, opts) {
      this.seen.push({ target, ...opts });
      observers.add(this);
    }
    queue(r) {
      if (this.records.push(r) === 1) queueMicrotask(() => this.records.length && this.fn(this.records.splice(0), this));
    }
    disconnect() {
      this.seen = [];
      this.records = [];
      observers.delete(this);
    }
  }
  class Resize {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  Object.assign(globalThis, {
    document: doc,
    window: win,
    MutationObserver: Observer,
    ResizeObserver: Resize,
    innerWidth: 1280,
    innerHeight: 800,
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
    getComputedStyle: (n) => ({ display: "none", position: n.getAttribute("data-position") || "static" }),
    localStorage: { getItem: () => null, setItem() {} },
    requestAnimationFrame: (fn) => setTimeout(fn, 0).unref(),
    cancelAnimationFrame: clearTimeout,
    addEventListener: (...a) => win.addEventListener(...a),
    removeEventListener: (...a) => win.removeEventListener(...a),
    CSS: { escape: (s) => s },
  });
  const flush = async (n = 6) => {
    while (n--) await new Promise((r) => setTimeout(r, 2));
  };
  const key = (target, k, mods = {}) => {
    const e = Object.assign(new Event("keydown", { bubbles: true, composed: true, cancelable: true }), { key: k, code: k, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...mods });
    target.dispatchEvent(e);
    return e;
  };
  return { doc, win, flush, key, listeners: () => doc.listeners.length + win.listeners.length };
}
