// SPDX-License-Identifier: MIT
import type { NitroEditCommand, NitroEditEvent, NitroSlideShowDetail, NitroComment, NitroComments, NitroCommentReply, NitroAddCommentOptions, NitroCommentChangeDetail, NitroCommandDef, NitroContextItemDef, NitroPaneDef, NitroCommandId, NitroCommandResult, NitroCommandState, NitroSelectionChangeDetail, NitroCommandExecutedDetail, NitroPaneDetail } from "nitro-xml/loader";
import {
  useEffect,
  useRef,
  forwardRef,
  useImperativeHandle,
  type ReactElement,
} from "react";

import type {
  NitroHighlight,
  NitroHighlightClickDetail,
  NitroHighlightDrop,
  NitroHighlightsResult,
} from "nitro-xml/loader";

export type {
  NitroHighlight,
  NitroHighlightClickDetail,
  NitroHighlightDrop,
  NitroHighlightsResult,
};

type NitroViewerError = Error & { code?: string; limit?: number; actual?: number; part?: string };

export type {
  NitroCommandDef,
  NitroContextItemDef,
  NitroPaneDef,
  NitroCommandResult,
  NitroCommandState,
  NitroSelectionChangeDetail,
  NitroCommandExecutedDetail,
  NitroPaneDetail,
};

export type NitroViewerMode = "embedded" | "full" | "view";

export type NitroRibbonAddEntry = {
  id: string;
  label: string;
  icon?: string;
  tab?: string;
  group?: string;
  editing?: boolean;
};

export type NitroRibbonConfig = {
  hide?: string[];
  add?: NitroRibbonAddEntry[];
};

