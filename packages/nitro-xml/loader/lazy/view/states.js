// SPDX-License-Identifier: MIT
// Calm loading, empty and error states for mode="view": a skeleton shaped like the document, or one plain
// sentence with one action. Called from lazy/states.js when the element is in view mode.
import { ensureStyle } from "./style.js";
import { setView } from "./index.js";

const LAYOUT = { "nitro-xlsx": "grid", "nitro-pptx": "slide" };
/** Retrying cannot fix these, so the sentence stays and the button goes. */
const FINAL = ["unsupported_browser", "unsupported_format", "input_too_large"];
const ACC = {
  "nitro-xlsx": ".xlsx,.xlsm,.xltx,.xltm",
  "nitro-docx": ".docx,.docm,.dotx,.dotm",
  "nitro-pptx": ".pptx,.pptm,.potx,.potm",
};

const mk = (tag, attrs = {}, text) => {
  const e = document.createElement(tag);
  for (const k in attrs) e.setAttribute(k, attrs[k]);
  if (text != null) e.textContent = text;
  return e;
};

export function render(host, kind, err) {
  // The load may have finished (or another state taken over) while this chunk was loading.
  if (host._stk !== kind) return;
  host._surf();
  ensureStyle(host._s);
  // The bar is up from the first state (loading), not only once the document is open.
  setView(host, true);
  const m = host._m;
  m.hidden = false;
  m.className = "msg vw-msg";
  m.replaceChildren();
  host._pg = null;
  if (kind === "loading") {
    const sk = mk("div", { class: "vw-sk", role: "status", "aria-label": "Opening file", "data-layout": LAYOUT[host.localName] || "page" });
    sk.append(mk("i"));
    m.append(sk);
    return;
  }
  const box = mk("div", { class: "vw-st", "data-state": kind });
  if (kind === "error") {
    box.setAttribute("role", "alert");
    const code = (err && err.code) || "unknown_error";
    box.append(mk("p", {}, "This file couldn't be opened."), mk("small", { "data-nx-code": "" }, code));
    if (host._rt && !FINAL.includes(code)) {
      const b = mk("button", { type: "button", "data-nx-retry": "" }, "Try again");
      // A failed retry already went through the element's error path (_fail); _emitError ignores an error it has reported.
      b.onclick = () => host._rt().catch((e) => host._emitError(e));
      box.append(b);
    }
  } else {
    const input = mk("input", { type: "file", accept: ACC[host.localName] || "", hidden: "" });
    const b = mk("button", { type: "button", "data-nx-browse": "" }, "Choose a file");
    // loadFile already reported a failure through _fail; _emitError ignores an error it has reported.
    b.onclick = () => input.click();
    input.onchange = () => input.files[0] && host.loadFile(input.files[0]).catch((e) => host._emitError(e));
    box.append(mk("p", {}, "No file is open."), b, input);
  }
  m.append(box);
}
