// SPDX-License-Identifier: MIT
import type { NitroTheme } from "../index.js";

/** Apply a theme to a host element or the Office frame root; a falsy theme clears it. Returns the applied token map. */
export function applyTheme(el: HTMLElement, theme: NitroTheme | null | undefined): Record<string, string>;
