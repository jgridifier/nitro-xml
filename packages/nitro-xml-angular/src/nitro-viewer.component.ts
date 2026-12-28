// SPDX-License-Identifier: MIT
import {
  Component,
  ChangeDetectionStrategy,
  ElementRef,
  EventEmitter,
  InjectionToken,
  Input,
  NgZone,
  OnChanges,
  OnDestroy,
  Output,
  PLATFORM_ID,
  SimpleChanges,
  ViewChild,
  inject,
} from "@angular/core";
import { isPlatformBrowser } from "@angular/common";

export type NitroViewerError = Error & { code?: string; limit?: number; actual?: number; part?: string };
export type NitroViewerMode = "embedded" | "full" | "view";
export type NitroViewerFile = ArrayBuffer | Uint8Array | Blob | File | string | null | undefined;

type LoaderMod = typeof import("nitro-xml/loader");
export type NitroTheme = import("nitro-xml/loader").NitroTheme;
export type NitroSpellchecker = import("nitro-xml/loader").NitroSpellchecker;
export type NitroSelection = import("nitro-xml/loader").NitroSelection;
export type NitroContent = import("nitro-xml/loader").NitroContent;
export type NitroContentOptions = import("nitro-xml/loader").NitroContentOptions;
export type NitroRange = import("nitro-xml/loader").NitroRange;
export type NitroRangeOptions = import("nitro-xml/loader").NitroRangeOptions;
export type NitroDefinedName = import("nitro-xml/loader").NitroDefinedName;
export type NitroGoTo = import("nitro-xml/loader").NitroGoTo;
export type NitroGoToSpecial = import("nitro-xml/loader").NitroGoToSpecial;
export type NitroRevisions = import("nitro-xml/loader").NitroRevisions;
export type NitroEditEvent = import("nitro-xml/loader").NitroEditEvent;
export type NitroSlideShowDetail = import("nitro-xml/loader").NitroSlideShowDetail;
export type NitroHighlight = import("nitro-xml/loader").NitroHighlight;
export type NitroHighlightClickDetail = import("nitro-xml/loader").NitroHighlightClickDetail;
export type NitroHighlightsResult = import("nitro-xml/loader").NitroHighlightsResult;
export type NitroComment = import("nitro-xml/loader").NitroComment;
export type NitroComments = import("nitro-xml/loader").NitroComments;
export type NitroCommentReply = import("nitro-xml/loader").NitroCommentReply;
export type NitroAddCommentOptions = import("nitro-xml/loader").NitroAddCommentOptions;
export type NitroCommentChangeDetail = import("nitro-xml/loader").NitroCommentChangeDetail;
export type NitroCommandDef = import("nitro-xml/loader").NitroCommandDef;
export type NitroContextItemDef = import("nitro-xml/loader").NitroContextItemDef;
export type NitroPaneDef = import("nitro-xml/loader").NitroPaneDef;
export type NitroCommandId = import("nitro-xml/loader").NitroCommandId;
export type NitroCommandResult = import("nitro-xml/loader").NitroCommandResult;
export type NitroCommandState = import("nitro-xml/loader").NitroCommandState;
export type NitroSelectionChangeDetail = import("nitro-xml/loader").NitroSelectionChangeDetail;
export type NitroCommandExecutedDetail = import("nitro-xml/loader").NitroCommandExecutedDetail;
export type NitroPaneDetail = import("nitro-xml/loader").NitroPaneDetail;
export type NitroPosition = import("nitro-xml/loader").NitroPosition;
export type NitroPositionInput = import("nitro-xml/loader").NitroPositionInput;

/** Lazy loader import; override in tests or to host the loader elsewhere. */
export const NITRO_LOADER = new InjectionToken<() => Promise<LoaderMod>>("NITRO_LOADER", {
  providedIn: "root",
  factory: () => () => import("nitro-xml/loader"),
});