export type NitroViewerProps = {
  /** File bytes, Blob, File, or URL string. */
  file: ArrayBuffer | Uint8Array | Blob | File | string | null | undefined;
  /** Hint name when `file` is bytes (used for format detection). Also the `file-name` attribute shown in `mode="view"`. */
  fileName?: string;
  /** When true, sets `readonly="false"` on the custom element. Toggles live. */
  editable?: boolean;
  /** Preset name or `--nx-*` token map; forwarded to the element's `theme`. */
  theme?: NitroTheme;
  /** `mode="view"` only: the overflow menu actions. Arrays are joined with `,` for the `view-actions` attribute. */
  viewActions?: string[] | string;
  mode?: NitroViewerMode;
  /**
   * Ribbon configuration (#590). `hide` removes built-in commands; `add` injects
   * host buttons that fire `nitro-command`. Applied after every load.
   */
  ribbon?: NitroRibbonConfig | null;
  /** Extension API: custom ribbon buttons and dropdowns (docs/extension-api.md). Diffed by `id`: a render that changes only a closure re-registers nothing. Registration errors reach `onError`. */
  commands?: NitroCommandDef[];
  /** Extension API: right-click rows, shown while `when(ctx)` holds. */
  contextItems?: NitroContextItemDef[];
  /** Extension API: side panes with the Comments pane chrome. */
  panes?: NitroPaneDef[];
  /** Id of the extension pane to show; `null` closes it. A pane the user closes stays closed until this changes (see `onPaneChange`). */
  activePane?: string | null;
  /** Built-in commands to remove from the ribbon (they still run through `executeCommand`). */
  hideCommands?: NitroCommandId[];
  /** Built-in commands to disable in the ribbon, shortcuts and `executeCommand`. */
  disableCommands?: NitroCommandId[];
  /** URL `file` only: headers for every request (or a per-request function). Changing it does not reopen. */
  headers?: HeadersInit | ((url: string) => HeadersInit | Promise<HeadersInit>);
  /** URL `file` only: replaces `fetch` for every request. A throwing hook rejects with `code: "request_hook_failed"` and `cause`. */
  fetch?: (url: string, init: RequestInit) => Promise<Response>;
  /** Spelling squiggles in the Word editor. `false` turns them off and never loads the dictionary. Default on. */
  spellcheck?: boolean;
  /** Excel sheets: `"hide"` paints no gridlines, `"show"` forces them on; unset follows each sheet's View setting. View-only (never saved); toggles live. */
  gridlines?: "show" | "hide";
  /** Excel sheets: `"hide"` paints no row/column headings, `"show"` forces them on; unset follows each sheet's View setting. View-only (never saved); toggles live. */
  headings?: "show" | "hide";
  /** `"browser"` keeps the browser's own right-click menu: none of Nitro's right-click or Shift+F10 menus open. Default `"app"`. Toggles live. */
  contextMenu?: "app" | "browser";
  /** `mode="full"` only: `"plain"` keeps the element's small built-in toolbar in place of the Office ribbon, for a host that draws its own. Default `"office"`. Toggles live. */
  toolbar?: "office" | "plain";
  /** Host checker (replaces the built-in en-US dictionary): `check(words, lang)` returns the misspelled words. */
  spellchecker?: NitroSpellchecker;
  /** Fired after open + first paint attempt with the host element. */
  onReady?: (el: HTMLElement) => void;
  /** Load progress (`nitro-progress`), at most once per animation frame. */
  onProgress?: (detail: { phase: "download" | "init" | "parse" | "fonts" | "layout"; loaded: number; total: number }) => void;
  /** Everything is loaded (`nitro-load`); `onReady` fires earlier, once the first page/sheet/slide is painted. */
  onLoad?: (el: HTMLElement) => void;
  /** Fired with the saved bytes when the user saves (Save, Ctrl+S). `save()` and `saveAs()` answer their caller instead. */
  onChange?: (bytes: Uint8Array) => void;
  /** Fired when a painted host highlight is clicked (`{ id, range }`, `nitro-highlight-click`). */
  onHighlightClick?: (detail: NitroHighlightClickDetail) => void;
  /** Debounced `nitro-edit`: what changed (sheet+range, paragraph range or slide+shape). */
  onEdit?: (edit: NitroEditEvent) => void;
  /** Open, paint, and save failures, including typed security limits. */
  onError?: (error: Error & { code?: string; limit?: number; actual?: number; part?: string }) => void;
  /**
   * Fired for every command dispatch (ribbon click, shortcut, `execCommand`). Cancelable.
   * `detail: { id: string, format: string }`. Call `e.preventDefault()` to stop built-ins.
   */
  onCommand?: (e: CustomEvent<{ id: string; format: string }>) => void;
  /** The selection settled on something new (`nitro-selectionchange`); coarse. Call `getSelection()` for the full snapshot. */
  onSelectionChange?: (detail: NitroSelectionChangeDetail) => void;
  /** A built-in or custom command finished (`nitro-commandexecuted`): `{ id, format, custom, ok }`. */
  onCommandExecuted?: (detail: NitroCommandExecutedDetail) => void;
  /** An extension pane opened or closed, including by its close button (`nitro-pane`). */
  onPaneChange?: (detail: NitroPaneDetail) => void;
  /** Fires only when the document's dirty state flips (`nitro-change`). */
  onDirtyChange?: (dirty: boolean) => void;
  /** Host-controlled link click (`nitro-hyperlink`). */
  onHyperlink?: (link: { href: string; text: string }) => void;
  /** User chose Add to Dictionary (`nitro-spell-add`); persist the word host-side. */
  onSpellAdd?: (add: { word: string; words: string[] }) => void;
  /** After a live readonly transition finishes (`nitro-mode`). */
  onModeChange?: (mode: { readonly: boolean }) => void;
  /** Slide show started or ended (`nitro-slideshow`, pptx only). */
  onSlideShow?: (detail: NitroSlideShowDetail) => void;
  /** A comment was added, replied to, edited, resolved, reopened or deleted (`nitro-comment-change`, docx only). */
  onCommentChange?: (detail: NitroCommentChangeDetail) => void;
  /** `mode="view"` only: "Open in editor" was chosen (`nitro-request-edit`). The viewer does nothing else. */
  onRequestEdit?: (el: HTMLElement) => void;
  className?: string;
  style?: React.CSSProperties;
};

