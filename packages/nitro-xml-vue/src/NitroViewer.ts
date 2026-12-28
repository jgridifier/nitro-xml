// SPDX-License-Identifier: MIT
// Thin Vue 3 adapter: maps props/events onto <nitro-xlsx|docx|pptx>. No document logic.
import { defineComponent, h, onBeforeUnmount, onMounted, ref, watch, type PropType } from "vue";

export type NitroViewerMode = "embedded" | "full" | "view";
export type NitroViewerSrc = ArrayBuffer | Uint8Array | Blob | File | string;
type NitroError = Error & { code?: string; limit?: number; actual?: number; part?: string };
type Theme = import("nitro-xml/loader").NitroTheme;
type Pos = import("nitro-xml/loader").NitroPosition;
type PosIn = import("nitro-xml/loader").NitroPositionInput;
type Sel = import("nitro-xml/loader").NitroSelection;
type CmdDef = import("nitro-xml/loader").NitroCommandDef;
type CtxDef = import("nitro-xml/loader").NitroContextItemDef;
type PaneDef = import("nitro-xml/loader").NitroPaneDef;
type CmdId = import("nitro-xml/loader").NitroCommandId;
type CmdResult = import("nitro-xml/loader").NitroCommandResult;
type CmdState = import("nitro-xml/loader").NitroCommandState;
export type NitroCommandDef = CmdDef;
export type NitroContextItemDef = CtxDef;
export type NitroPaneDef = PaneDef;
export type NitroCommandResult = CmdResult;
export type NitroCommandState = CmdState;
export type NitroSelectionChangeDetail = import("nitro-xml/loader").NitroSelectionChangeDetail;
export type NitroCommandExecutedDetail = import("nitro-xml/loader").NitroCommandExecutedDetail;
export type NitroPaneDetail = import("nitro-xml/loader").NitroPaneDetail;
type ContentOpts = import("nitro-xml/loader").NitroContentOptions;
type RangeOpts = import("nitro-xml/loader").NitroRangeOptions;
export type NitroContent = import("nitro-xml/loader").NitroContent;
export type NitroRange = import("nitro-xml/loader").NitroRange;
export type NitroDefinedName = import("nitro-xml/loader").NitroDefinedName;
export type NitroGoTo = import("nitro-xml/loader").NitroGoTo;
export type NitroGoToSpecial = import("nitro-xml/loader").NitroGoToSpecial;
export type NitroRevisions = import("nitro-xml/loader").NitroRevisions;
export type NitroHighlight = import("nitro-xml/loader").NitroHighlight;
export type NitroHighlightClickDetail = import("nitro-xml/loader").NitroHighlightClickDetail;
export type NitroHighlightsResult = import("nitro-xml/loader").NitroHighlightsResult;
export type NitroComment = import("nitro-xml/loader").NitroComment;
export type NitroComments = import("nitro-xml/loader").NitroComments;
export type NitroCommentReply = import("nitro-xml/loader").NitroCommentReply;
export type NitroAddCommentOptions = import("nitro-xml/loader").NitroAddCommentOptions;
export type NitroCommentChangeDetail = import("nitro-xml/loader").NitroCommentChangeDetail;
export type NitroSpellchecker = import("nitro-xml/loader").NitroSpellchecker;