type NitroEl = HTMLElement & {
  loadBuffer: (b: ArrayBuffer, n: string) => Promise<void>;
  document?: { tick?: () => Promise<unknown>; applyEdit?: (s: string) => Promise<string> };
  save?: () => Promise<Uint8Array>;
  getSelection?: () => Promise<NitroSelection | null>;
  getContent?: (opts?: NitroContentOptions) => Promise<NitroContent>;
  getRange?: (address: string, opts?: NitroRangeOptions) => Promise<NitroRange>;
  getNames?: () => Promise<NitroDefinedName[]>;
  goTo?: (target: string) => Promise<NitroGoTo>;
  recentGoTo?: () => Promise<string[]>;
  goToSpecial?: (spec: NitroGoToSpecial) => Promise<string[]>;
  getComments?: () => Promise<NitroComments>;
  addComment?: (opts: NitroAddCommentOptions) => Promise<NitroComment>;
  replyComment?: (id: string, text: string) => Promise<NitroCommentReply>;
  resolveComment?: (id: string, done?: boolean) => Promise<NitroComment>;
  deleteComment?: (id: string) => Promise<void>;
  getRevisions?: () => Promise<NitroRevisions>;
  acceptRevision?: (id: string) => Promise<void>;
  rejectRevision?: (id: string) => Promise<void>;
  acceptAll?: () => Promise<void>;
  rejectAll?: () => Promise<void>;
  getPosition?: () => NitroPosition;
  setPosition?: (pos: NitroPositionInput) => Promise<void>;
  reload?: (bytes: ArrayBuffer | Uint8Array, opts?: { keepPosition?: boolean; name?: string }) => Promise<void>;
  dirty?: boolean;
  setHighlights?: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
  addHighlights?: (list: NitroHighlight[]) => Promise<NitroHighlightsResult>;
  removeHighlight?: (id: string) => Promise<boolean>;
  clearHighlights?: () => Promise<void>;
  getHighlights?: () => NitroHighlight[];
  revealHighlight?: (id: string) => Promise<boolean>;
  executeCommand?: (id: string, args?: unknown) => Promise<NitroCommandResult>;
  queryCommandState?: (id: string) => Promise<NitroCommandState>;
  openPane?: (id: string) => Promise<void>;
  closePane?: (id?: string) => Promise<void>;
  startSlideShow?: (opts?: { from?: number }) => Promise<void>;
  endSlideShow?: () => Promise<void>;
  theme?: NitroTheme | null;
  spellchecker?: NitroSpellchecker | null;
  _spellRefresh?: () => void;
  readonly?: boolean;
};

// `view-actions` is a comma list; an array from the caller is joined with `,`.
function viewActionsAttr(actions: string | string[]): string {
  return typeof actions === "string" ? actions : actions.join(",");
}

function notReady(): NitroViewerError {
  return Object.assign(new Error("NitroViewer: not ready"), { code: "NITRO_NOT_READY" });
}

// Only `<nitro-pptx>` has slide show methods; other formats reject rather than no-op.
function notPptx(method: string): NitroViewerError {
  return Object.assign(new Error(`NitroViewer: ${method} needs a .pptx presentation`), { code: "unsupported_format" });
}

const FORMATS: Record<string, "nitro-xlsx" | "nitro-docx" | "nitro-pptx"> = {
  xlsx: "nitro-xlsx", xlsm: "nitro-xlsx", xltx: "nitro-xlsx", xltm: "nitro-xlsx",
  docx: "nitro-docx", docm: "nitro-docx", dotx: "nitro-docx", dotm: "nitro-docx",
  pptx: "nitro-pptx", pptm: "nitro-pptx", potx: "nitro-pptx", potm: "nitro-pptx",
};

async function bytesFromFile(
  file: NonNullable<NitroViewerFile>,
  fileName: string | undefined,
  checkSize: (size: number) => void,
): Promise<{ bytes: ArrayBuffer; name: string }> {
  if (typeof file === "string") {
    const res = await fetch(file);
    if (!res.ok) throw Object.assign(new Error(`fetch failed: ${res.status}`), { code: "NITRO_FETCH_FAILED" });
    checkSize(Number(res.headers.get("content-length")));
    const name = fileName || file.split("?")[0]?.split("#")[0]?.split("/").pop() || "document.xlsx";
    return { bytes: await res.arrayBuffer(), name };
  }
  if (file instanceof Blob) {
    checkSize(file.size);
    return { bytes: await file.arrayBuffer(), name: fileName || (file instanceof File ? file.name : "document.xlsx") };
  }
  checkSize(file.byteLength);
  const name = fileName || "document.xlsx";
  if (file instanceof ArrayBuffer) return { bytes: file, name };
  const copy = new Uint8Array(file.byteLength);
  copy.set(file);
  return { bytes: copy.buffer, name };
}

