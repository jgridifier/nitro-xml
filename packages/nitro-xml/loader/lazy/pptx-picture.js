// SPDX-License-Identifier: MIT
// Pictures from outside the deck (PowerPoint, and Word at the caret): Insert > Picture (a file picker), Ctrl+V of an image and a
// dropped image file. Each one sends the file's bytes to the engine as ONE undoable `insert.picture` edit; the
// engine reads the kind and natural size from the file header, fits the picture on the slide and selects it.
// An SVG (a file, or an icon from Insert > Icons) goes in with a PNG copy drawn here, the way PowerPoint saves one.
// A file that is not a PNG, JPEG, GIF, BMP or SVG, or a damaged one, comes back as a refusal on the element's error
// event (never dropped silently).
import { applyChromePatch } from "./chrome-patch.js";
import { fromFrame } from "./frame-scope.js";

const stageOf = (el) => el.shadowRoot && el.shadowRoot.querySelector("[aria-roledescription=slide]");

/** Standard base64 of a file's bytes, in chunks the argument limit of `fromCharCode` allows. */
function base64(bytes) {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

/**
 * @param {HTMLElement} el the nitro-pptx element
 * @param {Blob} file the image file
 * @param {{x:number,y:number}=} at slide pixel the picture is centred on (a drop point); omitted centres it on the slide
 */
export async function insertImageFile(el, file, at) {
  const bytes = new Uint8Array(await file.arrayBuffer());
  const head = new TextDecoder().decode(bytes.subarray(0, 512)).trimStart();
  if (file.type === "image/svg+xml" || /^(<\?xml|<!|<svg)/.test(head)) return insertSvg(el, new TextDecoder().decode(bytes), { at });
  await send(el, { command: "insert.picture", data: base64(bytes), ...(at ? { x: at.x, y: at.y } : {}) });
}

/** The PNG copy PowerPoint keeps beside an SVG, drawn at twice `w` x `h` (at most 1024 a side); null where it can't be drawn. */
async function svgPng(svg, w, h) {
  if (typeof document === "undefined" || typeof Image === "undefined") return null;
  const k = Math.min(2, 1024 / Math.max(w, h));
  const url = URL.createObjectURL(new Blob([svg], { type: "image/svg+xml" }));
  try {
    const img = new Image();
    img.width = Math.round(w * k);
    img.height = Math.round(h * k);
    await new Promise((ok, no) => ((img.onload = ok), (img.onerror = no), (img.src = url)));
    const c = document.createElement("canvas");
    c.width = img.width;
    c.height = img.height;
    c.getContext("2d").drawImage(img, 0, 0, c.width, c.height);
    const blob = await new Promise((ok) => c.toBlob(ok, "image/png"));
    return blob ? base64(new Uint8Array(await blob.arrayBuffer())) : null;
  } catch {
    return null;
  } finally {
    URL.revokeObjectURL(url);
  }
}

/**
 * Insert an SVG picture (Insert > Icons, an SVG file) as one undoable edit, with a PNG copy for older viewers.
 * @param {HTMLElement} el the nitro-pptx element
 * @param {string} svg the SVG markup
 * @param {{at?: {x:number,y:number}, width?: number, height?: number}=} o box size in slide pixels (one side keeps the SVG's proportions) and centre
 */
export async function insertSvg(el, svg, o = {}) {
  const spec = { command: o.command || "insert.picture", data: base64(new TextEncoder().encode(svg)) };
  if (o.at) Object.assign(spec, { x: o.at.x, y: o.at.y });
  if (o.width) spec.width = o.width;
  if (o.height) spec.height = o.height;
  const box = /viewBox\s*=\s*["']\s*[-\d.]+[\s,]+[-\d.]+[\s,]+([\d.]+)[\s,]+([\d.]+)/.exec(svg);
  const ratio = box ? Number(box[2]) / Number(box[1]) || 1 : 1;
  const w = o.width || (o.height ? o.height / ratio : box ? Number(box[1]) : 96);
  const h = o.height || w * ratio;
  const png = await svgPng(svg, w, h);
  if (png) spec.fallback = png;
  await send(el, spec);
}

async function send(el, spec) {
  // Word: at the caret, as any ribbon command.
  if (el.localName === "nitro-docx") {
    const { command, x, y, ...file } = spec;
    const r = await el.shellAction("cmd", `${command}=${JSON.stringify(file)}`);
    if (r && r.pe) throw Object.assign(new Error(r.pe.message), { name: "NitroError", code: r.pe.code });
    return;
  }
  if (!stageOf(el)) throw Object.assign(new Error("no slide to insert a picture on"), { name: "NitroError", code: "no_slide" });
  el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
  const patch = await el._d.applyEdit(JSON.stringify(spec));
  patch && el._ch && applyChromePatch(el._ch, JSON.parse(patch));
  el._tick();
  // The new picture is the selection: older text selections go.
  if (el._nxPptxInserted) await el._nxPptxInserted(false);
}

/** A video's first frame (a little in, past a black lead-in) as a PNG in base64; null where it can't be drawn. */
async function firstFrame(file) {
  if (typeof document === "undefined") return null;
  const url = URL.createObjectURL(file);
  const v = document.createElement("video");
  v.muted = true;
  v.preload = "auto";
  v.playsInline = true;
  try {
    await new Promise((ok, no) => {
      const t = setTimeout(() => no(new Error("timeout")), 5000);
      v.onloadeddata = () => {
        v.onseeked = () => (clearTimeout(t), ok());
        v.currentTime = Math.min(0.5, (v.duration || 1) / 10);
      };
      v.onerror = () => (clearTimeout(t), no(new Error("unplayable")));
      v.src = url;
    });
    const k = Math.min(1, 1280 / Math.max(v.videoWidth, v.videoHeight));
    const c = document.createElement("canvas");
    c.width = Math.max(1, Math.round(v.videoWidth * k));
    c.height = Math.max(1, Math.round(v.videoHeight * k));
    c.getContext("2d").drawImage(v, 0, 0, c.width, c.height);
    const blob = await new Promise((ok) => c.toBlob(ok, "image/png"));
    return blob ? base64(new Uint8Array(await blob.arrayBuffer())) : null;
  } catch {
    return null;
  } finally {
    URL.revokeObjectURL(url);
  }
}

/**
 * Insert > Video / Audio (#1434): `file` goes on the slide as one undoable `insert.media` edit. A video shows its
 * first frame; a sound (or a video the browser can't draw) the engine's plain poster.
 * @param {HTMLElement} el the nitro-pptx element
 * @param {Blob} file an MP4, M4V or MOV video, or an MP3, M4A or WAV sound
 * @param {{x:number,y:number}=} at slide pixel it is centred on; omitted centres it on the slide
 */
export async function insertMediaFile(el, file, at) {
  const bytes = new Uint8Array(await file.arrayBuffer());
  const spec = { command: "insert.media", data: base64(bytes) };
  if (/^video\//.test(file.type) || /\.(mp4|m4v|mov)$/i.test(file.name || "")) {
    const poster = await firstFrame(file);
    if (poster) spec.poster = poster;
  }
  if (at) Object.assign(spec, { x: at.x, y: at.y });
  await send(el, spec);
}

/**
 * Change Picture (#1424): `file` replaces the selected picture's image, fitted in its box, as one undoable edit. With
 * `command` `format.picture-fill` (Shape Fill > Picture, #1285) it fills the selected shapes instead.
 */
export async function changeImageFile(el, file, command = "picture.change") {
  // Word: the picked picture, by the ribbon's command; an SVG goes with its PNG copy.
  if (el.localName === "nitro-docx") {
    const bytes = new Uint8Array(await file.arrayBuffer());
    const head = new TextDecoder().decode(bytes.subarray(0, 512)).trimStart();
    if (file.type === "image/svg+xml" || /^(<\?xml|<!|<svg)/.test(head)) return insertSvg(el, new TextDecoder().decode(bytes), { command });
    return send(el, { command, data: base64(bytes) });
  }
  const spec = { command, data: base64(new Uint8Array(await file.arrayBuffer())) };
  el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
  const patch = await el._d.applyEdit(JSON.stringify(spec));
  patch && el._ch && applyChromePatch(el._ch, JSON.parse(patch));
  el._tick();
}

/** Insert every file, in order; a refused one is reported on the error event and the rest still go in. */
export async function insertImageFiles(el, files, at) {
  for (const file of files) {
    try {
      await insertImageFile(el, file, at);
    } catch (err) {
      el._emitError(err);
    }
  }
}

/** The first `image/*` file of a paste's or drop's data, or null. */
export function imageOf(data) {
  if (!data) return null;
  for (const item of data.items || []) if (item.kind === "file" && item.type.startsWith("image/")) return item.getAsFile();
  for (const file of data.files || []) if (file.type.startsWith("image/")) return file;
  return null;
}

/**
 * Dropping files on the slide inserts them at the drop point. Only drags that carry files are taken, so shape
 * and text drags are untouched.
 */
export function attachDrop(el, signal, editable) {
  const hasFiles = (e) => editable() && !fromFrame(e) && !!e.dataTransfer && [...(e.dataTransfer.types || [])].includes("Files");
  el.addEventListener(
    "dragover",
    (e) => {
      if (!hasFiles(e) || !stageOf(el)) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
    },
    { signal },
  );
  el.addEventListener(
    "drop",
    (e) => {
      const stage = stageOf(el);
      if (!hasFiles(e) || !stage) return;
      e.preventDefault();
      e.stopPropagation();
      // Client point -> slide px (the stage is laid out at its natural size, then scaled).
      const r = stage.getBoundingClientRect();
      const k = r.width / stage.offsetWidth;
      const at = { x: (e.clientX - r.left) / k, y: (e.clientY - r.top) / k };
      void insertImageFiles(el, [...e.dataTransfer.files], at);
    },
    { signal },
  );
}