export type NitroViewerHandle = {
  element: import("nitro-xml/loader").NitroViewerElement | null;
  save: () => Promise<Uint8Array>;
  applyEdit: (spec: string | object) => Promise<string>;
  getSelection: () => Promise<Sel | null>;
  // Document as `schema: 1` data, with unsaved edits; read-only. Rejects `no_document`.
  getContent: (opts?: ContentOpts) => Promise<NitroContent>;
  // xlsx only; rejects `bad_range`, or `unsupported` on docx/pptx.
  getRange: (address: string, opts?: RangeOpts) => Promise<NitroRange>;
  // xlsx only (#1060): defined names, Go To, the recent Go To references (last four, most recent first, session only) and
  // Go To Special. Reject with the element's error code (`reference_invalid`, `no_cells`, `bad_argument`, `no_document`, ...).
  getNames: () => Promise<NitroDefinedName[]>;
  goTo: (target: string) => Promise<NitroGoTo>;
  recentGoTo: () => Promise<string[]>;
  goToSpecial: (spec: NitroGoToSpecial) => Promise<string[]>;
  // docx only; other formats reject `unsupported_format`, an unloaded element `NITRO_NOT_READY`.
  getComments: () => Promise<NitroComments>;
  addComment: (opts: NitroAddCommentOptions) => Promise<NitroComment>;
  replyComment: (id: string, text: string) => Promise<NitroCommentReply>;
  resolveComment: (id: string, done?: boolean) => Promise<NitroComment>;
  deleteComment: (id: string) => Promise<void>;
  // docx only (#628): tracked changes as `schema: 1` data; accept / reject one by id or all, one undo step each.
  getRevisions: () => Promise<NitroRevisions>;
  acceptRevision: (id: string) => Promise<void>;
  rejectRevision: (id: string) => Promise<void>;
  acceptAll: () => Promise<void>;
  rejectAll: () => Promise<void>;
  getPosition: () => Pos;
  setPosition: (pos: PosIn) => Promise<void>;
  reload: (
    bytes: ArrayBuffer | Uint8Array,
    opts?: { keepPosition?: boolean; name?: string },
  ) => Promise<void>;
  isDirty: () => boolean;
  // Extension API (docs/extension-api.md). Built-in commands take no `args`.
  executeCommand: (id: CmdId | (string & {}), args?: unknown) => Promise<CmdResult>;
  queryCommandState: (id: CmdId | (string & {})) => Promise<CmdState>;
  openPane: (id: string) => Promise<void>;
  closePane: (id?: string) => Promise<void>;
  // Pptx only; other formats reject with `unsupported_format`.
  startSlideShow: (opts?: { from?: number }) => Promise<void>;
  endSlideShow: () => Promise<void>;
  // Host highlights (xlsx). Reject with `NITRO_NOT_READY` before the element is ready.
  setHighlights: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
  addHighlights: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
  removeHighlight: (id: string) => Promise<boolean>;
  clearHighlights: () => Promise<void>;
  getHighlights: () => NitroHighlight[];
  revealHighlight: (id: string) => Promise<boolean>;
};

type NitroEl = HTMLElement & {
  save(): Promise<Uint8Array>;
  getSelection(): Promise<Sel | null>;
  getContent(opts?: ContentOpts): Promise<NitroContent>;
  getRange(address: string, opts?: RangeOpts): Promise<NitroRange>;
  getNames(): Promise<NitroDefinedName[]>;
  goTo(target: string): Promise<NitroGoTo>;
  recentGoTo(): Promise<string[]>;
  goToSpecial(spec: NitroGoToSpecial): Promise<string[]>;
  getComments?: () => Promise<NitroComments>;
  addComment?: (opts: NitroAddCommentOptions) => Promise<NitroComment>;
  replyComment?: (id: string, text: string) => Promise<NitroCommentReply>;
  resolveComment?: (id: string, done?: boolean) => Promise<NitroComment>;
  deleteComment?: (id: string) => Promise<void>;
  getRevisions(): Promise<NitroRevisions>;
  acceptRevision(id: string): Promise<void>;
  rejectRevision(id: string): Promise<void>;
  acceptAll(): Promise<void>;
  rejectAll(): Promise<void>;
  getPosition(): Pos;
  setPosition(pos: PosIn): Promise<void>;
  reload(bytes: ArrayBuffer | Uint8Array, opts?: { keepPosition?: boolean; name?: string }): Promise<void>;
  loadBuffer(bytes: ArrayBuffer | Uint8Array, name: string): Promise<void>;
  loadFile(file: Blob, name?: string): Promise<void>;
  loadUrl(url: string): Promise<void>;
  document?: { applyEdit?: (s: string) => Promise<string>; tick?: () => Promise<unknown> };
  theme?: Theme | null;
  spellchecker?: NitroSpellchecker | null;
  _spellRefresh?: () => void;
  readonly: boolean;
  dirty?: boolean;
  startSlideShow?: (opts?: { from?: number }) => Promise<void>;
  endSlideShow?: () => Promise<void>;
  executeCommand?: NitroViewerHandle["executeCommand"];
  queryCommandState?: NitroViewerHandle["queryCommandState"];
  openPane?: NitroViewerHandle["openPane"];
  closePane?: NitroViewerHandle["closePane"];
  setHighlights?: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
  addHighlights?: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
  removeHighlight?: (id: string) => Promise<boolean>;
  clearHighlights?: () => Promise<void>;
  getHighlights?: () => NitroHighlight[];
  revealHighlight?: (id: string) => Promise<boolean>;
};