/**
 * Standalone Angular host for the Nitro XML custom elements.
 * Module evaluation never touches `window` / `document`; the element and WASM
 * load only in the browser. The element is created imperatively (its tag depends
 * on the file), so no `CUSTOM_ELEMENTS_SCHEMA` leaks into consumers.
 * Element events are re-emitted inside `NgZone`, so zone and zoneless apps both
 * see output handlers run with change detection scheduled.
 */
@Component({
  selector: "nitro-viewer",
  standalone: true,
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `<div #wrap class="nitro-viewer-wrap"></div>`,
  styles: [":host{display:block}.nitro-viewer-wrap{height:100%}"],
})
export class NitroViewerComponent implements OnChanges, OnDestroy {
  /** File bytes, Blob, File, or URL string. */
  @Input() file: NitroViewerFile;
  /** Hint name when `file` is bytes (used for format detection). */
  @Input() fileName?: string;
  /** When true, the element is editable. Toggles live without reopening. */
  @Input() editable = false;
  /** Preset name or `--nx-*` token map; forwarded to the element's `theme`. */
  @Input() theme?: NitroTheme;
  /** Word editor squiggles; `false` disables them and never loads the dictionary. Default on. */
  @Input() spellcheck = true;
  /** Host checker (replaces the built-in en-US dictionary): `check(words, lang)` returns the misspelled words. */
  @Input() spellchecker?: NitroSpellchecker;
  @Input() mode: NitroViewerMode = "embedded";
  /** `mode="view"` only: overflow menu actions; arrays are joined with `,` for `view-actions`. */
  @Input() viewActions?: string[] | string;
  /** Excel sheets: `"hide"` paints no gridlines, `"show"` forces them on; unset follows each sheet's own View setting. View-only, never saved. */
  @Input() gridlines?: "show" | "hide";
  /** Excel sheets: `"hide"` paints no row/column headings, `"show"` forces them on; unset follows each sheet's own View setting. View-only, never saved. */
  @Input() headings?: "show" | "hide";
  /** `"browser"` keeps the browser's own right-click menu: none of Nitro's right-click or Shift+F10 menus open. Default `"app"`. Toggles live. */
  @Input() contextMenu?: "app" | "browser";
  /** `mode="full"` only: `"plain"` keeps the element's small built-in toolbar in place of the Office ribbon, for a host that draws its own. Default `"office"`. Toggles live. */
  @Input() toolbar?: "office" | "plain";

  /** Extension API: custom ribbon buttons and dropdowns (docs/extension-api.md). Diffed by `id`; a change to a closure alone re-registers nothing. Registration errors reach `nitroError`. */
  @Input() commands?: NitroCommandDef[];
  /** Extension API: right-click rows, shown while `when(ctx)` holds. */
  @Input() contextItems?: NitroContextItemDef[];
  /** Extension API: side panes with the Comments pane chrome. */
  @Input() panes?: NitroPaneDef[];
  /** Id of the extension pane to show; `null` closes it. */
  @Input() activePane?: string | null;
  /** Built-in commands to remove from the ribbon (they still run through `executeCommand`). */
  @Input() hideCommands?: NitroCommandId[];
  /** Built-in commands to disable in the ribbon, shortcuts and `executeCommand`. */
  @Input() disableCommands?: NitroCommandId[];

