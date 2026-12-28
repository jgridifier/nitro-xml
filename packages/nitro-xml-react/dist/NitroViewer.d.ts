import type { NitroEditCommand, NitroEditEvent, NitroSlideShowDetail, NitroComment, NitroComments, NitroCommentReply, NitroAddCommentOptions, NitroCommentChangeDetail, NitroCommandDef, NitroContextItemDef, NitroPaneDef, NitroCommandId, NitroCommandResult, NitroCommandState, NitroSelectionChangeDetail, NitroCommandExecutedDetail, NitroPaneDetail } from "nitro-xml/loader";
import type { NitroHighlight, NitroHighlightClickDetail, NitroHighlightDrop, NitroHighlightsResult } from "nitro-xml/loader";
export type { NitroHighlight, NitroHighlightClickDetail, NitroHighlightDrop, NitroHighlightsResult, };
export type { NitroCommandDef, NitroContextItemDef, NitroPaneDef, NitroCommandResult, NitroCommandState, NitroSelectionChangeDetail, NitroCommandExecutedDetail, NitroPaneDetail, };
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
    onProgress?: (detail: {
        phase: "download" | "init" | "parse" | "fonts" | "layout";
        loaded: number;
        total: number;
    }) => void;
    /** Everything is loaded (`nitro-load`); `onReady` fires earlier, once the first page/sheet/slide is painted. */
    onLoad?: (el: HTMLElement) => void;
    /** Fired with the saved bytes when the user saves (Save, Ctrl+S). `save()` and `saveAs()` answer their caller instead. */
    onChange?: (bytes: Uint8Array) => void;
    /** Fired when a painted host highlight is clicked (`{ id, range }`, `nitro-highlight-click`). */
    onHighlightClick?: (detail: NitroHighlightClickDetail) => void;
    /** Debounced `nitro-edit`: what changed (sheet+range, paragraph range or slide+shape). */
    onEdit?: (edit: NitroEditEvent) => void;
    /** Open, paint, and save failures, including typed security limits. */
    onError?: (error: Error & {
        code?: string;
        limit?: number;
        actual?: number;
        part?: string;
    }) => void;
    /**
     * Fired for every command dispatch (ribbon click, shortcut, `execCommand`). Cancelable.
     * `detail: { id: string, format: string }`. Call `e.preventDefault()` to stop built-ins.
     */
    onCommand?: (e: CustomEvent<{
        id: string;
        format: string;
    }>) => void;
    /** The selection settled on something new (`nitro-selectionchange`); coarse. Call `getSelection()` for the full snapshot. */
    onSelectionChange?: (detail: NitroSelectionChangeDetail) => void;
    /** A built-in or custom command finished (`nitro-commandexecuted`): `{ id, format, custom, ok }`. */
    onCommandExecuted?: (detail: NitroCommandExecutedDetail) => void;
    /** An extension pane opened or closed, including by its close button (`nitro-pane`). */
    onPaneChange?: (detail: NitroPaneDetail) => void;
    /** Fires only when the document's dirty state flips (`nitro-change`). */
    onDirtyChange?: (dirty: boolean) => void;
    /** Host-controlled link click (`nitro-hyperlink`). */
    onHyperlink?: (link: {
        href: string;
        text: string;
    }) => void;
    /** User chose Add to Dictionary (`nitro-spell-add`); persist the word host-side. */
    onSpellAdd?: (add: {
        word: string;
        words: string[];
    }) => void;
    /** After a live readonly transition finishes (`nitro-mode`). */
    onModeChange?: (mode: {
        readonly: boolean;
    }) => void;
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
    getRange: (address: string, opts?: import("nitro-xml/loader").NitroRangeOptions) => Promise<NitroRange>;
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
    reload: (bytes: ArrayBuffer | Uint8Array, opts?: {
        keepPosition?: boolean;
        name?: string;
    }) => Promise<void>;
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
    startSlideShow: (opts?: {
        from?: number;
    }) => Promise<void>;
    /** End the running slide show (pptx only). Rejects with `code: "unsupported_format"` on other formats. */
    endSlideShow: () => Promise<void>;
};
export type NitroTheme = import("nitro-xml/loader").NitroTheme;
export type NitroSpellchecker = import("nitro-xml/loader").NitroSpellchecker;
export type NitroSelection = import("nitro-xml/loader").NitroSelection;
export type NitroContent = import("nitro-xml/loader").NitroContent;
export type NitroRange = import("nitro-xml/loader").NitroRange;
export type NitroRevisions = import("nitro-xml/loader").NitroRevisions;
export type NitroPosition = import("nitro-xml/loader").NitroPosition;
export type NitroPositionInput = import("nitro-xml/loader").NitroPositionInput;
/**
 * SSR-safe React host for Nitro XML custom elements.
 * Module evaluate does not touch `window` / `document`; custom elements and
 * WASM load only inside `useEffect` on the client.
 */
export declare const NitroViewer: import("react").ForwardRefExoticComponent<NitroViewerProps & import("react").RefAttributes<NitroViewerHandle>>;
