// SPDX-License-Identifier: MIT
import type { Component } from "svelte";
import type { NitroTheme, NitroSpellchecker, NitroSlideShowDetail, NitroEditEvent, NitroSelection, NitroContent, NitroContentOptions, NitroRange, NitroRangeOptions, NitroDefinedName, NitroGoTo, NitroGoToSpecial, NitroRevisions, NitroPosition, NitroPositionInput, NitroHighlight, NitroHighlightClickDetail, NitroHighlightsResult, NitroComment, NitroComments, NitroCommentReply, NitroAddCommentOptions, NitroCommentChangeDetail, NitroCommandDef, NitroContextItemDef, NitroPaneDef, NitroCommandId, NitroCommandResult, NitroCommandState, NitroSelectionChangeDetail, NitroCommandExecutedDetail, NitroPaneDetail } from "nitro-xml/loader";

export type NitroViewerMode = "embedded" | "full" | "view";
export type NitroViewerError = Error & { code?: string; limit?: number; actual?: number; part?: string };

export type NitroViewerProps = {
  /** File bytes, Blob, File, or URL string. */
  file: ArrayBuffer | Uint8Array | Blob | File | string | null | undefined;
  /** Hint name when `file` is bytes (used for format detection). Also the `file-name` attribute shown in `mode="view"`. */
  fileName?: string;
  /** Toggles `readonly` live without reopening. Default `false`. */
  editable?: boolean;
  /** Preset name or `--nx-*` token map; forwarded to the element's `theme`. */
  theme?: NitroTheme;
  /** `mode="view"` only: the overflow menu actions. Arrays are joined with `,` for the `view-actions` attribute. */
  viewActions?: string[] | string;
  /** Word editor squiggles; `false` disables them and never loads the dictionary. Default `true`. */
  spellcheck?: boolean;
  /** Host `check(words, lang)` replacing the built-in en-US dictionary. */
  spellchecker?: NitroSpellchecker;
  /** Excel sheets: `"hide"` paints no gridlines, `"show"` forces them on; unset follows each sheet's View setting. View-only (never saved); toggles live. */
  gridlines?: "show" | "hide";
  /** Excel sheets: `"hide"` paints no row/column headings, `"show"` forces them on; unset follows each sheet's View setting. View-only (never saved); toggles live. */
  headings?: "show" | "hide";
  /** `"browser"` keeps the browser's own right-click menu: none of Nitro's right-click or Shift+F10 menus open. Default `"app"`. Toggles live. */
  contextMenu?: "app" | "browser";
  /** `mode="full"` only: `"plain"` keeps the element's small built-in toolbar in place of the Office ribbon, for a host that draws its own. Default `"office"`. Toggles live. */
  toolbar?: "office" | "plain";
  /** Extension API: custom ribbon buttons and dropdowns (docs/extension-api.md). Diffed by `id`; a change to a closure alone re-registers nothing. Registration errors reach `onError`. */
  commands?: NitroCommandDef[];
  /** Extension API: right-click rows, shown while `when(ctx)` holds. */
  contextItems?: NitroContextItemDef[];
  /** Extension API: side panes with the Comments pane chrome. */
  panes?: NitroPaneDef[];
  /** Id of the extension pane to show; `null` closes it. */
  activePane?: string | null;
  /** Built-in commands to remove from the ribbon (they still run through `executeCommand`). */
  hideCommands?: NitroCommandId[];
  /** Built-in commands to disable in the ribbon, shortcuts and `executeCommand`. */
  disableCommands?: NitroCommandId[];
  mode?: NitroViewerMode;
  /** The selection settled on something new (`nitro-selectionchange`); coarse. Call `getSelection()` for the full snapshot. */
  onSelectionChange?: (detail: NitroSelectionChangeDetail) => void;
  /** A built-in or custom command finished (`nitro-commandexecuted`): `{ id, format, custom, ok }`. */
  onCommandExecuted?: (detail: NitroCommandExecutedDetail) => void;
  /** An extension pane opened or closed, including by its close button (`nitro-pane`). */
  onPaneChange?: (detail: NitroPaneDetail) => void;
  onReady?: (el: HTMLElement) => void;
  /** Load progress (`nitro-progress`), at most once per animation frame. */
  onProgress?: (detail: { phase: "download" | "init" | "parse" | "fonts" | "layout"; loaded: number; total: number }) => void;
  /** Everything is loaded (`nitro-load`); `onReady` fires earlier, on first paint. */
  onLoad?: (el: HTMLElement) => void;
  onChange?: (bytes: Uint8Array) => void;
  onEdit?: (edit: NitroEditEvent) => void;
  onError?: (error: NitroViewerError) => void;
  onDirtyChange?: (dirty: boolean) => void;
  /** Slide show started or ended (`nitro-slideshow`, pptx only). */
  /** Every command dispatch (`nitro-command`: ribbon, shortcut, `execCommand`). Receives the event itself; cancelable with `preventDefault()`. */
  onCommand?: (e: CustomEvent<{ id: string; format: string }>) => void;
  /** A painted host highlight was clicked (`nitro-highlight-click`, `{ id, range }`). */
  onHighlightClick?: (detail: NitroHighlightClickDetail) => void;
  onSlideShow?: (detail: NitroSlideShowDetail) => void;
  /** A comment was added, replied to, edited, resolved, reopened or deleted (`nitro-comment-change`, docx only). */
  onCommentChange?: (detail: NitroCommentChangeDetail) => void;
  /** `mode="view"` only: "Open in editor" was chosen (`nitro-request-edit`). The viewer does nothing else. */
  onRequestEdit?: (el: HTMLElement) => void;
  onHyperlink?: (link: { href: string; text: string }) => void;
  onSpellAdd?: (add: { word: string; words: string[] }) => void;
  onModeChange?: (mode: { readonly: boolean }) => void;
  class?: string;
  style?: string;
};