  /** After open + first tick, with the host element. */
  @Output() nitroReady = new EventEmitter<HTMLElement>();
  /** Load progress (`nitro-progress`), at most once per animation frame. */
  @Output() nitroProgress = new EventEmitter<{ phase: "download" | "init" | "parse" | "fonts" | "layout"; loaded: number; total: number }>();
  /** Everything is loaded (`nitro-load`); `nitroReady` fires earlier, on first paint. */
  @Output() nitroLoad = new EventEmitter<HTMLElement>();
  /** Open, paint, and save failures, including typed security limits. */
  @Output() nitroError = new EventEmitter<NitroViewerError>();
  /** Fired with the saved bytes when the user saves (Save, Ctrl+S). `save()` and `saveAs()` answer their caller instead. */
  @Output() nitroChange = new EventEmitter<Uint8Array>();
  /** Debounced `nitro-edit`: which range/paragraph/shape changed. */
  @Output() nitroEdit = new EventEmitter<NitroEditEvent>();
  /** Fires only when the document's dirty state flips (`nitro-change`). */
  @Output() nitroDirtyChange = new EventEmitter<boolean>();
  /** Host-controlled link click (`nitro-hyperlink`). */
  @Output() nitroHyperlink = new EventEmitter<{ href: string; text: string }>();
  /** Add to Dictionary chosen (`nitro-spell-add`); persist the word host-side. */
  @Output() nitroSpellAdd = new EventEmitter<{ word: string; words: string[] }>();
  /** A painted host highlight was clicked (`nitro-highlight-click`): `{ id, range }`. */
  @Output() nitroHighlightClick = new EventEmitter<NitroHighlightClickDetail>();
  /** Slide show started or ended (`nitro-slideshow`, pptx only). */
  @Output() nitroSlideShow = new EventEmitter<NitroSlideShowDetail>();
  /** A comment was added, replied to, edited, resolved, reopened or deleted (`nitro-comment-change`, docx only). */
  @Output() nitroCommentChange = new EventEmitter<NitroCommentChangeDetail>();
  /** Every command dispatch (`nitro-command`: ribbon, shortcut, `execCommand`). Receives the event itself so the host can `preventDefault()`. */
  @Output() nitroCommand = new EventEmitter<CustomEvent<{ id: string; format: string }>>();
  /** After a live readonly transition finishes (`nitro-mode`). */
  @Output() nitroModeChange = new EventEmitter<{ readonly: boolean }>();
  /** `mode="view"` only: "Open in editor" was chosen (`nitro-request-edit`). The viewer does nothing else. */
  @Output() nitroRequestEdit = new EventEmitter<HTMLElement>();

  /** The selection settled on something new (`nitro-selectionchange`); coarse. Call `getSelection()` for the full snapshot. */
  @Output() nitroSelectionChange = new EventEmitter<NitroSelectionChangeDetail>();
  /** A built-in or custom command finished (`nitro-commandexecuted`): `{ id, format, custom, ok }`. */
  @Output() nitroCommandExecuted = new EventEmitter<NitroCommandExecutedDetail>();
  /** An extension pane opened or closed, including by its close button (`nitro-pane`). */
  @Output() nitroPaneChange = new EventEmitter<NitroPaneDetail>();

  @ViewChild("wrap", { static: true }) private wrap!: ElementRef<HTMLDivElement>;

  private readonly zone = inject(NgZone);
  private readonly loaderImport = inject(NITRO_LOADER);
  private readonly browser = isPlatformBrowser(inject(PLATFORM_ID));
  private el: NitroEl | null = null;
  private teardown: (() => void) | null = null;
  private sync: { update: (s: object) => void; dispose: () => void } | null = null;

  /** Underlying `<nitro-xlsx|docx|pptx>` element, or null. */
  get element(): import("nitro-xml/loader").NitroViewerElement | null {
    return this.el as HTMLElement | null as import("nitro-xml/loader").NitroViewerElement | null;
  }

  ngOnChanges(changes: SimpleChanges): void {
    if (!this.browser) return;
    if (changes["file"] || changes["fileName"] || changes["mode"]) {
      this.open();
      return;
    }
    // Live toggles: change the existing element in place, never reopen.
    if (this.el && changes["viewActions"]) {
      const va = this.viewActions;
      if (va === undefined) this.el.removeAttribute("view-actions");
      else this.el.setAttribute("view-actions", viewActionsAttr(va));
    }
    if (changes["commands"] || changes["contextItems"] || changes["panes"] || changes["activePane"] || changes["hideCommands"] || changes["disableCommands"]) {
      this.syncExt();
    }
    if (this.el && changes["editable"] && this.el.readonly === this.editable) this.el.readonly = !this.editable;
    if (this.el && changes["theme"] && this.theme !== undefined) this.el.theme = this.theme;
    for (const attr of ["gridlines", "headings"] as const) {
      if (this.el && changes[attr]) {
        const v = this[attr];
        if (v === "show" || v === "hide") this.el.setAttribute(attr, v);
        else this.el.removeAttribute(attr);
      }
    }
    if (this.el && changes["contextMenu"]) {
      if (this.contextMenu === "browser") this.el.setAttribute("contextmenu", "browser");
      else this.el.removeAttribute("contextmenu");
    }
    if (this.el && changes["toolbar"]) {
      if (this.toolbar === "plain") this.el.setAttribute("toolbar", "plain");
      else this.el.removeAttribute("toolbar");
    }
    if (this.el && changes["spellcheck"]) {
      if (this.spellcheck === false) this.el.setAttribute("spellcheck", "false");
      else this.el.removeAttribute("spellcheck");
      this.el._spellRefresh?.();
    }
    if (this.el && changes["spellchecker"]) {
      this.el.spellchecker = this.spellchecker;
      this.el._spellRefresh?.();
    }
  }

