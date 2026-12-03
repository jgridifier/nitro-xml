# @nitro-xml/node

Server-side Nitro XML. Opens an xlsx from a filesystem path (local disk or an EFS mount) through
the Rust/WASM core with positional reads: the central directory and the parts a read needs are
fetched by offset, so a large workbook is never read whole. No DOM, no napi.

```js
import { open } from "@nitro-xml/node";
const doc = await open("/mnt/efs/book.xlsx");
doc.sheets();                 // [{ name, visible }]
doc.readRange(0, "A1:J20");   // rows of values
await doc.dispose();          // closes the file handle
```

Failures throw `NitroError` with a stable `code` (`source_read`, `zip_eocd_missing`, `sheet_not_found`, ...).
A custom `RangeSourceLike { size(), read(offset, length) }` may be passed instead of a path; `read` must
be synchronous. Build the WASM with `bash scripts/build-wasm.sh --node`.