const TAGS: Record<string, string> = {
  xlsx: "nitro-xlsx", xlsm: "nitro-xlsx", xltx: "nitro-xlsx", xltm: "nitro-xlsx",
  docx: "nitro-docx", docm: "nitro-docx", dotx: "nitro-docx", dotm: "nitro-docx",
  pptx: "nitro-pptx", pptm: "nitro-pptx", potx: "nitro-pptx", potm: "nitro-pptx",
};

// `view-actions` is a comma list; an array from the caller is joined with `,`.
const viewActionsAttr = (actions: string | string[]): string =>
  typeof actions === "string" ? actions : actions.join(",");

const nameOf = (src: NitroViewerSrc, fileName?: string): string =>
  fileName ||
  (typeof src === "string" ? src.split(/[?#]/)[0]!.split("/").pop() : (src as File).name) ||
  "";

function fail(code: string, message: string): NitroError {
  return Object.assign(new Error(message), { code });
}

/**
 * SSR-safe Vue 3 host for Nitro XML. Nothing touches `window`/`document` at
 * import or during server render; the loader and WASM load in `onMounted`.
 */
export const NitroViewer = defineComponent({
  name: "NitroViewer",
  props: {
    src: { type: [String, Object] as PropType<NitroViewerSrc | null>, default: null },
    // Also the `file-name` attribute shown in `mode="view"`.
    fileName: { type: String, default: undefined },
    editable: { type: Boolean, default: false },
    // `mode="view"` only: overflow menu actions; arrays are joined with `,`.
    viewActions: { type: [String, Array] as PropType<string | string[]>, default: undefined },
    mode: { type: String as PropType<NitroViewerMode>, default: "embedded" },
    theme: { type: [String, Object] as PropType<Theme>, default: undefined },
    // Word editor squiggles; `false` disables them and never loads the dictionary.
    spellcheck: { type: Boolean, default: true },
    // Host checker replacing the built-in en-US dictionary.
    spellchecker: { type: Object as PropType<NitroSpellchecker>, default: undefined },
    // Excel sheets: "hide" paints no gridlines, "show" forces them on; unset follows each sheet's View setting. View-only.
    gridlines: { type: String as PropType<"show" | "hide">, default: undefined },
    // Excel sheets: "hide" paints no row/column headings, "show" forces them on; unset follows each sheet's View setting. View-only.
    headings: { type: String as PropType<"show" | "hide">, default: undefined },
    // "browser" keeps the browser's own right-click menu: none of Nitro's right-click or Shift+F10 menus open. Default "app".
    contextMenu: { type: String as PropType<"app" | "browser">, default: undefined },
    // mode="full" only: "plain" keeps the element's small built-in toolbar in place of the Office ribbon. Default "office".
    toolbar: { type: String as PropType<"office" | "plain">, default: undefined },
    commands: Array as PropType<CmdDef[]>,
    contextItems: Array as PropType<CtxDef[]>,
    panes: Array as PropType<PaneDef[]>,
    activePane: String as PropType<string | null>,
    hideCommands: Array as PropType<CmdId[]>,
    disableCommands: Array as PropType<CmdId[]>,
  },
  emits: [
    "ready", "progress", "load", "slide-show", "comment-change", "error", "change", "edit", "dirty-change", "hyperlink", "spell-add", "mode-change", "highlight-click",
    "selection-change", "command-executed", "pane-change",
    // `mode="view"`: "Open in editor" was chosen.
    "request-edit",
    // Dormant until the element ships `nitro-command` (#590).
    "command",
  ],
  setup(props, { emit, expose }) {
    const host = ref<HTMLElement | null>(null);
    let el: NitroEl | null = null;
    let gen = 0;
    const reported = new WeakSet<object>();
    const report = (e: unknown) => {
      const err = e as NitroError;
      if (reported.has(err)) return;
      reported.add(err);
      emit("error", err);
    };
    const live = (): NitroEl => {
      if (!el) {
        const e = fail("NITRO_NOT_READY", "NitroViewer: not ready");
        report(e);
        throw e;
      }
      return el;
    };

    let on = false;
    const spec = () => ({
      commands: props.commands, contextItems: props.contextItems, panes: props.panes,
      openPane: props.activePane, hide: props.hideCommands, disable: props.disableCommands,
    });
    const syncExt = () => {
      const node = el, x = spec();
      if (!node || (!on && !Object.values(x).some((v) => v?.length))) return;
      on = true;
      import("nitro-xml/loader/lazy/ext-sync.js").then((m) => m.syncExtension(node, x, report)).catch(report);
    };

    function teardown() {
      gen++;
      on = false;
      el?.remove();
      el = null;
      host.value?.replaceChildren();
    }

    async function open() {
      teardown();
      const my = gen;
      const src = props.src;
      const wrap = host.value;
      if (src == null || !wrap) return;
      try {
        const loader = await import("nitro-xml/loader");
        if (my !== gen) return;
        loader.defineNitroXlsx();
        loader.defineNitroDocx();
        loader.defineNitroPptx();
        const name = nameOf(src, props.fileName);
        const tag = TAGS[name.slice(name.lastIndexOf(".") + 1).toLowerCase()];
        if (!tag) throw fail("NITRO_UNSUPPORTED_FORMAT", `unsupported format: ${name || "(no name)"}`);
        const node = document.createElement(tag) as NitroEl;
        node.setAttribute("mode", props.mode === "full" || props.mode === "view" ? props.mode : "embedded");
        node.setAttribute("readonly", props.editable ? "false" : "true");
        if (props.fileName) node.setAttribute("file-name", props.fileName);
        if (props.viewActions !== undefined) node.setAttribute("view-actions", viewActionsAttr(props.viewActions));
        if (props.theme !== undefined) node.theme = props.theme;
        if (!props.spellcheck) node.setAttribute("spellcheck", "false");
        if (props.spellchecker) node.spellchecker = props.spellchecker;
        if (props.gridlines === "show" || props.gridlines === "hide") node.setAttribute("gridlines", props.gridlines);
        if (props.headings === "show" || props.headings === "hide") node.setAttribute("headings", props.headings);
        if (props.contextMenu === "browser") node.setAttribute("contextmenu", "browser");
        if (props.toolbar === "plain") node.setAttribute("toolbar", "plain");
        node.style.height = "100%";
        node.style.minHeight = "320px";
        node.addEventListener("nitro-load", () => emit("load", node));
        node.addEventListener("error", (ev) => report((ev as unknown as CustomEvent<Error>).detail));
        node.addEventListener("nitro-change", (ev) => emit("dirty-change", (ev as CustomEvent<{ dirty: boolean }>).detail.dirty));
        node.addEventListener("nitro-request-edit", () => emit("request-edit", node));
        node.addEventListener("nitro-progress", (ev) => emit("progress", (ev as CustomEvent).detail));
        node.addEventListener("nitro-comment-change", (ev) => emit("comment-change", (ev as CustomEvent).detail));
        node.addEventListener("nitro-slideshow", (ev) => emit("slide-show", (ev as CustomEvent).detail));
        node.addEventListener("nitro-save", (ev) => emit("change", (ev as CustomEvent).detail));
        node.addEventListener("nitro-edit", (ev) => emit("edit", (ev as CustomEvent).detail));
        node.addEventListener("nitro-hyperlink", (ev) => emit("hyperlink", (ev as CustomEvent).detail));
        node.addEventListener("nitro-spell-add", (ev) => emit("spell-add", (ev as CustomEvent).detail));
        node.addEventListener("nitro-mode", (ev) => emit("mode-change", (ev as CustomEvent).detail));
        node.addEventListener("nitro-highlight-click", (ev) => emit("highlight-click", (ev as CustomEvent).detail));
        node.addEventListener("nitro-command", (ev) => emit("command", (ev as CustomEvent).detail));
        node.addEventListener("nitro-selectionchange", (ev) => emit("selection-change", (ev as CustomEvent).detail));
        node.addEventListener("nitro-commandexecuted", (ev) => emit("command-executed", (ev as CustomEvent).detail));
        node.addEventListener("nitro-pane", (ev) => emit("pane-change", (ev as CustomEvent).detail));
        wrap.replaceChildren(node);
        el = node;
        syncExt();
        if (typeof src === "string") await node.loadUrl(src);
        else if (src instanceof Blob) await node.loadFile(src, name || undefined);
        else await node.loadBuffer(src, name);
        if (my !== gen) return;
        await node.document?.tick?.();
        if (my === gen) emit("ready", node);
      } catch (e) {
        if (my === gen) report(e);
      }
    }

    onMounted(open);
    onBeforeUnmount(teardown);
    watch(() => [props.src, props.fileName, props.mode], open);
    watch(spec, syncExt);
    watch(() => props.editable, (v) => {
      if (el && el.readonly === v) el.readonly = !v;
    });
    watch(() => props.theme, (v) => {
      if (el && v !== undefined) el.theme = v;
    });
    watch(() => props.viewActions, (v) => {
      if (!el) return;
      if (v === undefined) el.removeAttribute("view-actions");
      else el.setAttribute("view-actions", viewActionsAttr(v));
    });

    watch(() => props.spellcheck, (v) => {
      if (!el) return;
      if (v === false) el.setAttribute("spellcheck", "false");
      else el.removeAttribute("spellcheck");
      el._spellRefresh?.();
    });
    watch(() => props.gridlines, (v) => {
      if (!el) return;
      if (v === "show" || v === "hide") el.setAttribute("gridlines", v);
      else el.removeAttribute("gridlines");
    });
    watch(() => props.headings, (v) => {
      if (!el) return;
      if (v === "show" || v === "hide") el.setAttribute("headings", v);
      else el.removeAttribute("headings");
    });
    watch(() => props.contextMenu, (v) => {
      if (!el) return;
      if (v === "browser") el.setAttribute("contextmenu", "browser");
      else el.removeAttribute("contextmenu");
    });
    watch(() => props.toolbar, (v) => {
      if (!el) return;
      if (v === "plain") el.setAttribute("toolbar", "plain");
      else el.removeAttribute("toolbar");
    });
    watch(() => props.spellchecker, (v) => {
      if (!el) return;
      el.spellchecker = v;
      el._spellRefresh?.();
    });

    // Comment methods: absent on another format is `unsupported_format`, absent before load `NITRO_NOT_READY`.
    const cm = <K extends "getComments" | "addComment" | "replyComment" | "resolveComment" | "deleteComment">(
      name: K,
    ): NonNullable<NitroEl[K]> => {
      const node = live();
      const fn = node[name];
      if (!fn) {
        const e =
          node.tagName.toLowerCase() !== "nitro-docx"
            ? fail("unsupported_format", `NitroViewer: ${name} needs a .docx document`)
            : fail("NITRO_NOT_READY", "NitroViewer: not ready");
        report(e);
        throw e;
      }
      return (fn as (...a: never[]) => unknown).bind(node) as NonNullable<NitroEl[K]>;
    };

    // A host-highlight or extension method the element lacks (not ready / not wired) rejects like React's `call`.
    const hl = <K extends "setHighlights" | "addHighlights" | "removeHighlight" | "clearHighlights" | "revealHighlight" | "executeCommand" | "queryCommandState" | "openPane" | "closePane">(
      name: K,
    ): NonNullable<NitroEl[K]> => {
      const fn = live()[name];
      if (!fn) {
        const e = fail("NITRO_NOT_READY", "NitroViewer: not ready");
        report(e);
        throw e;
      }
      return (fn as (...a: never[]) => unknown).bind(el) as NonNullable<NitroEl[K]>;
    };

    const handle: Omit<NitroViewerHandle, "executeCommand" | "queryCommandState" | "openPane" | "closePane"> = {
      get element() {
        return el as HTMLElement | null as import("nitro-xml/loader").NitroViewerElement | null;
      },
      save: () => live().save(),
      applyEdit: async (spec) => {
        const d = live().document;
        if (!d?.applyEdit) throw fail("NITRO_NOT_READY", "NitroViewer: not ready");
        return d.applyEdit(typeof spec === "string" ? spec : JSON.stringify(spec));
      },
      getSelection: () => live().getSelection(),
      getContent: (opts) => live().getContent(opts),
      getRange: (address, opts) => live().getRange(address, opts),
      getNames: () => live().getNames(),
      goTo: (target) => live().goTo(target),
      recentGoTo: () => live().recentGoTo(),
      goToSpecial: (spec) => live().goToSpecial(spec),
      getComments: async () => cm("getComments")(),
      addComment: async (opts) => cm("addComment")(opts),
      replyComment: async (id, text) => cm("replyComment")(id, text),
      resolveComment: async (id, done) => cm("resolveComment")(id, done),
      deleteComment: async (id) => cm("deleteComment")(id),
      getRevisions: () => live().getRevisions(),
      acceptRevision: (id) => live().acceptRevision(id),
      rejectRevision: (id) => live().rejectRevision(id),
      acceptAll: () => live().acceptAll(),
      rejectAll: () => live().rejectAll(),
      getPosition: () => live().getPosition(),
      setPosition: (pos) => live().setPosition(pos),
      reload: (bytes, opts) => live().reload(bytes, opts),
      isDirty: () => el?.dirty ?? false,
      startSlideShow: async (opts) => {
        const node = live();
        if (!node.startSlideShow) throw fail("unsupported_format", "startSlideShow needs a .pptx presentation");
        return node.startSlideShow(opts);
      },
      endSlideShow: async () => {
        const node = live();
        if (!node.endSlideShow) throw fail("unsupported_format", "endSlideShow needs a .pptx presentation");
        return node.endSlideShow();
      },
      setHighlights: async (list) => hl("setHighlights")(list),
      addHighlights: async (list) => hl("addHighlights")(list),
      removeHighlight: async (id) => hl("removeHighlight")(id),
      clearHighlights: async () => hl("clearHighlights")(),
      getHighlights: () => el?.getHighlights?.() ?? [],
      revealHighlight: async (id) => hl("revealHighlight")(id),
    };
    for (const n of ["executeCommand", "queryCommandState", "openPane", "closePane"] as const)
      (handle as Record<string, unknown>)[n] = async (...a: never[]) => (hl(n) as (...a: never[]) => unknown)(...a);
    expose(handle);

    return () => h("div", { ref: host });
  },
});