  ngOnDestroy(): void {
    this.close();
  }

  /** Run a built-in or registered command. Built-ins take no `args`. Rejects `unknown_command`, `readonly`, `disabled`, `bad_argument`, `no_document`. */
  executeCommand(id: NitroCommandId | (string & {}), args?: unknown): Promise<NitroCommandResult> {
    return this.ext("executeCommand")(id, args);
  }
  /** `{ id, available, enabled, pressed, value }` from the live ribbon. */
  queryCommandState(id: NitroCommandId | (string & {})): Promise<NitroCommandState> {
    return this.ext("queryCommandState")(id);
  }
  /** Open a registered extension pane. Rejects `unknown_pane`. */
  openPane(id: string): Promise<void> {
    return this.ext("openPane")(id);
  }
  /** Close the open extension pane. */
  closePane(id?: string): Promise<void> {
    return this.ext("closePane")(id);
  }
  private ext<K extends "executeCommand" | "queryCommandState" | "openPane" | "closePane">(name: K): NonNullable<NitroEl[K]> {
    const fn = this.el?.[name] as ((...a: unknown[]) => unknown) | undefined;
    if (!fn) throw this.fail(notReady());
    return fn.bind(this.el) as NonNullable<NitroEl[K]>;
  }
  // The shared registrar is a lazy chunk, fetched only once a list is used.
  private syncExt(): void {
    const el = this.el;
    const x = {
      commands: this.commands, contextItems: this.contextItems, panes: this.panes,
      openPane: this.activePane, hide: this.hideCommands, disable: this.disableCommands,
    };
    const used = !!(x.commands?.length || x.contextItems?.length || x.panes?.length || x.hide?.length || x.disable?.length || x.openPane);
    if (!el || (!this.sync && !used)) return;
    this.zone
      .runOutsideAngular(async () => {
        if (!this.sync) {
          const m = await import("nitro-xml/loader/lazy/ext-sync.js");
          if (this.el !== el || this.sync) return;
          this.sync = m.createExtensionSync(el, (e) => this.zone.run(() => this.nitroError.emit(e as NitroViewerError)));
        }
        if (this.el === el) this.sync.update(x);
      })
      .catch((e) => this.zone.run(() => this.nitroError.emit(e instanceof Error ? e : new Error(String(e)))));
  }

