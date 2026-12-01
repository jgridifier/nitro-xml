import type { Readable } from "node:stream";

export interface ConvertOptions {
  /** Target format. Only `"csv"` (xlsx sheet, RFC 4180, CRLF line ends, raw values). */
  to: "csv";
  /** Zero-based sheet index or exact sheet name. Default `0`. */
  sheet?: number | string;
}

/** Error shape on the stream: `code` is one of `invalid_workbook`, `sheet_not_found`,
 * `not_a_worksheet`, `invalid_sheet_xml`, `invalid_argument`, `unsupported_format`, size-limit codes. */
export interface ConvertError extends Error {
  code: string;
}

/** Convert one sheet to CSV. The source is bytes or a file path (read whole until #740). */
export function convert(
  source: Uint8Array | ArrayBuffer | string | { path: string },
  options: ConvertOptions,
): Readable;
