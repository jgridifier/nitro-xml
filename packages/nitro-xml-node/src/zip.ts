// SPDX-License-Identifier: MIT

/** Names of the entries in the ZIP central directory. Throws on a malformed archive. */
export function zipEntries(b: Uint8Array): Set<string> {
  const v = new DataView(b.buffer, b.byteOffset, b.byteLength);
  let eocd = -1;
  for (let i = b.length - 22; i >= Math.max(0, b.length - 22 - 65535); i--) {
    if (v.getUint32(i, true) === 0x06054b50) { eocd = i; break; }
  }
  if (eocd < 0) throw new Error("not a ZIP archive (no end-of-central-directory record)");
  const count = v.getUint16(eocd + 10, true);
  let p = v.getUint32(eocd + 16, true);
  const names = new Set<string>();
  const dec = new TextDecoder();
  for (let n = 0; n < count; n++) {
    if (p + 46 > b.length || v.getUint32(p, true) !== 0x02014b50) throw new Error("corrupt ZIP central directory");
    const nl = v.getUint16(p + 28, true), xl = v.getUint16(p + 30, true), cl = v.getUint16(p + 32, true);
    if (p + 46 + nl > b.length) throw new Error("corrupt ZIP central directory");
    names.add(dec.decode(b.subarray(p + 46, p + 46 + nl)));
    p += 46 + nl + xl + cl;
  }
  return names;
}