export type NitroViewerHandle = {
  /** Underlying `<nitro-xlsx|docx|pptx>` element, or null. */
  element: import("nitro-xml/loader").NitroViewerElement | null;
  save: () => Promise<Uint8Array>;
  saveAs: () => Promise<import("nitro-xml/loader").NitroSaveResult>;
  applyEdit: (spec: NitroEditCommand | string | object) => Promise<string>;
  setHighlights: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
  addHighlights: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
  removeHighlight: (id: string) => Promise<boolean>;
  clearHighlights: () => Promise<void>;
  getHighlights: () => NitroHighlight[];
  revealHighlight: (id: string) => Promise<boolean>;
  getSelection: () => Promise<NitroSelection | null>;
  /** The document as `schema: 1` JSON (#630); includes unsaved edits, read-only. Rejects with NitroError `no_document`. */
  getContent: (opts?: import("nitro-xml/loader").NitroContentOptions) => Promise<NitroContent>;
  /** xlsx only: values, formulas and number formats of any range (#630). Rejects `bad_range`, or `unsupported` on docx/pptx. */
  getRange: (
    address: string,
    opts?: import("nitro-xml/loader").NitroRangeOptions,
  ) => Promise<NitroRange>;
  /** xlsx only: the visible defined names the Name Box and Go To list. Rejects `no_document`. */
  getNames: () => Promise<import("nitro-xml/loader").NitroDefinedName[]>;
  /** xlsx only: go to a name, A1 reference, range or `Sheet!ref`. Rejects `reference_invalid`, `bad_argument`, `no_document`. */
  goTo: (target: string) => Promise<import("nitro-xml/loader").NitroGoTo>;
  /** xlsx only: the references Go To lists above the names (last four, most recent first, session only). Rejects `no_document`. */
  recentGoTo: () => Promise<string[]>;
  /** xlsx only: Go To Special; resolves to the selected ranges as A1 strings. Rejects `no_cells`, `too_many_areas`, `bad_argument`, `no_document`. */
  goToSpecial: (spec: import("nitro-xml/loader").NitroGoToSpecial) => Promise<string[]>;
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
  /** docx only: tracked changes as `schema: 1` JSON in document order (#628); works read-only. Rejects `no_document`, or `unsupported` on xlsx/pptx. */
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
  /** Run a built-in or registered command. Built-ins take no `args`. Rejects `unknown_command`, `readonly`, `disabled`, `bad_argument`, `no_document`. */
  executeCommand: (id: NitroCommandId | (string & {}), args?: unknown) => Promise<NitroCommandResult>;
  /** `{ id, available, enabled, pressed, value }` from the live ribbon. */
  queryCommandState: (id: NitroCommandId | (string & {})) => Promise<NitroCommandState>;
  /** Open a registered extension pane. Rejects `unknown_pane`. */
  openPane: (id: string) => Promise<void>;
  /** Close the open extension pane. */
  closePane: (id?: string) => Promise<void>;
  /** True when the document has unsaved edits; false before load or in read-only mode. */
  isDirty: () => boolean;
  /** Present the deck full-screen (pptx only). Rejects with `code: "unsupported_format"` on other formats. */
  startSlideShow: (opts?: { from?: number }) => Promise<void>;
  /** End the running slide show (pptx only). Rejects with `code: "unsupported_format"` on other formats. */
  endSlideShow: () => Promise<void>;
};

type NitroEl = HTMLElement & {
  save?: () => Promise<Uint8Array>;
  saveAs?: () => Promise<import("nitro-xml/loader").NitroSaveResult>;
  getSelection?: () => Promise<NitroSelection | null>;
  getContent?: NitroViewerHandle["getContent"];
  getRange?: NitroViewerHandle["getRange"];
  getNames?: NitroViewerHandle["getNames"];
  goTo?: NitroViewerHandle["goTo"];
  recentGoTo?: NitroViewerHandle["recentGoTo"];
  goToSpecial?: NitroViewerHandle["goToSpecial"];
  getComments?: NitroViewerHandle["getComments"];
  addComment?: NitroViewerHandle["addComment"];
  replyComment?: NitroViewerHandle["replyComment"];
  resolveComment?: NitroViewerHandle["resolveComment"];
  deleteComment?: NitroViewerHandle["deleteComment"];
  getRevisions?: NitroViewerHandle["getRevisions"];
  acceptRevision?: NitroViewerHandle["acceptRevision"];
  rejectRevision?: NitroViewerHandle["rejectRevision"];
  acceptAll?: NitroViewerHandle["acceptAll"];
  rejectAll?: NitroViewerHandle["rejectAll"];
  getPosition?: () => NitroPosition;
  setPosition?: (pos: NitroPositionInput) => Promise<void>;
  reload?: (bytes: ArrayBuffer | Uint8Array, opts?: { keepPosition?: boolean; name?: string }) => Promise<void>;
  setHighlights?: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
  addHighlights?: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
  removeHighlight?: (id: string) => Promise<boolean>;
  clearHighlights?: () => Promise<void>;
  getHighlights?: () => NitroHighlight[];
  revealHighlight?: (id: string) => Promise<boolean>;
  executeCommand?: NitroViewerHandle["executeCommand"];
  queryCommandState?: NitroViewerHandle["queryCommandState"];
  openPane?: NitroViewerHandle["openPane"];
  closePane?: NitroViewerHandle["closePane"];
  theme?: NitroTheme | null;
  readonly?: boolean;
  spellchecker?: NitroSpellchecker;
  startSlideShow?: (opts?: { from?: number }) => Promise<void>;
  endSlideShow?: () => Promise<void>;
};

function notReady(): NitroViewerError {
  return Object.assign(new Error("NitroViewer: not ready"), { code: "NITRO_NOT_READY" });
}

// Only `<nitro-pptx>` has slide show methods; other formats reject rather than no-op.
function notPptx(method: string): NitroViewerError {
  return Object.assign(new Error(`NitroViewer: ${method} needs a .pptx presentation`), {
    code: "unsupported_format",
  });
}

type LoaderMod = typeof import("nitro-xml/loader");
export type NitroTheme = import("nitro-xml/loader").NitroTheme;
export type NitroSpellchecker = import("nitro-xml/loader").NitroSpellchecker;
export type NitroSelection = import("nitro-xml/loader").NitroSelection;
export type NitroContent = import("nitro-xml/loader").NitroContent;
export type NitroRange = import("nitro-xml/loader").NitroRange;
export type NitroRevisions = import("nitro-xml/loader").NitroRevisions;
export type NitroPosition = import("nitro-xml/loader").NitroPosition;
export type NitroPositionInput = import("nitro-xml/loader").NitroPositionInput;

