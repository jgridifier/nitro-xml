// SPDX-License-Identifier: MIT
// PowerPoint pictures from outside the deck: Insert > Picture (a file picker), Ctrl+V of an image and a
// dropped image file. Each one sends the file's bytes to the engine as ONE undoable `insert.picture` edit; the
// engine reads the kind and natural size from the file header, fits the picture on the slide and selects it.
// A file that is not a PNG, JPEG, GIF or BMP, or a damaged one, comes back as a refusal on the element's error
// event (never dropped silently).
import { applyChromePatch } from "./chrome-patch.js";

const ACCEPT = "image/png,image/jpeg,image/gif,image/bmp,.png,.jpg,.jpeg,.gif,.bmp";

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
  if (!stageOf(el)) throw Object.assign(new Error("no slide to insert a picture on"), { name: "NitroError", code: "no_slide" });
  const spec = { command: "insert.picture", data: base64(new Uint8Array(await file.arrayBuffer())) };
  if (at) Object.assign(spec, { x: at.x, y: at.y });
  el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
  const patch = await el._d.applyEdit(JSON.stringify(spec));
  patch && el._ch && applyChromePatch(el._ch, JSON.parse(patch));
  el._tick();
  // The new picture is the selection: older text selections go.
  if (el._nxPptxInserted) await el._nxPptxInserted(false);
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

/**
 * Insert > Picture: open the file picker. Resolves once the choice is handled (inserted, refused or cancelled).
 * @returns {Promise<{ok:boolean}>}
 */
export function pickPicture(el) {
  return new Promise((done) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = ACCEPT;
    input.multiple = true;
    input.addEventListener("change", () => {
      const files = [...input.files];
      if (!files.length) return done({ ok: true });
      insertImageFiles(el, files).then(() => done({ ok: true }));
    });
    input.addEventListener("cancel", () => done({ ok: true }));
    input.click();
  });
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
  const hasFiles = (e) => editable() && !!e.dataTransfer && [...(e.dataTransfer.types || [])].includes("Files");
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