/** Members available through `bind:this`. */
export type NitroViewerHandle = {
  readonly element: import("nitro-xml/loader").NitroViewerElement | null;
  save: () => Promise<Uint8Array>;
  applyEdit: (spec: string | object) => Promise<string>;
  getSelection: () => Promise<NitroSelection | null>;
  /** Document as `schema: 1` data, with unsaved edits; read-only. Rejects `no_document`. */
  getContent: (opts?: NitroContentOptions) => Promise<NitroContent>;
  /** xlsx only: values, formulas and number formats of a range; rejects `bad_range`, `unsupported` on docx/pptx. */
  getRange: (address: string, opts?: NitroRangeOptions) => Promise<NitroRange>;
  /** xlsx only: the visible defined names the Name Box and Go To list. Rejects `no_document`. */
  getNames: () => Promise<NitroDefinedName[]>;
  /** xlsx only: go to a name, A1 reference, range or `Sheet!ref`. Rejects `reference_invalid`, `bad_argument`, `no_document`. */
  goTo: (target: string) => Promise<NitroGoTo>;
  /** xlsx only: the references Go To lists above the names (last four, most recent first, session only). Rejects `no_document`. */
  recentGoTo: () => Promise<string[]>;
  /** xlsx only: Go To Special; resolves to the selected ranges as A1 strings. Rejects `no_cells`, `too_many_areas`, `bad_argument`, `no_document`. */
  goToSpecial: (spec: NitroGoToSpecial) => Promise<string[]>;
  /** docx only: comment threads in document order. Rejects `no_document`, or `unsupported_format` on xlsx/pptx. */
  getComments: () => Promise<NitroComments>;
  /** docx only, editable: add a comment on `range` or the selection. Rejects `read_only`, `bad_argument`, `comment_bad_range`, `no_document`. */
  addComment: (opts: NitroAddCommentOptions) => Promise<NitroComment>;
  /** docx only, editable: reply in the thread holding `id`. Rejects `comment_not_found`, `bad_argument`, `read_only`. */
  replyComment: (id: string, text: string) => Promise<NitroCommentReply>;
  /** docx only, editable: resolve (default) or reopen a thread. Rejects `comment_not_found`, `read_only`. */
  resolveComment: (id: string, done?: boolean) => Promise<NitroComment>;
  /** docx only, editable: delete a comment, its replies and anchors. Rejects `comment_not_found`, `read_only`. */
  deleteComment: (id: string) => Promise<void>;
  /** docx only (#628): tracked changes as `schema: 1` data, in document order; works read-only. Rejects `no_document`, `unsupported`. */
  getRevisions: () => Promise<NitroRevisions>;
  /** docx only: accept one change by its `getRevisions()` id, one undo step. Rejects `read_only`, `revision_not_found`, `revision_unresolvable`, `bad_argument`. */
  acceptRevision: (id: string) => Promise<void>;
  /** docx only: reject one change by id, one undo step; same rejections as `acceptRevision`. */
  rejectRevision: (id: string) => Promise<void>;
  /** docx only: accept every change, one undo step. Rejects `no_revisions` when there is none. */
  acceptAll: () => Promise<void>;
  /** docx only: reject every change, one undo step. Rejects `no_revisions` when there is none. */
  rejectAll: () => Promise<void>;
  getPosition: () => NitroPosition;
  setPosition: (pos: NitroPositionInput) => Promise<void>;
  reload: (
    bytes: ArrayBuffer | Uint8Array,
    opts?: { keepPosition?: boolean; name?: string },
  ) => Promise<void>;
  /** True when the document has unsaved edits; false before load or in read-only mode. */
  isDirty: () => boolean;
  /** Run a built-in or registered command. Built-ins take no `args`. Rejects `unknown_command`, `readonly`, `disabled`, `bad_argument`, `no_document`. */
  executeCommand: (id: NitroCommandId | (string & {}), args?: unknown) => Promise<NitroCommandResult>;
  /** `{ id, available, enabled, pressed, value }` from the live ribbon. */
  queryCommandState: (id: NitroCommandId | (string & {})) => Promise<NitroCommandState>;
  /** Open a registered extension pane. Rejects `unknown_pane`. */
  openPane: (id: string) => Promise<void>;
  /** Close the open extension pane. */
  closePane: (id?: string) => Promise<void>;
  /** pptx only; rejects with `code: "unsupported_format"` on other formats. */
  startSlideShow: (opts?: { from?: number }) => Promise<void>;
  /** pptx only; rejects with `code: "unsupported_format"` on other formats. */
  endSlideShow: () => Promise<void>;
  /** Host highlights (xlsx). Reject with `NITRO_NOT_READY` before the element is ready. */
  setHighlights: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
  addHighlights: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
  removeHighlight: (id: string) => Promise<boolean>;
  clearHighlights: () => Promise<void>;
  getHighlights: () => NitroHighlight[];
  revealHighlight: (id: string) => Promise<boolean>;
};

declare const NitroViewer: Component<NitroViewerProps, NitroViewerHandle>;
export default NitroViewer;
