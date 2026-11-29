import type { NitroHighlight, NitroHighlightClickDetail, NitroHighlightDrop, NitroHighlightsResult } from "nitro-xml/loader";
export type { NitroHighlight, NitroHighlightClickDetail, NitroHighlightDrop, NitroHighlightsResult, };
export type NitroViewerMode = "embedded" | "full";
export type NitroViewerProps = {
    /** File bytes, Blob, File, or URL string. */
    file: ArrayBuffer | Uint8Array | Blob | File | string | null | undefined;
    /** Hint name when `file` is bytes (used for format detection). */
    fileName?: string;
    /** When true, sets `readonly="false"` on the custom element. */
    editable?: boolean;
    mode?: NitroViewerMode;
    /** Fired after open + first paint attempt with the host element. */
    onReady?: (el: HTMLElement) => void;
    /** Fired when `nitro-save` / programmatic save produces bytes. */
    onChange?: (bytes: Uint8Array) => void;
    /** Fired when a painted host highlight is clicked (`{ id, range }`). */
    onHighlightClick?: (detail: NitroHighlightClickDetail) => void;
    /** Open, paint, and save failures, including typed security limits. */
    onError?: (error: Error & {
        code?: string;
        limit?: number;
        actual?: number;
        part?: string;
    }) => void;
    className?: string;
    style?: React.CSSProperties;
};
export type NitroViewerHandle = {
    /** Underlying `<nitro-xlsx|docx|pptx>` element, or null. */
    element: HTMLElement | null;
    save: () => Promise<Uint8Array>;
    applyEdit: (spec: string | object) => Promise<string>;
    setHighlights: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
    addHighlights: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
    removeHighlight: (id: string) => Promise<boolean>;
    clearHighlights: () => Promise<void>;
    getHighlights: () => NitroHighlight[];
    revealHighlight: (id: string) => Promise<boolean>;
};
/**
 * SSR-safe React host for Nitro XML custom elements.
 * Module evaluate does not touch `window` / `document`; custom elements and
 * WASM load only inside `useEffect` on the client.
 */
export declare const NitroViewer: import("react").ForwardRefExoticComponent<NitroViewerProps & import("react").RefAttributes<NitroViewerHandle>>;
