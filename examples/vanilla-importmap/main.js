// SPDX-License-Identifier: MIT
import {
  ACCEPT,
  defineNitroDocx,
  defineNitroPptx,
  defineNitroXlsx,
  extensionOf,
  initCore,
  wasmSupported,
} from "nitro-xml/loader";
import { GRID_CSS } from "nitro-xml/xlsx-grid-css.js";

const FORMATS = {
  docx: { tag: "nitro-docx", url: "../../demo/samples/notes.docx" },
  xlsx: { tag: "nitro-xlsx", url: "../../demo/samples/sample.xlsx" },
  pptx: { tag: "nitro-pptx", url: "../../demo/samples/deck.pptx" },
};

const EXT_TO_FORMAT = {
  docx: "docx",
  docm: "docx",
  dotx: "docx",
  dotm: "docx",
  xlsx: "xlsx",
  xlsm: "xlsx",
  xltx: "xlsx",
  xltm: "xlsx",
  pptx: "pptx",
  pptm: "pptx",
  potx: "pptx",
  potm: "pptx",
};

const host = document.getElementById("viewer-host");
const statusEl = document.getElementById("status");
const linkPreviewEl = document.getElementById("link-preview");
const fileInput = document.getElementById("file-input");
const buttons = Array.from(document.querySelectorAll("button.fmt"));

fileInput.accept = ACCEPT;

function setStatus(state, text) {
  statusEl.dataset.state = state;
  statusEl.textContent = text;
}

function injectXlsxGridCss(el) {
  if (!el.shadowRoot || el.shadowRoot.querySelector("style[data-nitro-grid]")) return;
  const style = document.createElement("style");
  style.dataset.nitroGrid = "";
  style.textContent = GRID_CSS;
  el.shadowRoot.appendChild(style);
}

let coreReady = null;
async function ensureCore() {
  if (!wasmSupported()) {
    const err = Object.assign(new Error("WebAssembly is required"), { code: "unsupported_browser" });
    setStatus("error", err.message);
    throw err;
  }
  if (!coreReady) {
    coreReady = (async () => {
      await initCore({ fontSource: false });
      defineNitroDocx();
      defineNitroXlsx();
      defineNitroPptx();
    })();
  }
  return coreReady;
}

let activeLoadId = 0;

async function openViewer(format, openFn) {
  const loadId = ++activeLoadId;
  const spec = FORMATS[format];
  if (!spec) {
    throw Object.assign(new Error(`Unsupported format: ${format}`), { code: "unsupported_format" });
  }
  for (const btn of buttons) {
    btn.setAttribute("aria-pressed", String(btn.dataset.format === format));
  }
  setStatus("loading", "loading");
  linkPreviewEl.textContent = "";

  try {
    await ensureCore();
    if (loadId !== activeLoadId) return;

    const el = document.createElement(spec.tag);
    el.setAttribute("theme", "quiet");
    el.addEventListener("error", (ev) => {
      const detail = ev instanceof CustomEvent ? ev.detail : null;
      const msg = detail?.message || "Viewer error";
      setStatus("error", `error: ${msg}`);
    });
    // Load lifecycle: nitro-progress (phase, loaded, total) then nitro-load (everything loaded).
    // pptx only: fires when a slide show starts and ends (el.startSlideShow() / el.endSlideShow()).
    el.addEventListener("nitro-slideshow", (ev) => {
      statusEl.dataset.slideshow = ev.detail.state === "start" ? "running" : "ended";
    });
    el.addEventListener("nitro-progress", (ev) => {
      statusEl.dataset.phase = ev.detail.phase;
    });
    el.addEventListener("nitro-load", () => {
      statusEl.dataset.phase = "loaded";
    });
    el.addEventListener("nitro-hyperlink", (ev) => {
      linkPreviewEl.textContent = `${ev.detail.text || "link"}: ${ev.detail.href}`;
    });

    host.replaceChildren(el);
    if (format === "xlsx") injectXlsxGridCss(el);

    await openFn(el);
    if (loadId !== activeLoadId) return;
    if (format === "xlsx") injectXlsxGridCss(el);
    await el.document?.tick();
    window.vanillaViewer = el;
    setStatus("ready", "ready");
  } catch (err) {
    if (loadId === activeLoadId) {
      const msg = err && typeof err === "object" && "message" in err ? err.message : String(err);
      setStatus("error", `error: ${msg}`);
    }
    throw err;
  }
}

function openSample(format) {
  const spec = FORMATS[format];
  return openViewer(format, (el) => el.loadUrl(spec.url));
}

for (const btn of buttons) {
  btn.addEventListener("click", () => {
    const fmt = btn.dataset.format;
    const url = new URL(location.href);
    url.searchParams.set("format", fmt);
    history.replaceState(null, "", url);
    void openSample(fmt);
  });
}

fileInput.addEventListener("change", () => {
  const file = fileInput.files?.[0];
  if (!file) return;
  const ext = extensionOf(file.name);
  const fmt = EXT_TO_FORMAT[ext];
  if (!fmt) {
    setStatus("error", `error: unsupported file ${file.name}`);
    return;
  }
  void openViewer(fmt, (el) => el.loadFile(file, file.name));
});

const requested = new URLSearchParams(location.search).get("format") || "xlsx";
const initial = Object.hasOwn(FORMATS, requested) ? requested : "xlsx";
void openSample(initial);