// `view-actions` is a comma list; an array from the caller is joined with `,`.
function viewActionsAttr(actions: string[] | string): string {
  return typeof actions === "string" ? actions : actions.join(",");
}

function extOf(name: string): string {
  const i = name.lastIndexOf(".");
  return i >= 0 ? name.slice(i + 1).toLowerCase() : "";
}

function tagForName(name: string): "nitro-xlsx" | "nitro-docx" | "nitro-pptx" | null {
  const e = extOf(name);
  if (["xlsx", "xlsm", "xltx", "xltm"].includes(e)) return "nitro-xlsx";
  if (["docx", "docm", "dotx", "dotm"].includes(e)) return "nitro-docx";
  if (["pptx", "pptm", "potx", "potm"].includes(e)) return "nitro-pptx";
  return null;
}

async function bytesFromFile(
  file: NonNullable<NitroViewerProps["file"]>,
  fileName: string | undefined,
  checkSize: (size: number) => void,
  request?: (url: string, init?: RequestInit) => Promise<Response>,
): Promise<{ bytes: ArrayBuffer; name: string }> {
  if (typeof file === "string") {
    const res = await (request ?? fetch)(file);
    if (!res.ok) throw new Error(`fetch failed: ${res.status}`);
    checkSize(Number(res.headers.get("content-length")));
    const name =
      fileName ||
      file.split("?")[0]?.split("#")[0]?.split("/").pop() ||
      "document.xlsx";
    return { bytes: await res.arrayBuffer(), name };
  }
  if (file instanceof Blob) {
    checkSize(file.size);
    const name =
      fileName || (file instanceof File ? file.name : "document.xlsx");
    return { bytes: await file.arrayBuffer(), name };
  }
  checkSize(file.byteLength);
  const name = fileName || "document.xlsx";
  if (file instanceof ArrayBuffer) return { bytes: file, name };
  const copy = new Uint8Array(file.byteLength);
  copy.set(file);
  return { bytes: copy.buffer, name };
}

/**
 * SSR-safe React host for Nitro XML custom elements.
 * Module evaluate does not touch `window` / `document`; custom elements and
 * WASM load only inside `useEffect` on the client.
 */
