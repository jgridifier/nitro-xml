// SPDX-License-Identifier: MIT
// Shared site script: theme toggle (persisted), tab widgets, copy buttons, footer build stamp.
// Loaded synchronously in <head> so the saved theme is applied before first paint.
(function () {
  var KEY = "nitro-theme";
  var root = document.documentElement;
  var src = document.currentScript && document.currentScript.src;
  var siteRoot = src ? new URL("../", src) : null;

  var saved = null;
  try { saved = localStorage.getItem(KEY); } catch (e) { /* storage blocked: follow the OS setting */ }
  if (saved === "light" || saved === "dark") root.dataset.theme = saved;

  function effective() {
    return root.dataset.theme || (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
  }

  function ready() {
    // Theme toggle
    var btns = document.querySelectorAll(".theme-btn");
    function sync() { btns.forEach(function (b) { b.setAttribute("aria-pressed", String(effective() === "dark")); }); }
    btns.forEach(function (b) {
      b.addEventListener("click", function () {
        var next = effective() === "dark" ? "light" : "dark";
        root.dataset.theme = next;
        try { localStorage.setItem(KEY, next); } catch (e) { /* not persisted */ }
        sync();
      });
    });
    sync();

    // Tabs: [data-tabs] holds role=tab buttons whose aria-controls name the panels.
    document.querySelectorAll("[data-tabs]").forEach(function (list) {
      var tabs = Array.prototype.slice.call(list.querySelectorAll('[role="tab"]'));
      function select(tab, focus) {
        tabs.forEach(function (t) {
          var on = t === tab;
          t.setAttribute("aria-selected", String(on));
          t.tabIndex = on ? 0 : -1;
          var p = document.getElementById(t.getAttribute("aria-controls"));
          if (p) p.hidden = !on;
        });
        if (focus) tab.focus();
        list.dispatchEvent(new CustomEvent("tabchange", { detail: { tab: tab } }));
      }
      tabs.forEach(function (t, i) {
        t.addEventListener("click", function () { select(t); });
        t.addEventListener("keydown", function (e) {
          var d = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
          if (e.key === "Home") { e.preventDefault(); select(tabs[0], true); }
          else if (e.key === "End") { e.preventDefault(); select(tabs[tabs.length - 1], true); }
          else if (d) { e.preventDefault(); select(tabs[(i + d + tabs.length) % tabs.length], true); }
        });
      });
    });

    // Copy buttons: copies the visible <pre> inside the closest .code block.
    document.querySelectorAll("button[data-copy]").forEach(function (b) {
      var label = b.textContent;
      b.addEventListener("click", function () {
        var pre = b.closest(".code").querySelector('[role="tabpanel"]:not([hidden]) pre, pre');
        var text = pre.textContent.replace(/\n$/, "");
        var done = function (msg) { b.textContent = msg; setTimeout(function () { b.textContent = label; }, 1600); };
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(text).then(function () { done("Copied"); }, function () { done("Copy failed"); });
        } else {
          var r = document.createRange(); r.selectNodeContents(pre);
          var s = getSelection(); s.removeAllRanges(); s.addRange(r);
          done("Press Ctrl+C");
        }
      });
    });

    // Footer build stamp from demo/build.json (written by scripts/ci/pages.sh; absent in local previews).
    var stamps = document.querySelectorAll("[data-stamp]");
    if (stamps.length && siteRoot) {
      fetch(new URL("demo/build.json", siteRoot)).then(function (r) { return r.ok ? r.json() : null; }).then(function (b) {
        if (b && b.sha) stamps.forEach(function (s) { s.textContent = "Build " + b.sha + " · " + b.date; });
      }).catch(function () { /* stamp stays as the static text */ });
    }
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", ready); else ready();
})();
