// SPDX-License-Identifier: MIT
import { initCore } from "../bootstrap.js";
async function metadata(el) {
  const { glue } = await initCore();
  try {
    return JSON.parse(glue.saveMetadata(el.document?._name || el._fn || "", el.localName));
  } catch (error) {
    throw Object.assign(new Error(error.message), { name: "NitroError", code: error.code });
  }
}
export async function saveAs(el) {
  if (el._readonly || !el.document) {
    throw Object.assign(new Error(el._readonly ? "read-only" : "no document"), {
      name: "NitroError", code: el._readonly ? "read_only" : "no_document",
    });
  }
  const info = await metadata(el);
  try {
    const bytes = await el.save();
    return { blob: new Blob([bytes], { type: info.type }), ...info };
  } catch (error) {
    throw Object.assign(new Error(error.message), error, {
      name: "NitroError", code: error.code || "save_failed",
    });
  }
}
export async function downloadBytes(bytes, name) {
  if (typeof document === "undefined") return bytes;
  const info = await metadata(this);
  const fileName = name || info.name;
  const a = document.createElement("a");
  const url = URL.createObjectURL(new Blob([bytes], { type: info.type }));
  a.href = url;
  a.download = fileName;
  a.click();
  URL.revokeObjectURL(url);
  return bytes;
}
export async function download(el, name) {
  const bytes = await el.save();
  el.dispatchEvent(new CustomEvent("nitro-save", { detail: bytes, bubbles: !0 }));
  return el._downloadBytes(bytes, name);
}
