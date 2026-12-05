import type { NitroEditCommand, NitroEditEvent } from "nitro-xml/loader";
export type NitroViewerMode = "embedded" | "full";
export type NitroViewerProps = {
    /** File bytes, Blob, File, or URL string. */
    file: ArrayBuffer | Uint8Array | Blob | File | string | null | undefined;
    /** Hint name when `file` is bytes (used for format detection). */
    fileName?: string;
    /** When true, sets `readonly="false"` on the custom element. Toggles live. */
    editable?: boolean;
    /** Preset name or `--nx-*` token map; forwarded to the element's `theme`. */
    theme?: NitroTheme;
    mode?: NitroViewerMode;
    /** URL `file` only: headers for every request (or a per-request function). Changing it does not reopen. */
    headers?: HeadersInit | ((url: string) => HeadersInit | Promise<HeadersInit>);
    /** URL `file` only: replaces `fetch` for every request. A throwing hook rejects with `code: "request_hook_failed"` and `cause`. */
    fetch?: (url: string, init: RequestInit) => Promise<Response>;
    /** Spelling squiggles in the Word editor. `false` turns them off and never loads the dictionary. Default on. */
    spellcheck?: boolean;
    /** Host checker (replaces the built-in en-US dictionary): `check(words, lang)` returns the misspelled words. */
    spellchecker?: NitroSpellchecker;
    /** Fired after open + first paint attempt with the host element. */
    onReady?: (el: HTMLElement) => void;
    /** Fired when `nitro-save` / programmatic save produces bytes. */
    onChange?: (bytes: Uint8Array) => void;
    /** Debounced `nitro-edit`: what changed (sheet+range, paragraph range or slide+shape). */
    onEdit?: (edit: NitroEditEvent) => void;
    /** Open, paint, and save failures, including typed security limits. */
    onError?: (error: Error & {
        code?: string;
        limit?: number;
        actual?: number;
        part?: string;
    }) => void;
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
    className?: string;
    style?: React.CSSProperties;
};
export type NitroViewerHandle = {
    /** Underlying `<nitro-xlsx|docx|pptx>` element, or null. */
    element: HTMLElement | null;
    save: () => Promise<Uint8Array>;
    applyEdit: (spec: NitroEditCommand | string | object) => Promise<string>;
    getSelection: () => Promise<NitroSelection | null>;
    getPosition: () => NitroPosition;
    setPosition: (pos: NitroPositionInput) => Promise<void>;
    reload: (bytes: ArrayBuffer | Uint8Array, opts?: {
        keepPosition?: boolean;
        name?: string;
    }) => Promise<void>;
};
export type NitroTheme = import("nitro-xml/loader").NitroTheme;
export type NitroSpellchecker = import("nitro-xml/loader").NitroSpellchecker;
export type NitroSelection = import("nitro-xml/loader").NitroSelection;
export type NitroPosition = import("nitro-xml/loader").NitroPosition;
export type NitroPositionInput = import("nitro-xml/loader").NitroPositionInput;
/**
 * SSR-safe React host for Nitro XML custom elements.
 * Module evaluate does not touch `window` / `document`; custom elements and
 * WASM load only inside `useEffect` on the client.
 */
export declare const NitroViewer: import("react").ForwardRefExoticComponent<NitroViewerProps & import("react").RefAttributes<NitroViewerHandle>>;
