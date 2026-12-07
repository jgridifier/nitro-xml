// SPDX-License-Identifier: MIT
// Extension API v1 types (docs/extension-api.md). Re-exported from `nitro-xml` and `nitro-xml/loader`.
import type { NitroCommandId, NitroEditEvent, ShellViewerElement } from "./index.js";

export type NitroFormat = "xlsx" | "docx" | "pptx";
/** Where a context menu was opened. xlsx: `cell`, `row`, `col`. pptx: `shape`, `slide`. docx: `text`. */
export type NitroContextArea = "cell" | "row" | "col" | "shape" | "slide" | "text";

/**
 * Coarse selection, read from state the viewer already holds (no engine round trip). Call `getSelection()` for the
 * full snapshot. xlsx fills `range` / `ranges` / `sheetIndex`, docx `caret` (px in the page) and `text` for a range,
 * pptx `shapeCount` and `text` for a text range.
 */
export interface NitroSelectionChangeDetail {
  format: NitroFormat;
  collapsed: boolean;
  text: string;
  range?: string | null;
  ranges?: string[];
  sheetIndex?: number;
  caret?: [number, number] | null;
  shapeCount?: number;
}

/** What every callback receives. */
export interface NitroExtensionContext {
  element: ShellViewerElement;
  format: NitroFormat;
  readonly: boolean;
  /** Current coarse selection; `null` before a document is open. */
  selection: NitroSelectionChangeDetail | null;
  /** Context items only: the menu being opened. */
  area?: NitroContextArea;
  /** Commands run through `executeCommand(id, args)`: the `args` it was given. */
  args?: unknown;
}

/** Returned by every `register*` call. `dispose()` removes the registration and its UI. */
export interface NitroRegistration {
  readonly id: string;
  dispose(): void;
}

export interface NitroMenuItemDef {
  /** Unique inside the command's menu. */
  id: string;
  label: string;
  enabled?(ctx: NitroExtensionContext): boolean;
  onClick(ctx: NitroExtensionContext): void | Promise<void>;
}

/** A ribbon button, or a button with a dropdown (give `menu` instead of `onClick`). */
export interface NitroCommandDef {
  /** Namespaced, lowercase: `acme.send-review`. A built-in namespace (`home.`, `insert.`, ...) is refused. */
  id: string;
  label: string;
  tooltip?: string;
  /** Inline SVG string, e.g. `<svg viewBox="0 0 24 24"><path d="M5 12h14"/></svg>`. Scripts, handlers and external references are stripped; anything that is not an `<svg>` throws. */
  icon?: string;
  /** Only `"home"` exists in the element's ribbon. Ignored by the toolbar of docx, pptx and embedded mode. */
  tab?: "home";
  /** xlsx Home tab: the group to join (matched case-insensitively) or create. Default `"Actions"`. */
  group?: string;
  /** `Mod+Alt+R`, `Mod+Shift+K`, `F9`: Mod, Alt, Shift, then a letter, digit or F1-F12. Must include Mod or Alt unless it is an F-key; built-in chords are refused. */
  shortcut?: string;
  /** Default `true`: the button is disabled while the element is read-only. */
  editing?: boolean;
  /** Limit to some formats. Default: all. */
  formats?: NitroFormat[];
  enabled?(ctx: NitroExtensionContext): boolean;
  pressed?(ctx: NitroExtensionContext): boolean;
  onClick?(ctx: NitroExtensionContext): void | Promise<void>;
  menu?: NitroMenuItemDef[];
}

export interface NitroContextItemDef {
  id: string;
  label: string;
  /** The row shows only while this returns true (evaluated each time the menu opens). */
  when?(ctx: NitroExtensionContext): boolean;
  enabled?(ctx: NitroExtensionContext): boolean;
  /** Limit to some menus. Default: every menu of the formats. */
  area?: NitroContextArea | NitroContextArea[];
  formats?: NitroFormat[];
  onClick(ctx: NitroExtensionContext): void | Promise<void>;
}

export interface NitroPaneDef {
  id: string;
  title: string;
  /** Fill `container`. May return a cleanup function, run when the pane closes. May be async; a throw rejects `openPane`. */
  render(container: HTMLElement, ctx: NitroExtensionContext): void | (() => void) | Promise<void | (() => void)>;
  /** CSS px, 200 to 640. Default 300. */
  width?: number;
  formats?: NitroFormat[];
  onClose?(ctx: NitroExtensionContext): void;
}

