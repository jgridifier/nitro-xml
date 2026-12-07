// SPDX-License-Identifier: MIT
import type { NitroCommandDef, NitroContextItemDef, NitroPaneDef } from "../extension.js";

/** The declarative extension state a wrapper hands over on every change. */
export interface NitroExtensionSpec {
  commands?: NitroCommandDef[];
  contextItems?: NitroContextItemDef[];
  panes?: NitroPaneDef[];
  /** Built-in ids to remove from the ribbon. */
  hide?: string[];
  /** Built-in ids to disable. */
  disable?: string[];
  /** Id of the pane to show; `null` closes it, `undefined` leaves it alone. */
  openPane?: string | null;
}

export interface NitroExtensionSync {
  update(spec: NitroExtensionSpec): void;
  dispose(): void;
}

/** Wrapper plumbing: diffs the spec by id, keeps handlers fresh, reports failures to `onError`. */
export function createExtensionSync(el: HTMLElement, onError: (e: Error) => void): NitroExtensionSync;

/** `createExtensionSync` once per element, then `update(spec)`; the sync is released with the element. */
export function syncExtension(el: HTMLElement, spec: NitroExtensionSpec, onError: (e: Error) => void): void;
