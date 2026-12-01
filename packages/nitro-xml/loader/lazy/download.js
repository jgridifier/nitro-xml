// SPDX-License-Identifier: MIT
const MIME = {
  docx: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  docm: "application/vnd.ms-word.document.macroEnabled.12",
  dotx: "application/vnd.openxmlformats-officedocument.wordprocessingml.template",
  dotm: "application/vnd.ms-word.template.macroEnabled.12",
  xlsx: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  xlsm: "application/vnd.ms-excel.sheet.macroEnabled.12",
  xltx: "application/vnd.openxmlformats-officedocument.spreadsheetml.template",
  xltm: "application/vnd.ms-excel.template.macroEnabled.12",
  pptx: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  pptm: "application/vnd.ms-powerpoint.presentation.macroEnabled.12",
  potx: "application/vnd.openxmlformats-officedocument.presentationml.template",
  potm: "application/vnd.ms-powerpoint.template.macroEnabled.12",
};
const BASE = ["docx", "xlsx", "pptx"];
const extOf = (n) => (/\.([a-z0-9]+)$/i.exec(n || "") || [])[1]?.toLowerCase() || "";
// Name offered by Save: explicit name, the opened file's name, the src basename, else document.<ext> for this element type.
export function downloadName(el, name) {
  const src = (el.getAttribute("src") || "").split(/[?#]/)[0].split("/").pop();
  const given = name || el._fn || src;
  if (given) return given;
  const ext = BASE.find((e) => el._ok("document." + e)) || "xlsx";
  return "document." + ext;
}
export function downloadBytes(bytes, name) {
  if (typeof document === "undefined") return bytes;
  const fileName = downloadName(this, name);
  const a = document.createElement("a");
  const url = URL.createObjectURL(new Blob([bytes], { type: MIME[extOf(fileName)] || "application/octet-stream" }));
  a.href = url;
  a.download = fileName;
  a.click();
  URL.revokeObjectURL(url);
  return bytes;
}
