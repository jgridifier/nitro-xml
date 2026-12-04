// SPDX-License-Identifier: MIT
import type { NitroOpenOptions } from "../index.js";
export function makeRequest(
  opts?: Pick<NitroOpenOptions, "headers" | "fetch">,
): (url: string, init?: RequestInit) => Promise<Response>;
