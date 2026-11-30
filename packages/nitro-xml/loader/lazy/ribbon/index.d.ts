// SPDX-License-Identifier: MIT
import type { NitroDocxElement, NitroPptxElement, NitroXlsxElement } from "../../index.js";

export type RibbonFormat = "xlsx" | "docx" | "pptx";

export type MountOfficeOptions = {
  /** Receives the ribbon frame; its children are replaced. */
  container: HTMLElement;
  /** The `<nitro-*>` element the frame wraps. */
  el: NitroXlsxElement | NitroDocxElement | NitroPptxElement;
  format: RibbonFormat;
  mode: "full" | "embedded";
  /** Wire the editing controls (the element is opened with `readonly="false"`). */
  edit?: boolean;
  /** Show the ribbon (default true); false keeps only the title bar and panes. */
  chrome?: boolean;
  theme?: "office" | "quiet" | "dark" | Record<string, string>;
  links?: [string, string][];
  onFile: (file: File) => void;
  /** Omit to hide the Full/Embedded switch. */
  onMode?: (mode: string) => void;
  /** Omit to hide the "Open sample" entries. */
  onSample?: () => void;
  /** Omit to hide File > Close. */
  onClose?: () => void;
};

export type RibbonUi = {
  root: HTMLElement;
  el: HTMLElement;
  readonly dirty: boolean;
  doc(name: string, status?: string): void;
  opened(bytes: ArrayBuffer | Uint8Array, name: string): void;
  snapshot(): Promise<Uint8Array | null>;
  markDirty(): void;
  loading(text?: string): void;
  empty(): void;
  error(message: string): void;
  ready(): void;
  destroy(): void;
};

export function mountOffice(o: MountOfficeOptions): RibbonUi;