  save(): Promise<Uint8Array> {
    return this.call("save");
  }
  getSelection(): Promise<NitroSelection | null> {
    return this.call("getSelection");
  }
  /** Document as `schema: 1` data, with unsaved edits; read-only. Rejects `no_document`. */
  getContent(opts?: NitroContentOptions): Promise<NitroContent> {
    return this.call("getContent", opts);
  }
  /** xlsx only: values, formulas and number formats of a range; rejects `bad_range`, `unsupported` on docx/pptx. */
  getRange(address: string, opts?: NitroRangeOptions): Promise<NitroRange> {
    return this.call("getRange", address, opts);
  }
  /** xlsx only: the visible defined names the Name Box and Go To list. Rejects `no_document`. */
  getNames(): Promise<NitroDefinedName[]> {
    return this.call("getNames");
  }
  /** xlsx only: go to a name, A1 reference, range or `Sheet!ref`. Rejects `reference_invalid`, `bad_argument`, `no_document`. */
  goTo(target: string): Promise<NitroGoTo> {
    return this.call("goTo", target);
  }
  /** xlsx only: the references Go To lists above the names (last four, most recent first, session only). Rejects `no_document`. */
  recentGoTo(): Promise<string[]> {
    return this.call("recentGoTo");
  }
  /** xlsx only: Go To Special; resolves to the selected ranges as A1 strings. Rejects `no_cells`, `too_many_areas`, `bad_argument`, `no_document`. */
  goToSpecial(spec: NitroGoToSpecial): Promise<string[]> {
    return this.call("goToSpecial", spec);
  }
  /** docx only (#628): tracked changes as `schema: 1` data, in document order; works read-only. Rejects `no_document`, `unsupported`. */
  getRevisions(): Promise<NitroRevisions> {
    return this.call("getRevisions");
  }
  /** docx only: accept one change by its `getRevisions()` id, one undo step. Rejects `read_only`, `revision_not_found`, `revision_unresolvable`, `bad_argument`. */
  acceptRevision(id: string): Promise<void> {
    return this.call("acceptRevision", id);
  }
  /** docx only: reject one change by id, one undo step; same rejections as `acceptRevision`. */
  rejectRevision(id: string): Promise<void> {
    return this.call("rejectRevision", id);
  }
  /** docx only: accept every change, one undo step. Rejects `no_revisions` when there is none. */
  acceptAll(): Promise<void> {
    return this.call("acceptAll");
  }
  /** docx only: reject every change, one undo step. Rejects `no_revisions` when there is none. */
  rejectAll(): Promise<void> {
    return this.call("rejectAll");
  }
  getPosition(): NitroPosition {
    return this.call("getPosition");
  }
  setPosition(pos: NitroPositionInput): Promise<void> {
    return this.call("setPosition", pos);
  }
  reload(bytes: ArrayBuffer | Uint8Array, opts?: { keepPosition?: boolean; name?: string }): Promise<void> {
    return this.call("reload", bytes, opts);
  }
  // Host highlights (xlsx). Reject with `NITRO_NOT_READY` before the element is ready.
  async setHighlights(list: NitroHighlight[]): Promise<NitroHighlightsResult> {
    return this.hl("setHighlights")(list);
  }
  async addHighlights(list: NitroHighlight[]): Promise<NitroHighlightsResult> {
    return this.hl("addHighlights")(list);
  }
  async removeHighlight(id: string): Promise<boolean> {
    return this.hl("removeHighlight")(id);
  }
  async clearHighlights(): Promise<void> {
    return this.hl("clearHighlights")();
  }
  getHighlights(): NitroHighlight[] {
    return this.el?.getHighlights?.() ?? [];
  }
  async revealHighlight(id: string): Promise<boolean> {
    return this.hl("revealHighlight")(id);
  }
  private hl<K extends "setHighlights" | "addHighlights" | "removeHighlight" | "clearHighlights" | "revealHighlight">(
    name: K,
  ): NonNullable<NitroEl[K]> {
    const fn = this.el?.[name] as ((...a: unknown[]) => unknown) | undefined;
    if (!fn) throw this.fail(notReady());
    return fn.bind(this.el) as NonNullable<NitroEl[K]>;
  }
  /** True when the document has unsaved edits; false before load or in read-only mode. */
  isDirty(): boolean {
    return this.el?.dirty ?? false;
  }
  /** Start the slide show (pptx only). Rejects with `code: "unsupported_format"` on other formats. */
  async startSlideShow(opts?: { from?: number }): Promise<void> {
    const el = this.el;
    if (!el) throw this.fail(notReady());
    if (!el.startSlideShow) throw this.fail(notPptx("startSlideShow"));
    return el.startSlideShow(opts);
  }
  /** End the running slide show (pptx only). Rejects with `code: "unsupported_format"` on other formats. */
  async endSlideShow(): Promise<void> {
    const el = this.el;
    if (!el) throw this.fail(notReady());
    if (!el.endSlideShow) throw this.fail(notPptx("endSlideShow"));
    return el.endSlideShow();
  }
  /** docx only: comment threads in document order. Rejects `no_document`, or `unsupported_format` on xlsx/pptx. */
  getComments(): Promise<NitroComments> {
    return this.comment("getComments");
  }
  /** docx only, editable: add a comment on `range` or the selection. Rejects `read_only`, `bad_argument`, `comment_bad_range`, `no_document`. */
  addComment(opts: NitroAddCommentOptions): Promise<NitroComment> {
    return this.comment("addComment", opts);
  }
  /** docx only, editable: reply in the thread holding `id`. Rejects `comment_not_found`, `bad_argument`, `read_only`. */
  replyComment(id: string, text: string): Promise<NitroCommentReply> {
    return this.comment("replyComment", id, text);
  }
  /** docx only, editable: resolve (default) or reopen a thread. Rejects `comment_not_found`, `read_only`. */
  resolveComment(id: string, done?: boolean): Promise<NitroComment> {
    return this.comment("resolveComment", id, done);
  }
  /** docx only, editable: delete a comment, its replies and anchors. Rejects `comment_not_found`, `read_only`. */
  deleteComment(id: string): Promise<void> {
    return this.comment("deleteComment", id);
  }
  async applyEdit(spec: string | object): Promise<string> {
    const d = this.el?.document;
    if (!d?.applyEdit) throw this.fail(notReady());
    return d.applyEdit(typeof spec === "string" ? spec : JSON.stringify(spec));
  }

