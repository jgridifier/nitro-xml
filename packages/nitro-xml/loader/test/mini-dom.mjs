// SPDX-License-Identifier: MIT
// Just enough DOM for the menu and KeyTips tests (menu-letters.test.mjs) to press real keys in node: a tree with focus, events
// that capture and bubble through `window`, and the selectors that code uses. No layout: whatever is not hidden has a box.

const kebab = (s) => s.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());

/** One compound selector (`button.dd[data-t=Home]:not([hidden])`) against an element. */
function compound(el, sel, scope) {
  const parts = sel.match(/:not\([^)]*\)|:scope|\[[^\]]+\]|\.[\w-]+|\*|[\w-]+/g);
  return parts.every((p) => {
    if (p === "*") return true;
    if (p === ":scope") return el === scope;
    if (p.startsWith(":not(")) return !compound(el, p.slice(5, -1), scope);
    if (p[0] === ".") return el.classList.contains(p.slice(1));
    if (p[0] === "[") {
      const [, name, op, value] = /^\[([\w-]+)(?:(\^?=)"?([^"\]]*)"?)?\]$/.exec(p);
      const have = el.getAttribute(name);
      return have !== null && (!op || (op === "=" ? have === value : have.startsWith(value)));
    }
    return el.localName === p;
  });
}
/** A whole selector, right to left, over descendant and child combinators. */
function matches(el, selector, scope) {
  return selector.split(/,(?![^[(]*[\])])/).some((one) => {
    const steps = one.trim().replace(/\s*>\s*/g, " > ").split(/\s+/);
    const at = (node, i) => {
      if (!node || !compound(node, steps[i], scope)) return false;
      if (i === 0) return true;
      if (steps[i - 1] === ">") return at(node.parentElement, i - 2);
      for (let p = node.parentElement; p; p = p.parentElement) if (at(p, i - 1)) return true;
      return false;
    };
    return at(el, steps.length - 1);
  });
}

class Target {
  listeners = [];
  addEventListener(type, fn, opt) {
    this.listeners.push({ type, fn, capture: opt === true || !!opt?.capture });
  }
  removeEventListener(type, fn) {
    this.listeners = this.listeners.filter((l) => l.type !== type || l.fn !== fn);
  }
}

