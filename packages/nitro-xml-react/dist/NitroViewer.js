import { jsx as _jsx } from "react/jsx-runtime";
import { useEffect, useRef, forwardRef, useImperativeHandle, } from "react";
function notReady() {
    return Object.assign(new Error("NitroViewer: not ready"), { code: "NITRO_NOT_READY" });
}
// Only `<nitro-pptx>` has slide show methods; other formats reject rather than no-op.
function notPptx(method) {
    return Object.assign(new Error(`NitroViewer: ${method} needs a .pptx presentation`), {
        code: "unsupported_format",
    });
}
// `view-actions` is a comma list; an array from the caller is joined with `,`.
function viewActionsAttr(actions) {
    return typeof actions === "string" ? actions : actions.join(",");
}
function extOf(name) {
    const i = name.lastIndexOf(".");
    return i >= 0 ? name.slice(i + 1).toLowerCase() : "";
}
function tagForName(name) {
    const e = extOf(name);
    if (["xlsx", "xlsm", "xltx", "xltm"].includes(e))
        return "nitro-xlsx";
    if (["docx", "docm", "dotx", "dotm"].includes(e))
        return "nitro-docx";
    if (["pptx", "pptm", "potx", "potm"].includes(e))
        return "nitro-pptx";
    return null;
}
async function bytesFromFile(file, fileName, checkSize, request) {
    if (typeof file === "string") {
        const res = await (request ?? fetch)(file);
        if (!res.ok)
            throw new Error(`fetch failed: ${res.status}`);
        checkSize(Number(res.headers.get("content-length")));
        const name = fileName ||
            file.split("?")[0]?.split("#")[0]?.split("/").pop() ||
            "document.xlsx";
        return { bytes: await res.arrayBuffer(), name };
    }
    if (file instanceof Blob) {
        checkSize(file.size);
        const name = fileName || (file instanceof File ? file.name : "document.xlsx");
        return { bytes: await file.arrayBuffer(), name };
    }
    checkSize(file.byteLength);
    const name = fileName || "document.xlsx";
    if (file instanceof ArrayBuffer)
        return { bytes: file, name };
    const copy = new Uint8Array(file.byteLength);
    copy.set(file);
    return { bytes: copy.buffer, name };
}
/**
 * SSR-safe React host for Nitro XML custom elements.
 * Module evaluate does not touch `window` / `document`; custom elements and
 * WASM load only inside `useEffect` on the client.
 */