export const NitroViewer = forwardRef<NitroViewerHandle, NitroViewerProps>(
  function NitroViewer(
    {
      file,
      fileName,
      editable = false,
      theme,
      viewActions,
      mode = "embedded",
      ribbon,
      headers,
      fetch: fetchHook,
      spellcheck,
      spellchecker,
      gridlines,
      headings,
      contextMenu,
      toolbar,
      onReady,
      onProgress,
      onLoad,
      onChange,
      onEdit,
      onHighlightClick,
      onError,
      onCommand,
      commands,
      contextItems,
      panes,
      activePane,
      hideCommands,
      disableCommands,
      onSelectionChange,
      onCommandExecuted,
      onPaneChange,
      onDirtyChange,
      onHyperlink,
      onSpellAdd,
      onModeChange,
      onSlideShow,
      onCommentChange,
      onRequestEdit,
      className,
      style,
    },
    ref,
  ): ReactElement {
    const wrapRef = useRef<HTMLDivElement | null>(null);
    const elRef = useRef<HTMLElement | null>(null);
    const onReadyRef = useRef(onReady);
    const onProgressRef = useRef(onProgress);
    const onLoadRef = useRef(onLoad);
    const onChangeRef = useRef(onChange);
    const onEditRef = useRef(onEdit);
    const onHighlightClickRef = useRef(onHighlightClick);
    onHighlightClickRef.current = onHighlightClick;
    const onErrorRef = useRef(onError);
    const onCommandRef = useRef(onCommand);
    const hookRef = useRef({ headers, fetch: fetchHook });
    hookRef.current = { headers, fetch: fetchHook };
    onEditRef.current = onEdit;
    const onDirtyChangeRef = useRef(onDirtyChange);
    const onHyperlinkRef = useRef(onHyperlink);
    const onModeChangeRef = useRef(onModeChange);
    const onSlideShowRef = useRef(onSlideShow);
    const onCommentChangeRef = useRef(onCommentChange);
    const onRequestEditRef = useRef(onRequestEdit);
    const onSpellAddRef = useRef(onSpellAdd);
    const spellcheckRef = useRef(spellcheck);
    const spellcheckerRef = useRef(spellchecker);
    const gridlinesRef = useRef(gridlines);
    gridlinesRef.current = gridlines;
    const headingsRef = useRef(headings);
    headingsRef.current = headings;
    const contextMenuRef = useRef(contextMenu);
    contextMenuRef.current = contextMenu;
    const toolbarRef = useRef(toolbar);
    toolbarRef.current = toolbar;
    onSpellAddRef.current = onSpellAdd;
    spellcheckRef.current = spellcheck;
    spellcheckerRef.current = spellchecker;
    const editableRef = useRef(editable);
    const themeRef = useRef(theme);
    const viewActionsRef = useRef(viewActions);
    viewActionsRef.current = viewActions;
    onDirtyChangeRef.current = onDirtyChange;
    onHyperlinkRef.current = onHyperlink;
    onModeChangeRef.current = onModeChange;
    onSlideShowRef.current = onSlideShow;
    onCommentChangeRef.current = onCommentChange;
    onRequestEditRef.current = onRequestEdit;
    editableRef.current = editable;
    themeRef.current = theme;
    onReadyRef.current = onReady;
    onProgressRef.current = onProgress;
    onLoadRef.current = onLoad;
    onChangeRef.current = onChange;
    onErrorRef.current = onError;
    onCommandRef.current = onCommand;
    const onSelectionChangeRef = useRef(onSelectionChange);
    onSelectionChangeRef.current = onSelectionChange;
    const onCommandExecutedRef = useRef(onCommandExecuted);
    onCommandExecutedRef.current = onCommandExecuted;
    const onPaneChangeRef = useRef(onPaneChange);
    onPaneChangeRef.current = onPaneChange;
    // Extension API: `extRef` holds the newest lists; `syncRef` is the per-element registrar (lazy chunk).
    const extRef = useRef({ commands, contextItems, panes, openPane: activePane, hide: hideCommands, disable: disableCommands });
    extRef.current = { commands, contextItems, panes, openPane: activePane, hide: hideCommands, disable: disableCommands };
    const syncRef = useRef<{ update: (s: object) => void; dispose: () => void } | null>(null);
    // Called when the element is created and whenever a list changes; a no-op until a list is used.
    const syncExtRef = useRef<() => void>(() => {});
    syncExtRef.current = () => {
      const el = elRef.current;
      const x = extRef.current;
      const used = !!(x.commands?.length || x.contextItems?.length || x.panes?.length || x.hide?.length || x.disable?.length || x.openPane);
      if (!el || (!syncRef.current && !used)) return;
      (async () => {
        if (!syncRef.current) {
          const m = await import("nitro-xml/loader/lazy/ext-sync.js");
          if (elRef.current !== el || syncRef.current) return;
          syncRef.current = m.createExtensionSync(el, (e) => onErrorRef.current?.(e));
        }
        if (elRef.current === el) syncRef.current.update(extRef.current);
      })().catch((e) => onErrorRef.current?.(e instanceof Error ? e : new Error(String(e))));
    };

    useImperativeHandle(ref, () => {
      const live = <K extends keyof NitroEl>(name: K): NonNullable<NitroEl[K]> => {
        const fn = (elRef.current as NitroEl | null)?.[name];
        if (!fn) {
          const error = notReady();
          onErrorRef.current?.(error);
          throw error;
        }
        return fn as NonNullable<NitroEl[K]>;
      };
      const call = <K extends
        | "save"
        | "saveAs"
        | "getSelection"
        | "getContent"
        | "getRange"
        | "getNames"
        | "goTo"
        | "recentGoTo"
        | "goToSpecial"
        | "getRevisions"
        | "acceptRevision"
        | "rejectRevision"
        | "acceptAll"
        | "rejectAll"
        | "getPosition"
        | "setPosition"
        | "reload"
        | "setHighlights"
        | "addHighlights"
        | "removeHighlight"
        | "clearHighlights"
        | "revealHighlight"
        | "executeCommand"
        | "queryCommandState"
        | "openPane"
        | "closePane">(
        name: K,
        ...args: Parameters<NonNullable<NitroEl[K]>>
      ) =>
        (live(name) as (...a: unknown[]) => ReturnType<NonNullable<NitroEl[K]>>).apply(elRef.current, args);
      // Element-level rejections (`no_document`, ...) pass through unchanged.
      const slideShow = (name: "startSlideShow" | "endSlideShow", opts?: { from?: number }): Promise<void> => {
        const el = elRef.current as NitroEl | null;
        if (!el) {
          const error = notReady();
          onErrorRef.current?.(error);
          return Promise.reject(error);
        }
        if (name === "startSlideShow") {
          if (!el.startSlideShow) return Promise.reject(notPptx(name));
          return el.startSlideShow(opts);
        }
        if (!el.endSlideShow) return Promise.reject(notPptx(name));
        return el.endSlideShow();
      };
      // Comment methods exist on a loaded docx element only: missing on another format is
      // `unsupported_format`, missing on an element that is not loaded yet is `NITRO_NOT_READY`.
      const comment = <K extends "getComments" | "addComment" | "replyComment" | "resolveComment" | "deleteComment">(
        name: K,
        ...args: Parameters<NonNullable<NitroEl[K]>>
      ): ReturnType<NonNullable<NitroEl[K]>> => {
        const el = elRef.current as NitroEl | null;
        const fn = el?.[name];
        if (!el || !fn) {
          const error =
            el && el.tagName.toLowerCase() !== "nitro-docx"
              ? Object.assign(new Error(`NitroViewer: ${name} needs a .docx document`), { code: "unsupported_format" })
              : notReady();
          onErrorRef.current?.(error);
          return Promise.reject(error) as ReturnType<NonNullable<NitroEl[K]>>;
        }
        return (fn as (...a: unknown[]) => ReturnType<NonNullable<NitroEl[K]>>).apply(el, args);
      };
      return {
        get element() {
          return elRef.current as import("nitro-xml/loader").NitroViewerElement | null;
        },
        save: async () => call("save"),
        saveAs: async () => call("saveAs"),
        getSelection: () => call("getSelection"),
        getContent: (opts) => call("getContent", opts),
        getRange: (address, opts) => call("getRange", address, opts),
        getNames: () => call("getNames"),
        goTo: (target) => call("goTo", target),
        recentGoTo: () => call("recentGoTo"),
        goToSpecial: (spec) => call("goToSpecial", spec),
        getComments: () => comment("getComments"),
        addComment: (opts) => comment("addComment", opts),
        replyComment: (id, text) => comment("replyComment", id, text),
        resolveComment: (id, done) => comment("resolveComment", id, done),
        deleteComment: (id) => comment("deleteComment", id),
        getRevisions: () => call("getRevisions"),
        acceptRevision: (id) => call("acceptRevision", id),
        rejectRevision: (id) => call("rejectRevision", id),
        acceptAll: () => call("acceptAll"),
        rejectAll: () => call("rejectAll"),
        executeCommand: (id, args) => call("executeCommand", id, args),
        queryCommandState: (id) => call("queryCommandState", id),
        openPane: (id) => call("openPane", id),
        closePane: (id) => call("closePane", id),
        getPosition: () => call("getPosition"),
        setPosition: (pos) => call("setPosition", pos),
        reload: (bytes, opts) => call("reload", bytes, opts),
        setHighlights: (list) => call("setHighlights", list),
        addHighlights: (list) => call("addHighlights", list),
        removeHighlight: (id) => call("removeHighlight", id),
        clearHighlights: () => call("clearHighlights"),
        getHighlights: () => (elRef.current as NitroEl | null)?.getHighlights?.() ?? [],
        revealHighlight: (id) => call("revealHighlight", id),
        isDirty() {
          const el = elRef.current as (HTMLElement & { dirty?: boolean }) | null;
          return el?.dirty ?? false;
        },
        startSlideShow: (opts) => slideShow("startSlideShow", opts),
        endSlideShow: () => slideShow("endSlideShow"),
        async applyEdit(spec) {
          const el = elRef.current as HTMLElement & {
            document?: { applyEdit?: (s: string) => Promise<string> };
          };
          const d = el?.document;
          if (!d?.applyEdit) throw notReady();
          const s = typeof spec === "string" ? spec : JSON.stringify(spec);
          return d.applyEdit(s);
        },
      };
    });

    // Live toggles: change the existing element in place, never reopen.
    useEffect(() => {
      const el = elRef.current as NitroEl | null;
      if (el && el.readonly === editable) el.readonly = !editable;
    }, [editable]);
    useEffect(() => {
      const el = elRef.current as NitroEl | null;
      if (el && theme !== undefined) el.theme = theme;
    }, [theme]);
    useEffect(() => {
      const el = elRef.current;
      if (!el) return;
      if (viewActions === undefined) el.removeAttribute("view-actions");
      else el.setAttribute("view-actions", viewActionsAttr(viewActions));
    }, [viewActions]);
    useEffect(() => {
      const el = elRef.current as NitroEl | null;
      if (!el) return;
      if (spellcheck === false) el.setAttribute("spellcheck", "false");
      else el.removeAttribute("spellcheck");
      (el as NitroEl & { _spellRefresh?: () => void })._spellRefresh?.();
    }, [spellcheck]);
    useEffect(() => {
      const el = elRef.current;
      if (!el) return;
      if (gridlines === "show" || gridlines === "hide") el.setAttribute("gridlines", gridlines);
      else el.removeAttribute("gridlines");
    }, [gridlines]);
    useEffect(() => {
      const el = elRef.current;
      if (!el) return;
      if (contextMenu === "browser") el.setAttribute("contextmenu", "browser");
      else el.removeAttribute("contextmenu");
    }, [contextMenu]);
    useEffect(() => {
      const el = elRef.current;
      if (!el) return;
      if (toolbar === "plain") el.setAttribute("toolbar", "plain");
      else el.removeAttribute("toolbar");
    }, [toolbar]);
    useEffect(() => {
      const el = elRef.current;
      if (!el) return;
      if (headings === "show" || headings === "hide") el.setAttribute("headings", headings);
      else el.removeAttribute("headings");
    }, [headings]);
    useEffect(() => {
      const el = elRef.current as (NitroEl & { _spellRefresh?: () => void }) | null;
      if (!el) return;
      el.spellchecker = spellchecker;
      el._spellRefresh?.();
    }, [spellchecker]);

    useEffect(() => {
      if (file == null) return undefined;
      let cancelled = false;
      let el: HTMLElement | null = null;
      const reported = new WeakSet<object>();
      const report = (error: Error) => {
        if (cancelled || reported.has(error)) return;
        reported.add(error);
        onErrorRef.current?.(error);
      };
      const onFailure = (ev: Event) => report((ev as CustomEvent<Error>).detail);
      const onProgressEv = (ev: Event) => {
        if (!cancelled) onProgressRef.current?.((ev as CustomEvent).detail);
      };
      const onLoadEv = () => {
        if (!cancelled && el) onLoadRef.current?.(el);
      };
      let onSave: ((ev: Event) => void) | null = null;
      let onCmd: ((ev: Event) => void) | null = null;
      let onSpell: ((ev: Event) => void) | null = null;
      const onEditEv = (ev: Event) => onEditRef.current?.((ev as CustomEvent<NitroEditEvent>).detail);
      const onDirty = (ev: Event) =>
        onDirtyChangeRef.current?.((ev as CustomEvent<{ dirty: boolean }>).detail.dirty);
      const onHlClick = (ev: Event) => {
        const detail = (ev as CustomEvent<NitroHighlightClickDetail>).detail;
        if (detail) onHighlightClickRef.current?.(detail);
      };
      const onLink = (ev: Event) =>
        onHyperlinkRef.current?.((ev as CustomEvent<{ href: string; text: string }>).detail);
      const onMode = (ev: Event) =>
        onModeChangeRef.current?.((ev as CustomEvent<{ readonly: boolean }>).detail);
      const onCommentEv = (ev: Event) =>
        onCommentChangeRef.current?.((ev as CustomEvent<NitroCommentChangeDetail>).detail);
      const onSlide = (ev: Event) =>
        onSlideShowRef.current?.((ev as CustomEvent<NitroSlideShowDetail>).detail);
      const onRequestEditEv = () => {
        if (!cancelled && el) onRequestEditRef.current?.(el);
      };
      const onSelEv = (ev: Event) => onSelectionChangeRef.current?.((ev as CustomEvent<NitroSelectionChangeDetail>).detail);
      const onExecEv = (ev: Event) => onCommandExecutedRef.current?.((ev as CustomEvent<NitroCommandExecutedDetail>).detail);
      const onPaneEv = (ev: Event) => onPaneChangeRef.current?.((ev as CustomEvent<NitroPaneDetail>).detail);

      (async () => {
        const wrap = wrapRef.current;
        if (!wrap || typeof document === "undefined") return;

        const loader: LoaderMod = await import("nitro-xml/loader");
        if (cancelled) return;

        loader.defineNitroXlsx();
        loader.defineNitroDocx();
        loader.defineNitroPptx();

        let request: ((url: string, init?: RequestInit) => Promise<Response>) | undefined;
        if (typeof file === "string" && (hookRef.current.headers || hookRef.current.fetch)) {
          const { makeRequest } = await import("nitro-xml/loader/lazy/request.js");
          request = makeRequest(hookRef.current);
        }
        const { bytes, name } = await bytesFromFile(file, fileName, loader.checkInputSize, request);
        if (cancelled) return;

        const tag = tagForName(name);
        if (!tag) throw new Error(`unsupported format: ${name}`);

        el = document.createElement(tag);
        el.setAttribute("mode", mode === "full" || mode === "view" ? mode : "embedded");
        el.setAttribute("readonly", editableRef.current ? "false" : "true");
        if (fileName) el.setAttribute("file-name", fileName);
        if (viewActionsRef.current !== undefined) el.setAttribute("view-actions", viewActionsAttr(viewActionsRef.current));
        if (themeRef.current !== undefined) (el as NitroEl).theme = themeRef.current;
        if (spellcheckRef.current === false) el.setAttribute("spellcheck", "false");
        if (gridlinesRef.current === "show" || gridlinesRef.current === "hide") el.setAttribute("gridlines", gridlinesRef.current);
        if (headingsRef.current === "show" || headingsRef.current === "hide") el.setAttribute("headings", headingsRef.current);
        if (contextMenuRef.current === "browser") el.setAttribute("contextmenu", "browser");
        if (toolbarRef.current === "plain") el.setAttribute("toolbar", "plain");
        if (spellcheckerRef.current) (el as NitroEl).spellchecker = spellcheckerRef.current;
        // Keep the element's own :host display (flex column for the editors);
        // forcing block collapses the .v viewport to height 0 (#598).
        el.style.height = "100%";
        el.style.minHeight = "320px";
        // Apply ribbon config before loadBuffer so the pre-load setter captures it.
        if (ribbon != null) {
          (el as HTMLElement & { ribbon?: NitroRibbonConfig | null }).ribbon = ribbon;
        }
        wrap.replaceChildren(el);
        elRef.current = el;
        syncExtRef.current();

        onSave = (ev: Event) => {
          const detail = (ev as CustomEvent<Uint8Array>).detail;
          if (detail) onChangeRef.current?.(detail);
        };
        onCmd = (ev: Event) => onCommandRef.current?.(ev as CustomEvent<{ id: string; format: string }>);
        el.addEventListener("nitro-save", onSave);
        el.addEventListener("nitro-command", onCmd);
        el.addEventListener("nitro-edit", onEditEv);
        el.addEventListener("nitro-highlight-click", onHlClick);
        el.addEventListener("error", onFailure);
        el.addEventListener("nitro-change", onDirty);
        el.addEventListener("nitro-hyperlink", onLink);
        el.addEventListener("nitro-mode", onMode);
        el.addEventListener("nitro-slideshow", onSlide);
        el.addEventListener("nitro-comment-change", onCommentEv);
        el.addEventListener("nitro-request-edit", onRequestEditEv);
        el.addEventListener("nitro-selectionchange", onSelEv);
        el.addEventListener("nitro-commandexecuted", onExecEv);
        el.addEventListener("nitro-pane", onPaneEv);
        el.addEventListener("nitro-progress", onProgressEv);
        el.addEventListener("nitro-load", onLoadEv);
        onSpell = (ev: Event) => {
          onSpellAddRef.current?.((ev as CustomEvent<{ word: string; words: string[] }>).detail);
        };
        el.addEventListener("nitro-spell-add", onSpell);

        const viewer = el as HTMLElement & {
          loadBuffer: (b: ArrayBuffer, n: string) => Promise<void>;
          document?: { tick?: () => Promise<unknown> };
        };
        await viewer.loadBuffer(bytes, name);
        if (cancelled) return;
        await viewer.document?.tick?.();
        if (!cancelled) onReadyRef.current?.(el);
      })().catch((err) => {
        report(err instanceof Error ? err : Object.assign(new Error(String(err?.message || err)), { cause: err }, err));
        if (!cancelled) console.error("NitroViewer:", err);
      });

      return () => {
        cancelled = true;
        if (el) el.removeEventListener("error", onFailure);
        if (el) el.removeEventListener("nitro-edit", onEditEv);
        if (el) el.removeEventListener("nitro-highlight-click", onHlClick);
        if (el) {
          el.removeEventListener("error", onFailure);
          el.removeEventListener("nitro-change", onDirty);
          el.removeEventListener("nitro-hyperlink", onLink);
          el.removeEventListener("nitro-mode", onMode);
          el.removeEventListener("nitro-slideshow", onSlide);
          el.removeEventListener("nitro-comment-change", onCommentEv);
          el.removeEventListener("nitro-request-edit", onRequestEditEv);
          el.removeEventListener("nitro-selectionchange", onSelEv);
          el.removeEventListener("nitro-commandexecuted", onExecEv);
          el.removeEventListener("nitro-pane", onPaneEv);
          el.removeEventListener("nitro-progress", onProgressEv);
          el.removeEventListener("nitro-load", onLoadEv);
          if (onSpell) el.removeEventListener("nitro-spell-add", onSpell);
        }
        if (el && onSave) el.removeEventListener("nitro-save", onSave);
        if (el && onCmd) el.removeEventListener("nitro-command", onCmd);
        try {
          el?.remove();
        } catch {
          /* ignore */
        }
        syncRef.current?.dispose();
        syncRef.current = null;
        elRef.current = null;
        if (wrapRef.current) wrapRef.current.replaceChildren();
      };
    }, [file, fileName, mode]);

    // Extension API: register, diff and dispose through the shared lazy helper (fetched only once a list is used).
    useEffect(() => {
      syncExtRef.current();
    }, [commands, contextItems, panes, activePane, hideCommands, disableCommands]);

    // Keep ribbon config in sync without remounting when it changes.
    useEffect(() => {
      const el = elRef.current as HTMLElement & { ribbon?: NitroRibbonConfig | null } | null;
      if (!el) return;
      el.ribbon = ribbon ?? null;
    }, [ribbon]);


    return <div className={className} style={style} ref={wrapRef} />;
  },
);

NitroViewer.displayName = "NitroViewer";