  // Missing on another format is `unsupported_format`; missing before the element loads is `NITRO_NOT_READY`.
  private async comment<K extends "getComments" | "addComment" | "replyComment" | "resolveComment" | "deleteComment">(
    name: K,
    ...args: Parameters<NonNullable<NitroEl[K]>>
  ): Promise<Awaited<ReturnType<NonNullable<NitroEl[K]>>>> {
    const el = this.el;
    const fn = el?.[name] as ((...a: unknown[]) => Promise<Awaited<ReturnType<NonNullable<NitroEl[K]>>>>) | undefined;
    if (!el || !fn) {
      if (el && el.tagName.toLowerCase() !== "nitro-docx") {
        throw this.fail(
          Object.assign(new Error(`NitroViewer: ${name} needs a .docx document`), { code: "unsupported_format" }),
        );
      }
      throw this.fail(notReady());
    }
    return fn.apply(el, args);
  }

  private call<K extends "save" | "getSelection" | "getContent" | "getRange" | "getNames" | "goTo" | "recentGoTo" | "goToSpecial" | "getRevisions" | "acceptRevision" | "rejectRevision" | "acceptAll" | "rejectAll" | "getPosition" | "setPosition" | "reload">(
    name: K,
    ...args: Parameters<NonNullable<NitroEl[K]>>
  ): ReturnType<NonNullable<NitroEl[K]>> {
    const fn = this.el?.[name] as ((...a: unknown[]) => ReturnType<NonNullable<NitroEl[K]>>) | undefined;
    if (!fn) throw this.fail(notReady());
    return fn.apply(this.el, args);
  }

  private fail(error: NitroViewerError): NitroViewerError {
    this.nitroError.emit(error);
    return error;
  }

  private close(): void {
    this.teardown?.();
    this.teardown = null;
  }

