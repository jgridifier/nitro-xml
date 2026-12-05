import { jsx as _jsx } from "react/jsx-runtime";
import { useEffect, useRef, forwardRef, useImperativeHandle, } from "react";
function notReady() {
    return Object.assign(new Error("NitroViewer: not ready"), { code: "NITRO_NOT_READY" });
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
export const NitroViewer = forwardRef(function NitroViewer({ file, fileName, editable = false, theme, mode = "embedded", headers, fetch: fetchHook, spellcheck, spellchecker, onReady, onChange, onEdit, onError, onDirtyChange, onHyperlink, onSpellAdd, onModeChange, className, style, }, ref) {
    const wrapRef = useRef(null);
    const elRef = useRef(null);
    const onReadyRef = useRef(onReady);
    const onChangeRef = useRef(onChange);
    const onEditRef = useRef(onEdit);
    const onErrorRef = useRef(onError);
    const hookRef = useRef({ headers, fetch: fetchHook });
    hookRef.current = { headers, fetch: fetchHook };
    onEditRef.current = onEdit;
    const onDirtyChangeRef = useRef(onDirtyChange);
    const onHyperlinkRef = useRef(onHyperlink);
    const onModeChangeRef = useRef(onModeChange);
    const onSpellAddRef = useRef(onSpellAdd);
    const spellcheckRef = useRef(spellcheck);
    const spellcheckerRef = useRef(spellchecker);
    onSpellAddRef.current = onSpellAdd;
    spellcheckRef.current = spellcheck;
    spellcheckerRef.current = spellchecker;
    const editableRef = useRef(editable);
    const themeRef = useRef(theme);
    onDirtyChangeRef.current = onDirtyChange;
    onHyperlinkRef.current = onHyperlink;
    onModeChangeRef.current = onModeChange;
    editableRef.current = editable;
    themeRef.current = theme;
    onReadyRef.current = onReady;
    onChangeRef.current = onChange;
    onErrorRef.current = onError;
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
        return {
            get element() {
                return elRef.current;
            },
            save: () => call("save"),
            getSelection: () => call("getSelection"),
            getPosition: () => call("getPosition"),
            setPosition: (pos) => call("setPosition", pos),
            reload: (bytes, opts) => call("reload", bytes, opts),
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
        let onSave = null;
        let onSpell = null;
        const onEditEv = (ev) => onEditRef.current?.(ev.detail);
        const onDirty = (ev) => onDirtyChangeRef.current?.(ev.detail.dirty);
        const onLink = (ev) => onHyperlinkRef.current?.(ev.detail);
        const onMode = (ev) => onModeChangeRef.current?.(ev.detail);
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
            el.setAttribute("mode", mode === "full" ? "full" : "embedded");
            el.setAttribute("readonly", editableRef.current ? "false" : "true");
            if (themeRef.current !== undefined)
                el.theme = themeRef.current;
            if (spellcheckRef.current === false)
                el.setAttribute("spellcheck", "false");
            if (spellcheckerRef.current)
                el.spellchecker = spellcheckerRef.current;
            // Keep the element's own :host display (flex column for the editors);
            // forcing block collapses the .v viewport to height 0 (#598).
            el.style.height = "100%";
            el.style.minHeight = "320px";
            wrap.replaceChildren(el);
            elRef.current = el;
            onSave = (ev) => {
                const detail = ev.detail;
                if (detail)
                    onChangeRef.current?.(detail);
            };
            el.addEventListener("nitro-save", onSave);
            el.addEventListener("nitro-edit", onEditEv);
            el.addEventListener("error", onFailure);
            el.addEventListener("nitro-change", onDirty);
            el.addEventListener("nitro-hyperlink", onLink);
            el.addEventListener("nitro-mode", onMode);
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
            if (el) {
                el.removeEventListener("error", onFailure);
                el.removeEventListener("nitro-change", onDirty);
                el.removeEventListener("nitro-hyperlink", onLink);
                el.removeEventListener("nitro-mode", onMode);
                if (onSpell)
                    el.removeEventListener("nitro-spell-add", onSpell);
            }
            if (el && onSave)
                el.removeEventListener("nitro-save", onSave);
            try {
                el?.remove();
            }
            catch {
                /* ignore */
            }
            elRef.current = null;
            if (wrapRef.current)
                wrapRef.current.replaceChildren();
        };
    }, [file, fileName, mode]);
    return _jsx("div", { className: className, style: style, ref: wrapRef });
});
NitroViewer.displayName = "NitroViewer";
