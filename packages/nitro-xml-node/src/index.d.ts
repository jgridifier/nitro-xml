// SPDX-License-Identifier: MIT
import type { IncomingMessage, ServerResponse } from "node:http";

export interface RangeHandlerOptions {
  /** Directory whose files are served. Resolved (symlinks included) once per request. */
  root: string;
  /**
   * Awaited before any filesystem access. `path` is the decoded, normalised,
   * root-relative POSIX path. A rejection (or a thrown error) maps to 403 with an empty body.
   */
  authorize?: (req: IncomingMessage, path: string) => void | Promise<void>;
  /** `true` allows any origin; a string pins one origin. Omit to send no CORS headers. */
  cors?: boolean | string;
}

export type RangeHandler = (req: IncomingMessage, res: ServerResponse) => Promise<void>;

export function createRangeHandler(options: RangeHandlerOptions): RangeHandler;