  private open(): void {
    this.close();
    const file = this.file;
    if (file == null) return;
    let cancelled = false;
    let el: NitroEl | null = null;
    const removers: Array<() => void> = [];
    this.teardown = () => {
      cancelled = true;
      this.sync?.dispose();
      this.sync = null;
      for (const r of removers) r();
      el?.remove();
      this.el = null;
      this.wrap.nativeElement.replaceChildren();
    };

    const reported = new WeakSet<object>();
    const report = (error: NitroViewerError) => {
      if (cancelled || reported.has(error)) return;
      reported.add(error);
      this.nitroError.emit(error);
    };
    const listen = <T>(type: string, fn: (detail: T) => void) => {
      const h = (ev: Event) => this.zone.run(() => fn((ev as CustomEvent<T>).detail));
      el!.addEventListener(type, h);
      removers.push(() => el?.removeEventListener(type, h));
    };

    // Loading and element wiring run outside Angular so WASM/worker chatter
    // does not trigger change detection; only emitted outputs re-enter the zone.
    this.zone.runOutsideAngular(async () => {
      const loader = await this.loaderImport();
      if (cancelled) return;
      loader.defineNitroXlsx();
      loader.defineNitroDocx();
      loader.defineNitroPptx();

      const { bytes, name } = await bytesFromFile(file, this.fileName, loader.checkInputSize);
      if (cancelled) return;
      const tag = FORMATS[name.slice(name.lastIndexOf(".") + 1).toLowerCase()];
      if (!tag) throw Object.assign(new Error(`unsupported format: ${name}`), { code: "NITRO_UNSUPPORTED_FORMAT" });

      el = document.createElement(tag) as NitroEl;
      el.setAttribute("mode", this.mode === "full" || this.mode === "view" ? this.mode : "embedded");
      el.setAttribute("readonly", this.editable ? "false" : "true");
      if (this.fileName) el.setAttribute("file-name", this.fileName);
      if (this.viewActions !== undefined) el.setAttribute("view-actions", viewActionsAttr(this.viewActions));
      if (this.gridlines === "show" || this.gridlines === "hide") el.setAttribute("gridlines", this.gridlines);
      if (this.headings === "show" || this.headings === "hide") el.setAttribute("headings", this.headings);
      if (this.contextMenu === "browser") el.setAttribute("contextmenu", "browser");
      if (this.toolbar === "plain") el.setAttribute("toolbar", "plain");
      if (this.theme !== undefined) el.theme = this.theme;
      if (this.spellcheck === false) el.setAttribute("spellcheck", "false");
      if (this.spellchecker) el.spellchecker = this.spellchecker;
      // Keep the element's own :host display; forcing block collapses the viewport (#598).
      el.style.height = "100%";
      el.style.minHeight = "320px";
      this.wrap.nativeElement.replaceChildren(el);
      this.el = el;
      this.syncExt();

      listen<{ phase: "download" | "init" | "parse" | "fonts" | "layout"; loaded: number; total: number }>("nitro-progress", (d) => this.nitroProgress.emit(d));
      listen<unknown>("nitro-load", () => this.nitroLoad.emit(el!));
      listen<Uint8Array>("nitro-save", (d) => d && this.nitroChange.emit(d));
      listen<NitroEditEvent>("nitro-edit", (d) => this.nitroEdit.emit(d));
      listen<NitroViewerError>("error", report);
      listen<{ dirty: boolean }>("nitro-change", (d) => this.nitroDirtyChange.emit(d.dirty));
      listen<{ href: string; text: string }>("nitro-hyperlink", (d) => this.nitroHyperlink.emit(d));
      listen<{ word: string; words: string[] }>("nitro-spell-add", (d) => this.nitroSpellAdd.emit(d));
      {
        const onCommand = (ev: Event) => this.zone.run(() => this.nitroCommand.emit(ev as CustomEvent<{ id: string; format: string }>));
        el.addEventListener("nitro-command", onCommand);
        removers.push(() => el?.removeEventListener("nitro-command", onCommand));
      }
      listen<NitroHighlightClickDetail>("nitro-highlight-click", (d) => this.nitroHighlightClick.emit(d));
      listen<NitroCommentChangeDetail>("nitro-comment-change", (d) => this.nitroCommentChange.emit(d));
      listen<NitroSlideShowDetail>("nitro-slideshow", (d) => this.nitroSlideShow.emit(d));
      listen<{ readonly: boolean }>("nitro-mode", (d) => this.nitroModeChange.emit(d));
      listen<NitroSelectionChangeDetail>("nitro-selectionchange", (d) => this.nitroSelectionChange.emit(d));
      listen<NitroCommandExecutedDetail>("nitro-commandexecuted", (d) => this.nitroCommandExecuted.emit(d));
      listen<NitroPaneDetail>("nitro-pane", (d) => this.nitroPaneChange.emit(d));
      listen<unknown>("nitro-request-edit", () => this.nitroRequestEdit.emit(el!));

      await el.loadBuffer(bytes, name);
      if (cancelled) return;
      await el.document?.tick?.();
      if (!cancelled) this.zone.run(() => this.nitroReady.emit(el!));
    }).catch((err) => {
      this.zone.run(() =>
        report(err instanceof Error ? err : Object.assign(new Error(String(err?.message || err)), { cause: err })),
      );
      if (!cancelled) console.error("NitroViewer:", err);
    });
  }
}