export interface NitroPaneRegistration extends NitroRegistration {
  open(): Promise<void>;
  close(): Promise<void>;
  toggle(): Promise<void>;
}

export interface NitroCommandConfig {
  /** Remove these built-in controls from the ribbon. They still run through `executeCommand`. */
  hide?: NitroCommandId[];
  /** Disable these built-ins in the ribbon, shortcuts, menus and `executeCommand`. */
  disable?: NitroCommandId[];
}

export interface NitroCommandResult {
  id: string;
  /** False when a `nitro-command` listener cancelled it or the engine refused. */
  ok: boolean;
}

export interface NitroCommandState {
  id: string;
  /** The command has a control on this element (false after `hide`, or for a command the format lacks). */
  available: boolean;
  enabled: boolean;
  pressed: boolean;
  /** Text of a value control (font name, size, number format); `null` for buttons. */
  value: string | null;
}

/** Stable codes of the errors the extension API rejects with (`NitroError.code`). */
export type NitroExtensionErrorCode =
  | "bad_extension" | "bad_icon" | "bad_tab" | "bad_argument" | "duplicate_id" | "shortcut_conflict"
  | "unknown_command" | "unknown_pane" | "unsupported" | "readonly" | "disabled" | "no_document"
  | "extension_callback";

export interface NitroCommandExecutedDetail {
  id: string;
  format: NitroFormat;
  /** True for a command registered with `registerCommand`. */
  custom: boolean;
  /** False when the engine refused the command or the host callback threw. */
  ok: boolean;
}
export interface NitroPaneDetail { id: string; open: boolean }

export type NitroSelectionChangeEvent = CustomEvent<NitroSelectionChangeDetail>;
export type NitroCommandExecutedEvent = CustomEvent<NitroCommandExecutedDetail>;
export type NitroPaneEvent = CustomEvent<NitroPaneDetail>;
/** Cancelable. `preventDefault()` stops the command (ribbon, shortcut and `executeCommand` alike). */
export type NitroCommandEvent = CustomEvent<{ id: string; format: NitroFormat }>;

/**
 * Every host-visible event of the viewer elements, by DOM name. All bubble and are composed.
 * Short names used in the docs: `ready` = nitro-ready, `contentchange` = nitro-edit, `selectionchange` =
 * nitro-selectionchange, `save` = nitro-save, `error` = nitro-error (and the element's bubbling `error`),
 * `commandexecuted` = nitro-commandexecuted.
 */
export interface NitroElementEventMap {
  "nitro-loadstart": CustomEvent<{ name: string; bytes: number }>;
  "nitro-progress": CustomEvent<{ phase: string; loaded: number; total: number }>;
  "nitro-ready": CustomEvent<Record<string, never>>;
  "nitro-load": CustomEvent<Record<string, never>>;
  "nitro-error": CustomEvent<{ code: string; message: string }>;
  "nitro-selectionchange": NitroSelectionChangeEvent;
  /** The content-change event: where an edit burst landed (never the content). */
  "nitro-edit": CustomEvent<NitroEditEvent>;
  "nitro-change": CustomEvent<{ dirty: boolean }>;
  "nitro-save": CustomEvent<Uint8Array>;
  "nitro-command": NitroCommandEvent;
  "nitro-commandexecuted": NitroCommandExecutedEvent;
  "nitro-pane": NitroPaneEvent;
}

/** The extension methods of `<nitro-xlsx>`, `<nitro-docx>` and `<nitro-pptx>`. */
export interface NitroExtensionApi {
  /** The extension API version this build implements (`1`). */
  readonly extensionApiVersion: 1;
  registerCommand(def: NitroCommandDef): Promise<NitroRegistration>;
  registerContextItem(def: NitroContextItemDef): Promise<NitroRegistration>;
  registerPane(def: NitroPaneDef): Promise<NitroPaneRegistration>;
  openPane(id: string): Promise<void>;
  closePane(id?: string): Promise<void>;
  /** Replaces the hidden and disabled sets. An unknown id rejects and changes nothing. */
  configureCommands(config: NitroCommandConfig): Promise<void>;
  /** Built-in ids take no `args` (the engine's command tables declare none); a custom command's `onClick` receives them as `ctx.args`. */
  executeCommand(id: NitroCommandId | (string & {}), args?: unknown): Promise<NitroCommandResult>;
  queryCommandState(id: NitroCommandId | (string & {})): Promise<NitroCommandState>;
}