export const NitroViewer = forwardRef(function NitroViewer({ file, fileName, editable = false, theme, viewActions, mode = "embedded", ribbon, headers, fetch: fetchHook, spellcheck, spellchecker, gridlines, headings, contextMenu, toolbar, onReady, onProgress, onLoad, onChange, onEdit, onHighlightClick, onError, onCommand, commands, contextItems, panes, activePane, hideCommands, disableCommands, onSelectionChange, onCommandExecuted, onPaneChange, onDirtyChange, onHyperlink, onSpellAdd, onModeChange, onSlideShow, onCommentChange, onRequestEdit, className, style, }, ref) {
    const wrapRef = useRef(null);
    const elRef = useRef(null);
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
    const syncRef = useRef(null);
    // Called when the element is created and whenever a list changes; a no-op until a list is used.
    const syncExtRef = useRef(() => { });
    syncExtRef.current = () => {
        const el = elRef.current;
        const x = extRef.current;
        const used = !!(x.commands?.length || x.contextItems?.length || x.panes?.length || x.hide?.length || x.disable?.length || x.openPane);
        if (!el || (!syncRef.current && !used))
            return;
        (async () => {
            if (!syncRef.current) {
                const m = await import("nitro-xml/loader/lazy/ext-sync.js");
                if (elRef.current !== el || syncRef.current)
                    return;
                syncRef.current = m.createExtensionSync(el, (e) => onErrorRef.current?.(e));
            }
            if (elRef.current === el)
                syncRef.current.update(extRef.current);
        })().catch((e) => onErrorRef.current?.(e instanceof Error ? e : new Error(String(e))));
    };
    useImperativeHandle(ref, () => {
        const live = (name) => {
            const fn = elRef.current?.[name];
            if (!fn) {
                const error = notReady();
                onErrorRef.current?.(error);
                throw error;
            }
            return fn;
        };
        const call = (name, ...args) => live(name).apply(elRef.current, args);
        // Element-level rejections (`no_document`, ...) pass through unchanged.
        const slideShow = (name, opts) => {
            const el = elRef.current;
            if (!el) {
                const error = notReady();
                onErrorRef.current?.(error);
                return Promise.reject(error);
            }
            if (name === "startSlideShow") {
                if (!el.startSlideShow)
                    return Promise.reject(notPptx(name));
                return el.startSlideShow(opts);
            }
            if (!el.endSlideShow)
                return Promise.reject(notPptx(name));
            return el.endSlideShow();
        };
        // Comment methods exist on a loaded docx element only: missing on another format is
        // `unsupported_format`, missing on an element that is not loaded yet is `NITRO_NOT_READY`.
        const comment = (name, ...args) => {
            const el = elRef.current;
            const fn = el?.[name];
            if (!el || !fn) {
                const error = el && el.tagName.toLowerCase() !== "nitro-docx"
                    ? Object.assign(new Error(`NitroViewer: ${name} needs a .docx document`), { code: "unsupported_format" })
                    : notReady();
                onErrorRef.current?.(error);
                return Promise.reject(error);
            }
            return fn.apply(el, args);
        };
        return {
            get element() {
                return elRef.current;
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
            getHighlights: () => elRef.current?.getHighlights?.() ?? [],
            revealHighlight: (id) => call("revealHighlight", id),
            isDirty() {
                const el = elRef.current;
                return el?.dirty ?? false;
            },
            startSlideShow: (opts) => slideShow("startSlideShow", opts),
            endSlideShow: () => slideShow("endSlideShow"),
            async applyEdit(spec) {
                const el = elRef.current;
                const d = el?.document;
                if (!d?.applyEdit)
                    throw notReady();
                const s = typeof spec === "string" ? spec : JSON.stringify(spec);
                return d.applyEdit(s);
            },
        };
    });
    // Live toggles: change the existing element in place, never reopen.
    useEffect(() => {
        const el = elRef.current;
        if (el && el.readonly === editable)
            el.readonly = !editable;
    }, [editable]);
    useEffect(() => {
        const el = elRef.current;
        if (el && theme !== undefined)
            el.theme = theme;
    }, [theme]);
    useEffect(() => {
        const el = elRef.current;
        if (!el)
            return;
        if (viewActions === undefined)
            el.removeAttribute("view-actions");
        else
            el.setAttribute("view-actions", viewActionsAttr(viewActions));
    }, [viewActions]);
    useEffect(() => {
        const el = elRef.current;
        if (!el)
            return;
        if (spellcheck === false)
            el.setAttribute("spellcheck", "false");
        else
            el.removeAttribute("spellcheck");
        el._spellRefresh?.();
    }, [spellcheck]);
    useEffect(() => {
        const el = elRef.current;
        if (!el)
            return;
        if (gridlines === "show" || gridlines === "hide")
            el.setAttribute("gridlines", gridlines);
        else
            el.removeAttribute("gridlines");
    }, [gridlines]);
    useEffect(() => {
        const el = elRef.current;
        if (!el)
            return;
        if (contextMenu === "browser")
            el.setAttribute("contextmenu", "browser");
        else
            el.removeAttribute("contextmenu");
    }, [contextMenu]);
    useEffect(() => {
        const el = elRef.current;
        if (!el)
            return;
        if (toolbar === "plain")
            el.setAttribute("toolbar", "plain");
        else
            el.removeAttribute("toolbar");
    }, [toolbar]);
    useEffect(() => {
        const el = elRef.current;
        if (!el)
            return;
        if (headings === "show" || headings === "hide")
            el.setAttribute("headings", headings);
        else
            el.removeAttribute("headings");
    }, [headings]);
    useEffect(() => {
        const el = elRef.current;
        if (!el)
            return;
        el.spellchecker = spellchecker;
        el._spellRefresh?.();
    }, [spellchecker]);
    useEffect(() => {
        if (file == null)
            return undefined;
        let cancelled = false;
        let el = null;
        const reported = new WeakSet();
        const report = (error) => {
            if (cancelled || reported.has(error))
                return;
            reported.add(error);
            onErrorRef.current?.(error);
        };
        const onFailure = (ev) => report(ev.detail);
        const onProgressEv = (ev) => {
            if (!cancelled)
                onProgressRef.current?.(ev.detail);
        };
        const onLoadEv = () => {
            if (!cancelled && el)
                onLoadRef.current?.(el);
        };
        let onSave = null;
        let onCmd = null;
        let onSpell = null;
        const onEditEv = (ev) => onEditRef.current?.(ev.detail);
        const onDirty = (ev) => onDirtyChangeRef.current?.(ev.detail.dirty);
        const onHlClick = (ev) => {
            const detail = ev.detail;
            if (detail)
                onHighlightClickRef.current?.(detail);
        };
        const onLink = (ev) => onHyperlinkRef.current?.(ev.detail);
        const onMode = (ev) => onModeChangeRef.current?.(ev.detail);
        const onCommentEv = (ev) => onCommentChangeRef.current?.(ev.detail);
        const onSlide = (ev) => onSlideShowRef.current?.(ev.detail);
        const onRequestEditEv = () => {
            if (!cancelled && el)
                onRequestEditRef.current?.(el);
        };
        const onSelEv = (ev) => onSelectionChangeRef.current?.(ev.detail);
        const onExecEv = (ev) => onCommandExecutedRef.current?.(ev.detail);
        const onPaneEv = (ev) => onPaneChangeRef.current?.(ev.detail);
        (async () => {
            const wrap = wrapRef.current;
            if (!wrap || typeof document === "undefined")
                return;
            const loader = await import("nitro-xml/loader");
            if (cancelled)
                return;
            loader.defineNitroXlsx();
            loader.defineNitroDocx();
            loader.defineNitroPptx();
            let request;
            if (typeof file === "string" && (hookRef.current.headers || hookRef.current.fetch)) {
                const { makeRequest } = await import("nitro-xml/loader/lazy/request.js");
                request = makeRequest(hookRef.current);
            }
            const { bytes, name } = await bytesFromFile(file, fileName, loader.checkInputSize, request);
            if (cancelled)
                return;
            const tag = tagForName(name);
            if (!tag)
                throw new Error(`unsupported format: ${name}`);
            el = document.createElement(tag);
            el.setAttribute("mode", mode === "full" || mode === "view" ? mode : "embedded");
            el.setAttribute("readonly", editableRef.current ? "false" : "true");
            if (fileName)
                el.setAttribute("file-name", fileName);
            if (viewActionsRef.current !== undefined)
                el.setAttribute("view-actions", viewActionsAttr(viewActionsRef.current));
            if (themeRef.current !== undefined)
                el.theme = themeRef.current;
            if (spellcheckRef.current === false)
                el.setAttribute("spellcheck", "false");
            if (gridlinesRef.current === "show" || gridlinesRef.current === "hide")
                el.setAttribute("gridlines", gridlinesRef.current);
            if (headingsRef.current === "show" || headingsRef.current === "hide")
                el.setAttribute("headings", headingsRef.current);
            if (contextMenuRef.current === "browser")
                el.setAttribute("contextmenu", "browser");
            if (toolbarRef.current === "plain")
                el.setAttribute("toolbar", "plain");
            if (spellcheckerRef.current)
                el.spellchecker = spellcheckerRef.current;
            // Keep the element's own :host display (flex column for the editors);
            // forcing block collapses the .v viewport to height 0 (#598).
            el.style.height = "100%";
            el.style.minHeight = "320px";
            // Apply ribbon config before loadBuffer so the pre-load setter captures it.
            if (ribbon != null) {
                el.ribbon = ribbon;
            }
            wrap.replaceChildren(el);
            elRef.current = el;
            syncExtRef.current();
            onSave = (ev) => {
                const detail = ev.detail;
                if (detail)
                    onChangeRef.current?.(detail);
            };
            onCmd = (ev) => onCommandRef.current?.(ev);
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
            onSpell = (ev) => {
                onSpellAddRef.current?.(ev.detail);
            };
            el.addEventListener("nitro-spell-add", onSpell);
            const viewer = el;
            await viewer.loadBuffer(bytes, name);
            if (cancelled)
                return;
            await viewer.document?.tick?.();
            if (!cancelled)
                onReadyRef.current?.(el);
        })().catch((err) => {
            report(err instanceof Error ? err : Object.assign(new Error(String(err?.message || err)), { cause: err }, err));
            if (!cancelled)
                console.error("NitroViewer:", err);
        });
        return () => {
            cancelled = true;
            if (el)
                el.removeEventListener("error", onFailure);
            if (el)
                el.removeEventListener("nitro-edit", onEditEv);
            if (el)
                el.removeEventListener("nitro-highlight-click", onHlClick);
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
                if (onSpell)
                    el.removeEventListener("nitro-spell-add", onSpell);
            }
            if (el && onSave)
                el.removeEventListener("nitro-save", onSave);
            if (el && onCmd)
                el.removeEventListener("nitro-command", onCmd);
            try {
                el?.remove();
            }
            catch {
                /* ignore */
            }
            syncRef.current?.dispose();
            syncRef.current = null;
            elRef.current = null;
            if (wrapRef.current)
                wrapRef.current.replaceChildren();
        };
    }, [file, fileName, mode]);
    // Extension API: register, diff and dispose through the shared lazy helper (fetched only once a list is used).
    useEffect(() => {
        syncExtRef.current();
    }, [commands, contextItems, panes, activePane, hideCommands, disableCommands]);
    // Keep ribbon config in sync without remounting when it changes.
    useEffect(() => {
        const el = elRef.current;
        if (!el)
            return;
        el.ribbon = ribbon ?? null;
    }, [ribbon]);
    return _jsx("div", { className: className, style: style, ref: wrapRef });
});
NitroViewer.displayName = "NitroViewer";
