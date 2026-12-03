// SPDX-License-Identifier: MIT

/** Error carrying a stable machine `code` (e.g. `source_read`, `zip_eocd_missing`, `sheet_not_found`). */
export class NitroError extends Error {
  readonly code: string;
  constructor(code: string, message: string);
}

/** Anything that serves bytes at an offset (a custom positional source). */
export interface RangeSourceLike {
  /** Total length in bytes. */
  size(): number | Promise<number>;
  /** Exactly `length` bytes starting at `offset`. */
  read(offset: number, length: number): Uint8Array | Promise<Uint8Array>;
  /** Called by `dispose()` and when `open` fails. */
  close?(): void | Promise<void>;
}

export interface OpenOptions {
  /** Format of the document; inferred from the path extension when omitted. Only `xlsx` is supported. */
  format?: "xlsx";
}

export interface SheetInfo {
  name: string;
  visible: boolean;
}

/** Cell value: whole and fractional numbers are numbers, empty cells are `null`. */
export type CellValue = string | number | boolean | null;

export interface NodeDocument {
  /** Total bytes fetched from the source so far (a whole-file read would equal its size). */
  readonly bytesRead: number;
  /** Sheets in workbook order. */
  sheets(): SheetInfo[];
  /** Values of an A1 range (`A1:J20` or `B2`) from a sheet name or zero-based index, as rows. */
  readRange(sheet: string | number, range: string): CellValue[][];
  /** Frees the WASM reader and closes the file handle. Idempotent. */
  dispose(): Promise<void>;
}

export function open(
  source: string | { path: string } | RangeSourceLike,
  opts?: OpenOptions,
): Promise<NodeDocument>;