class El extends Target {
  constructor(doc, localName) {
    super();
    Object.assign(this, { doc, localName, nodeType: 1, parentElement: null, childNodes: [], attrs: new Map(), style: {}, detail: 0 });
    this.dataset = new Proxy(this, {
      get: (t, k) => t.getAttribute("data-" + kebab(String(k))) ?? undefined,
      set: (t, k, v) => (t.setAttribute("data-" + kebab(k), v), true),
      deleteProperty: (t, k) => (t.attrs.delete("data-" + kebab(k)), true),
    });
    this.classList = { contains: (c) => this.className.split(" ").includes(c) };
  }
  getAttribute(n) {
    return this.attrs.has(n) ? this.attrs.get(n) : null;
  }
  setAttribute(n, v) {
    this.attrs.set(n, String(v));
  }
  hasAttribute(n) {
    return this.attrs.has(n);
  }
  get className() {
    return this.getAttribute("class") ?? "";
  }
  set className(v) {
    this.setAttribute("class", v);
  }
  get hidden() {
    return this.attrs.has("hidden");
  }
  set hidden(on) {
    on ? this.attrs.set("hidden", "") : this.attrs.delete("hidden");
  }
  get disabled() {
    return this.attrs.has("disabled");
  }
  set disabled(on) {
    on ? this.attrs.set("disabled", "") : this.attrs.delete("disabled");
  }
  get children() {
    return this.childNodes.filter((n) => n.nodeType === 1);
  }
  get nextElementSibling() {
    const l = this.parentElement?.children ?? [];
    return l[l.indexOf(this) + 1] ?? null;
  }
  get textContent() {
    return this.childNodes.map((n) => (n.nodeType === 3 ? n.data : n.textContent)).join("");
  }
  set textContent(v) {
    this.replaceChildren(...(v === "" ? [] : [String(v)]));
  }
  append(...nodes) {
    for (const n of nodes) {
      if (typeof n === "string") this.childNodes.push({ nodeType: 3, data: n });
      else {
        n.remove();
        n.parentElement = this;
        this.childNodes.push(n);
      }
    }
  }
  appendChild(n) {
    this.append(n);
    return n;
  }
  replaceChildren(...nodes) {
    for (const c of this.children) c.remove();
    this.childNodes = [];
    this.append(...nodes);
  }
  remove() {
    const p = this.parentElement;
    if (!p) return;
    if (this.contains(this.doc.activeElement)) this.doc.activeElement = this.doc.body;
    p.childNodes.splice(p.childNodes.indexOf(this), 1);
    this.parentElement = null;
  }
  contains(n) {
    for (; n; n = n.parentElement) if (n === this) return true;
    return false;
  }
  get isConnected() {
    return this.doc.body.contains(this);
  }
  getRootNode() {
    return this.doc;
  }
  matches(s) {
    return matches(this, s, this);
  }
  closest(s) {
    for (let n = this; n; n = n.parentElement) if (n.matches(s)) return n;
    return null;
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
  get offsetParent() {
    return this.isConnected && !this.closest("[hidden]") ? this.doc.body : null;
  }
  getClientRects() {
    return this.offsetParent ? [{}] : [];
  }
  getBoundingClientRect() {
    return { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 };
  }
  focus() {
    if (!this.offsetParent || this.disabled || this.doc.activeElement === this) return;
    this.doc.activeElement = this;
    this.doc.fire(this, "focusin", {});
  }
  click() {
    if (!this.disabled) this.doc.fire(this, "click", { detail: 0 });
  }
}

/** A fresh page, installed as the globals the menu code reads (`document`, `window`, ...). */
export function page() {
  const doc = new Target();
  const win = new Target();
  doc.createElement = (n) => new El(doc, n);
  doc.body = new El(doc, "body");
  doc.documentElement = new El(doc, "html");
  doc.activeElement = doc.body;
  doc.fire = (target, type, init) => {
    const path = [];
    for (let n = target; n; n = n.parentElement) path.push(n);
    path.push(doc, win);
    let stop = 0;
    const e = {
      type,
      target,
      defaultPrevented: false,
      composedPath: () => path,
      preventDefault: () => (e.defaultPrevented = true),
      stopPropagation: () => (stop = Math.max(stop, 1)),
      stopImmediatePropagation: () => (stop = 2),
      ...init,
    };
    const run = (node, capture) => {
      if (stop) return;
      for (const l of [...node.listeners]) if (l.type === type && (node === target || l.capture === capture) && stop < 2) l.fn.call(node, e);
    };
    for (const n of [...path].reverse()) if (n !== target) run(n, true);
    run(target, true);
    for (const n of path) if (n !== target) run(n, false);
    return e;
  };
  /** Build an element: `h("button.dd", { role: "menuitem" }, "Copy")`. */
  const h = (spec, attrs = {}, ...kids) => {
    const [name, ...cls] = spec.split(".");
    const el = doc.createElement(name);
    if (cls.length) el.className = cls.join(" ");
    for (const [k, v] of Object.entries(attrs)) if (v !== false) el.setAttribute(k, v === true ? "" : v);
    el.append(...kids);
    return el;
  };
  /** Press and release a key where the focus is; the keydown event comes back. */
  const key = (k, mods = {}) => {
    const init = { key: k, code: k, ctrlKey: false, metaKey: false, altKey: k === "Alt", shiftKey: false, repeat: false, isComposing: false, ...mods };
    const e = doc.fire(doc.activeElement, "keydown", init);
    doc.fire(doc.activeElement, "keyup", { ...init, altKey: false });
    return e;
  };
  Object.assign(globalThis, {
    document: doc,
    window: win,
    innerWidth: 1280,
    innerHeight: 800,
    getComputedStyle: () => ({ display: "block" }),
    MutationObserver: class {
      observe() {}
      disconnect() {}
    },
  });
  return { doc, win, h, key };
}
