<!-- SPDX-License-Identifier: MIT -->
<script>
  // SSR-safe Svelte 5 host for Nitro XML custom elements. Nothing here touches
  // `window` / `document` during server render: the loader and WASM are imported
  // inside `$effect`, which only runs in the browser.
  let {
    file,
    fileName,
    editable = false,
    theme,
    // `mode="view"` only: overflow menu actions; arrays are joined with `,`.
    viewActions,
    spellcheck = true,
    spellchecker,
    gridlines,
    headings,
    // "browser" keeps the browser's own right-click menu; none of Nitro's right-click menus open.
    contextMenu,
    // mode="full" only: "plain" keeps the element's small built-in toolbar in place of the Office ribbon.
    toolbar,
    // Extension API: declarative lists, diffed by `id`; registration errors reach `onError`.
    commands,
    contextItems,
    panes,
    activePane,
    hideCommands,
    disableCommands,
    mode = "embedded",
    onReady,
    onProgress,
    onLoad,
    onChange,
    onEdit,
    onError,
    onDirtyChange,
    onHyperlink,
    onSlideShow,
    onCommentChange,
    onCommand,
    onRequestEdit,
    onHighlightClick,
    onSpellAdd,
    onModeChange,
    onSelectionChange,
    onCommandExecuted,
    onPaneChange,
    class: className,
    style,
  } = $props();

  let wrap = $state.raw(null);
  /** Underlying `<nitro-xlsx|docx|pptx>` element, or null (read via `bind:this`). */
  let element = $state.raw(null);
  export { element };

  // `view-actions` is a comma list; an array from the caller is joined with `,`.
  const viewActionsAttr = (actions) => (typeof actions === "string" ? actions : actions.join(","));

  function notReady() {
    return Object.assign(new Error("NitroViewer: not ready"), { code: "NITRO_NOT_READY" });
  }

  function live(name) {
    const fn = element?.[name];
    if (!fn) {
      const error = notReady();
      onError?.(error);
      throw error;
    }
    return fn.bind(element);
  }

  export const save = () => live("save")();
  export const getSelection = () => live("getSelection")();
  /** Document as `schema: 1` data, with unsaved edits; read-only. Rejects `no_document`. */
  export const getContent = (opts) => live("getContent")(opts);
  /** xlsx only: values, formulas and number formats of a range; rejects `bad_range`, `unsupported` on docx/pptx. */
  export const getRange = (address, opts) => live("getRange")(address, opts);
  /** xlsx only: the visible defined names the Name Box and Go To list. Rejects `no_document`. */
  export const getNames = () => live("getNames")();
  /** xlsx only: go to a name, A1 reference, range or `Sheet!ref`. Rejects `reference_invalid`, `bad_argument`, `no_document`. */
  export const goTo = (target) => live("goTo")(target);
  /** xlsx only: the references Go To lists above the names (last four, most recent first, session only). Rejects `no_document`. */
  export const recentGoTo = () => live("recentGoTo")();
  /** xlsx only: Go To Special; resolves to the selected ranges as A1 strings. Rejects `no_cells`, `too_many_areas`, `bad_argument`, `no_document`. */
  export const goToSpecial = (spec) => live("goToSpecial")(spec);
  // Comment methods (docx): missing on another format is `unsupported_format`; missing before load is `NITRO_NOT_READY`.
  async function comment(name, ...args) {
    if (element && typeof element[name] !== "function" && element.tagName.toLowerCase() !== "nitro-docx") {
      throw Object.assign(new Error(`NitroViewer: ${name} needs a .docx document`), { code: "unsupported_format" });
    }
    return live(name)(...args);
  }
  /** docx only: comment threads in document order. Rejects `no_document`, or `unsupported_format` on xlsx/pptx. */
  export const getComments = () => comment("getComments");
  /** docx only, editable: add a comment on `range` or the selection. Rejects `read_only`, `bad_argument`, `comment_bad_range`, `no_document`. */
  export const addComment = (opts) => comment("addComment", opts);
  /** docx only, editable: reply in the thread holding `id`. Rejects `comment_not_found`, `bad_argument`, `read_only`. */
  export const replyComment = (id, text) => comment("replyComment", id, text);
  /** docx only, editable: resolve (default) or reopen a thread. Rejects `comment_not_found`, `read_only`. */
  export const resolveComment = (id, done) => comment("resolveComment", id, done);
  /** docx only, editable: delete a comment, its replies and anchors. Rejects `comment_not_found`, `read_only`. */
  export const deleteComment = (id) => comment("deleteComment", id);
  /** docx only (#628): tracked changes as `schema: 1` data, in document order; works read-only. Rejects `no_document`, `unsupported`. */
  export const getRevisions = () => live("getRevisions")();
  /** docx only: accept one change by its `getRevisions()` id, one undo step. Rejects `read_only`, `revision_not_found`, `revision_unresolvable`, `bad_argument`. */
  export const acceptRevision = (id) => live("acceptRevision")(id);
  /** docx only: reject one change by id, one undo step; same rejections as `acceptRevision`. */
  export const rejectRevision = (id) => live("rejectRevision")(id);
  /** docx only: accept every change, one undo step. Rejects `no_revisions` when there is none. */
  export const acceptAll = () => live("acceptAll")();
  /** docx only: reject every change, one undo step. Rejects `no_revisions` when there is none. */
  export const rejectAll = () => live("rejectAll")();
  export const getPosition = () => live("getPosition")();
  export const setPosition = (pos) => live("setPosition")(pos);
  export const reload = (bytes, opts) => live("reload")(bytes, opts);
  /** True when the document has unsaved edits; false before load or in read-only mode. */
  export const isDirty = () => element?.dirty ?? false;
  // Only `<nitro-pptx>` has slide show methods; other formats reject rather than no-op.
  async function slideShow(name, ...args) {
    if (!element) {
      const error = notReady();
      onError?.(error);
      throw error;
    }
    if (typeof element[name] !== "function") {
      throw Object.assign(new Error(`NitroViewer: ${name} needs a .pptx presentation`), { code: "unsupported_format" });
    }
    return element[name](...args);
  }
  export const startSlideShow = (opts) => slideShow("startSlideShow", opts);
  export const endSlideShow = () => slideShow("endSlideShow");
  // Host highlights (xlsx): a method the element lacks rejects like the other handle calls.
  export const setHighlights = (list) => live("setHighlights")(list);
  export const addHighlights = (list) => live("addHighlights")(list);
  export const removeHighlight = (id) => live("removeHighlight")(id);
  export const clearHighlights = () => live("clearHighlights")();
  export const getHighlights = () => element?.getHighlights?.() ?? [];
  export const revealHighlight = (id) => live("revealHighlight")(id);
  // Extension API (docs/extension-api.md). Built-in commands take no `args`.
  export const executeCommand = (id, args) => live("executeCommand")(id, args);
  export const queryCommandState = (id) => live("queryCommandState")(id);
  export const openPane = (id) => live("openPane")(id);
  export const closePane = (id) => live("closePane")(id);
  export async function applyEdit(spec) {
    const d = element?.document;
    if (!d?.applyEdit) throw notReady();
    return d.applyEdit(typeof spec === "string" ? spec : JSON.stringify(spec));
  }

  const extOf = (name) => {
    const i = name.lastIndexOf(".");
    return i >= 0 ? name.slice(i + 1).toLowerCase() : "";
  };
  function tagForName(name) {
    const e = extOf(name);
    if (["xlsx", "xlsm", "xltx", "xltm"].includes(e)) return "nitro-xlsx";
    if (["docx", "docm", "dotx", "dotm"].includes(e)) return "nitro-docx";
    if (["pptx", "pptm", "potx", "potm"].includes(e)) return "nitro-pptx";
    return null;
  }

  async function bytesFromFile(src, hint, checkSize) {
    if (typeof src === "string") {
      const res = await fetch(src);
      if (!res.ok) throw Object.assign(new Error(`fetch failed: ${res.status}`), { code: "NITRO_FETCH_FAILED" });
      checkSize(Number(res.headers.get("content-length")));
      const name = hint || src.split("?")[0]?.split("#")[0]?.split("/").pop() || "document.xlsx";
      return { bytes: await res.arrayBuffer(), name };
    }
    if (src instanceof Blob) {
      checkSize(src.size);
      return { bytes: await src.arrayBuffer(), name: hint || (src instanceof File ? src.name : "document.xlsx") };
    }
    checkSize(src.byteLength);
    const name = hint || "document.xlsx";
    if (src instanceof ArrayBuffer) return { bytes: src, name };
    const copy = new Uint8Array(src.byteLength);
    copy.set(src);
    return { bytes: copy.buffer, name };
  }

  // Live toggles change the existing element in place and never reopen it.
  $effect(() => {
    const on = editable;
    if (element && element.readonly === on) element.readonly = !on;
  });
  $effect(() => {
    const t = theme;
    if (element && t !== undefined) element.theme = t;
  });
  $effect(() => {
    const va = viewActions;
    if (!element) return;
    if (va === undefined) element.removeAttribute("view-actions");
    else element.setAttribute("view-actions", viewActionsAttr(va));
  });

  $effect(() => {
    const on = spellcheck;
    if (!element) return;
    if (on === false) element.setAttribute("spellcheck", "false");
    else element.removeAttribute("spellcheck");
    element._spellRefresh?.();
  });
  $effect(() => {
    const g = gridlines;
    if (!element) return;
    if (g === "show" || g === "hide") element.setAttribute("gridlines", g);
    else element.removeAttribute("gridlines");
  });
  $effect(() => {
    const h = headings;
    if (!element) return;
    if (h === "show" || h === "hide") element.setAttribute("headings", h);
    else element.removeAttribute("headings");
  });
  $effect(() => {
    const c = contextMenu;
    if (!element) return;
    if (c === "browser") element.setAttribute("contextmenu", "browser");
    else element.removeAttribute("contextmenu");
  });
  $effect(() => {
    const t = toolbar;
    if (!element) return;
    if (t === "plain") element.setAttribute("toolbar", "plain");
    else element.removeAttribute("toolbar");
  });
  // Extension API: the shared registrar is a lazy chunk, fetched only once a list is used.
  let sync = null;
  let syncEl = null;
  const dropSync = () => {
    sync?.dispose();
    sync = null;
    syncEl = null;
  };
  $effect(() => {
    const x = { commands, contextItems, panes, openPane: activePane, hide: hideCommands, disable: disableCommands };
    const el = element;
    if (syncEl && syncEl !== el) dropSync();
    const used = !!(x.commands?.length || x.contextItems?.length || x.panes?.length || x.hide?.length || x.disable?.length || x.openPane);
    if (!el || (!sync && !used)) return;
    (async () => {
      if (!sync) {
        const m = await import("nitro-xml/loader/lazy/ext-sync.js");
        if (element !== el || sync) return;
        syncEl = el;
        sync = m.createExtensionSync(el, (e) => onError?.(e));
      }
      if (element === el) sync.update(x);
    })().catch((e) => onError?.(e instanceof Error ? e : new Error(String(e))));
  });
  $effect(() => {
    const checker = spellchecker;
    if (!element) return;
    element.spellchecker = checker;
    element._spellRefresh?.();
  });

  $effect(() => {
    const src = file;
    const hint = fileName;
    const m = mode;
    if (src == null || !wrap) return undefined;
    const host = wrap;
    let cancelled = false;
    let el = null;
    const reported = new WeakSet();
    const report = (error) => {
      if (cancelled || reported.has(error)) return;
      reported.add(error);
      onError?.(error);
    };
    const onFailure = (ev) => report(ev.detail);
    const onSave = (ev) => {
      if (ev.detail) onChange?.(ev.detail);
    };
    const onEditEv = (ev) => onEdit?.(ev.detail);
    const onDirty = (ev) => onDirtyChange?.(ev.detail.dirty);
    const onLink = (ev) => onHyperlink?.(ev.detail);
    const onProgressEv = (ev) => onProgress?.(ev.detail);
    const onLoadEv = () => {
      if (el) onLoad?.(el);
    };
    const onCommandEv = (ev) => onCommand?.(ev);
    const onRequestEditEv = () => {
      if (el) onRequestEdit?.(el);
    };
    const onHlClick = (ev) => {
      if (ev.detail) onHighlightClick?.(ev.detail);
    };
    const onSlide = (ev) => onSlideShow?.(ev.detail);
    const onCommentEv = (ev) => onCommentChange?.(ev.detail);
    const onSpell = (ev) => onSpellAdd?.(ev.detail);
    const onMode = (ev) => onModeChange?.(ev.detail);
    const onSel = (ev) => onSelectionChange?.(ev.detail);
    const onExec = (ev) => onCommandExecuted?.(ev.detail);
    const onPane = (ev) => onPaneChange?.(ev.detail);

    (async () => {
      const loader = await import("nitro-xml/loader");
      if (cancelled) return;
      loader.defineNitroXlsx();
      loader.defineNitroDocx();
      loader.defineNitroPptx();

      const { bytes, name } = await bytesFromFile(src, hint, loader.checkInputSize);
      if (cancelled) return;
      const tag = tagForName(name);
      if (!tag) throw Object.assign(new Error(`unsupported format: ${name}`), { code: "NITRO_UNSUPPORTED_FORMAT" });

      el = document.createElement(tag);
      el.setAttribute("mode", m === "full" || m === "view" ? m : "embedded");
      el.setAttribute("readonly", editable ? "false" : "true");
      if (hint) el.setAttribute("file-name", hint);
      if (viewActions !== undefined) el.setAttribute("view-actions", viewActionsAttr(viewActions));
      if (theme !== undefined) el.theme = theme;
      if (spellcheck === false) el.setAttribute("spellcheck", "false");
      if (spellchecker) el.spellchecker = spellchecker;
      if (gridlines === "show" || gridlines === "hide") el.setAttribute("gridlines", gridlines);
      if (headings === "show" || headings === "hide") el.setAttribute("headings", headings);
      if (contextMenu === "browser") el.setAttribute("contextmenu", "browser");
      if (toolbar === "plain") el.setAttribute("toolbar", "plain");
      // Keep the element's own :host display; forcing block collapses the viewport (#598).
      el.style.height = "100%";
      el.style.minHeight = "320px";
      host.replaceChildren(el);
      element = el;
      el.addEventListener("nitro-save", onSave);
      el.addEventListener("nitro-edit", onEditEv);
      el.addEventListener("error", onFailure);
      el.addEventListener("nitro-change", onDirty);
      el.addEventListener("nitro-hyperlink", onLink);
      el.addEventListener("nitro-spell-add", onSpell);
      el.addEventListener("nitro-slideshow", onSlide);
      el.addEventListener("nitro-comment-change", onCommentEv);
      el.addEventListener("nitro-command", onCommandEv);
      el.addEventListener("nitro-request-edit", onRequestEditEv);
      el.addEventListener("nitro-highlight-click", onHlClick);
      el.addEventListener("nitro-progress", onProgressEv);
      el.addEventListener("nitro-load", onLoadEv);
      el.addEventListener("nitro-mode", onMode);
      el.addEventListener("nitro-selectionchange", onSel);
      el.addEventListener("nitro-commandexecuted", onExec);
      el.addEventListener("nitro-pane", onPane);

      await el.loadBuffer(bytes, name);
      if (cancelled) return;
      await el.document?.tick?.();
      if (!cancelled) onReady?.(el);
    })().catch((err) => {
      report(err);
      if (!cancelled) console.error("NitroViewer:", err);
    });

    return () => {
      cancelled = true;
      if (el) {
        el.removeEventListener("nitro-save", onSave);
        el.removeEventListener("nitro-edit", onEditEv);
        el.removeEventListener("error", onFailure);
        el.removeEventListener("nitro-change", onDirty);
        el.removeEventListener("nitro-hyperlink", onLink);
        el.removeEventListener("nitro-spell-add", onSpell);
        el.removeEventListener("nitro-slideshow", onSlide);
        el.removeEventListener("nitro-comment-change", onCommentEv);
        el.removeEventListener("nitro-command", onCommandEv);
        el.removeEventListener("nitro-request-edit", onRequestEditEv);
        el.removeEventListener("nitro-highlight-click", onHlClick);
        el.removeEventListener("nitro-progress", onProgressEv);
        el.removeEventListener("nitro-load", onLoadEv);
        el.removeEventListener("nitro-mode", onMode);
        el.removeEventListener("nitro-selectionchange", onSel);
        el.removeEventListener("nitro-commandexecuted", onExec);
        el.removeEventListener("nitro-pane", onPane);
        el.remove();
      }
      dropSync();
      element = null;
      host.replaceChildren();
    };
  });
</script>

<div class={className} {style} bind:this={wrap}></div>
