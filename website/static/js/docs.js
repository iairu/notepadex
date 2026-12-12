// notepadex.com/docs: platform selector, search, table of contents and the mobile menu.
(function () {
  "use strict";
  var root = document.documentElement;
  root.classList.add("js");
  var KEY = "notepadex-docs-os";

  // ---- platform selector ----
  function guessOs() {
    var ua = navigator.userAgent || "";
    var p = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "";
    if (/android|iphone|ipad|ipod/i.test(ua) || (/mac/i.test(p) && navigator.maxTouchPoints > 1)) return "web";
    if (/mac/i.test(p)) return "mac";
    if (/win/i.test(p)) return "windows";
    if (/linux|x11|cros/i.test(p + ua)) return "linux";
    return "windows";
  }
  var stored = null;
  try { stored = localStorage.getItem(KEY); } catch (e) {}
  var current = stored || guessOs();

  function apply(os) {
    current = os;
    document.querySelectorAll("[data-os-group]").forEach(function (g) {
      var buttons = g.querySelectorAll(".os-tabs__bar button");
      var panels = g.querySelectorAll(".os-tabs__panel");
      var pick = 0;
      buttons.forEach(function (b, i) { if (b.dataset.os.split(" ").indexOf(os) >= 0) pick = i; });
      // A selector that has no panel for this platform keeps what it showed.
      var has = Array.prototype.some.call(buttons, function (b) { return b.dataset.os.split(" ").indexOf(os) >= 0; });
      if (!has && g.dataset.shown) pick = +g.dataset.shown;
      g.dataset.shown = pick;
      buttons.forEach(function (b, i) { b.setAttribute("aria-selected", String(i === pick)); b.tabIndex = i === pick ? 0 : -1; });
      panels.forEach(function (p, i) { p.hidden = i !== pick; });
    });
  }
  document.addEventListener("click", function (e) {
    var b = e.target.closest(".os-tabs__bar button");
    if (!b) return;
    var os = b.dataset.os.split(" ")[0];
    try { localStorage.setItem(KEY, os); } catch (err) {}
    var top = b.getBoundingClientRect().top;
    apply(os);
    // Keep the clicked selector where it was while others above it change height.
    window.scrollBy(0, b.getBoundingClientRect().top - top);
  });
  document.addEventListener("keydown", function (e) {
    var b = e.target.closest && e.target.closest(".os-tabs__bar button");
    if (!b || (e.key !== "ArrowRight" && e.key !== "ArrowLeft")) return;
    var all = Array.prototype.slice.call(b.parentNode.children);
    var n = all[(all.indexOf(b) + (e.key === "ArrowRight" ? 1 : all.length - 1)) % all.length];
    n.focus(); n.click();
  });
  apply(current);

  // ---- night and day ----
  document.querySelectorAll("[data-theme-toggle]").forEach(function (b) {
    b.addEventListener("click", function () {
      var t = root.dataset.theme === "day" ? "night" : "day";
      root.dataset.theme = t;
      try { localStorage.setItem("theme", t); } catch (e) {}
    });
  });

  // ---- mobile menu ----
  var navBtn = document.querySelector(".nav-btn"), side = document.getElementById("docs-nav");
  if (navBtn && side) navBtn.addEventListener("click", function () {
    var open = side.classList.toggle("open");
    navBtn.setAttribute("aria-expanded", String(open));
    document.body.style.overflow = open ? "hidden" : "";
  });

  // ---- table of contents: mark the section being read ----
  var tocLinks = Array.prototype.slice.call(document.querySelectorAll(".toc a"));
  if (tocLinks.length) {
    var heads = tocLinks.map(function (a) { return document.getElementById(a.getAttribute("href").slice(1)); });
    var tick = false;
    var mark = function () {
      tick = false;
      var cur = 0;
      var line = parseFloat(getComputedStyle(root).scrollPaddingTop) || 120;
      heads.forEach(function (h, i) { if (h && h.getBoundingClientRect().top <= line + 8) cur = i; });
      if (window.innerHeight + window.scrollY >= document.body.scrollHeight - 4) cur = heads.length - 1;
      tocLinks.forEach(function (a, i) { a.classList.toggle("on", i === cur); });
    };
    window.addEventListener("scroll", function () { if (!tick) { tick = true; requestAnimationFrame(mark); } }, { passive: true });
    mark();
  }

  // ---- search ----
  var dlg = document.getElementById("search"), input = document.getElementById("search-input"), out = document.getElementById("search-results");
  if (!dlg) return;
  var emptyHtml = out.innerHTML, index = null, hits = [], sel = 0, lastFocus = null;
  function load() {
    if (index) return Promise.resolve(index);
    return fetch((root.getAttribute("data-docs") || "/docs") + "/search-index.json").then(function (r) { return r.json(); }).then(function (d) {
      index = d.map(function (p) { p.lt = p.t.toLowerCase(); p.lx = p.x.toLowerCase(); p.lh = p.h.map(function (h) { return h[0].toLowerCase(); }); p.ld = p.d.toLowerCase(); return p; });
      return index;
    });
  }
  function open() {
    lastFocus = document.activeElement;
    dlg.hidden = false;
    document.body.style.overflow = "hidden";
    input.value = ""; out.innerHTML = emptyHtml;
    input.focus();
    load();
  }
  function close() {
    dlg.hidden = true;
    document.body.style.overflow = "";
    if (lastFocus) lastFocus.focus();
  }
  function escHtml(s) { return s.replace(/[&<>"]/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]; }); }
  function hl(text, terms) {
    var s = escHtml(text);
    terms.forEach(function (t) { if (t.length > 1) s = s.replace(new RegExp("(" + t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + ")", "ig"), "<mark>$1</mark>"); });
    return s;
  }
  function snippet(p, terms) {
    var at = -1;
    for (var i = 0; i < terms.length && at < 0; i++) at = p.lx.indexOf(terms[i]);
    if (at < 0) return p.d;
    var s = Math.max(0, at - 50), e = Math.min(p.x.length, at + 110);
    return (s > 0 ? "…" : "") + p.x.slice(s, e) + (e < p.x.length ? "…" : "");
  }
  function search(q) {
    var terms = q.toLowerCase().split(/\s+/).filter(Boolean);
    if (!terms.length) { out.innerHTML = emptyHtml; hits = []; return; }
    var res = [];
    index.forEach(function (p) {
      var score = 0, all = true;
      terms.forEach(function (t) {
        var s = 0;
        if (p.lt.indexOf(t) >= 0) s += p.lt.indexOf(t) === 0 ? 14 : 10;
        if (p.ld.indexOf(t) >= 0) s += 4;
        p.lh.forEach(function (h) { if (h.indexOf(t) >= 0) s += 3; });
        var c = 0, i = p.lx.indexOf(t);
        while (i >= 0 && c < 8) { c++; i = p.lx.indexOf(t, i + t.length); }
        s += c * 0.6;
        if (!s) all = false;
        score += s;
      });
      if (all && score) {
        var anchor = "";
        for (var h = 0; h < p.lh.length; h++) if (terms.every(function (t) { return p.lh[h].indexOf(t) >= 0; })) { anchor = "#" + p.h[h][1]; break; }
        res.push({ p: p, score: score, a: anchor });
      }
    });
    res.sort(function (a, b) { return b.score - a.score; });
    hits = res.slice(0, 12); sel = 0;
    if (!hits.length) { out.innerHTML = '<div class="search__empty"><p>' + (dlg.getAttribute("data-none") || "Nothing found for “{q}”.").replace("{q}", escHtml(q)) + '</p></div>'; return; }
    out.innerHTML = hits.map(function (h, i) {
      return '<a class="hit" role="option" id="hit' + i + '" aria-selected="' + (i === 0) + '" href="' + h.p.u + h.a + '"><small>' + escHtml(h.p.s) + '</small><b>' + hl(h.p.t, terms) + '</b><span>' + hl(snippet(h.p, terms), terms) + "</span></a>";
    }).join("");
  }
  function move(d) {
    if (!hits.length) return;
    var els = out.querySelectorAll(".hit");
    els[sel].setAttribute("aria-selected", "false");
    sel = (sel + d + hits.length) % hits.length;
    els[sel].setAttribute("aria-selected", "true");
    els[sel].scrollIntoView({ block: "nearest" });
  }
  input.addEventListener("input", function () { var q = input.value; load().then(function () { if (input.value === q) search(q); }); });
  input.addEventListener("keydown", function (e) {
    if (e.key === "ArrowDown") { e.preventDefault(); move(1); }
    else if (e.key === "ArrowUp") { e.preventDefault(); move(-1); }
    else if (e.key === "Enter" && hits.length) { e.preventDefault(); location.href = hits[sel].p.u + hits[sel].a; close(); }
  });
  document.querySelectorAll("[data-search-open]").forEach(function (b) { b.addEventListener("click", open); });
  dlg.addEventListener("click", function (e) { if (e.target.closest("[data-search-close]")) close(); if (e.target.closest(".hit, .search__quick a")) close(); });
  document.addEventListener("keydown", function (e) {
    var typing = /^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName) || e.target.isContentEditable;
    if ((e.key === "k" || e.key === "K") && (e.metaKey || e.ctrlKey)) { e.preventDefault(); dlg.hidden ? open() : close(); }
    else if (e.key === "/" && !typing && dlg.hidden) { e.preventDefault(); open(); }
    else if (e.key === "Escape" && !dlg.hidden) close();
  });
  if (/Mac|iPhone|iPad/.test(navigator.platform)) document.querySelectorAll(".search-btn kbd").forEach(function (k) { k.textContent = "⌘K"; });
  // ?q=… opens the search with that query (used by the WebSite SearchAction).
  var q = new URLSearchParams(location.search).get("q");
  if (q) { open(); input.value = q; load().then(function () { search(q); }); }
})();

// Language menu: close it on a click outside, on Escape, and when the other one opens.
(function () {
  var menus = document.querySelectorAll("details.lang");
  menus.forEach(function (d) {
    d.addEventListener("toggle", function () { if (d.open) menus.forEach(function (o) { if (o !== d) o.open = false; }); });
  });
  document.addEventListener("click", function (e) { menus.forEach(function (d) { if (d.open && !d.contains(e.target)) d.open = false; }); });
  document.addEventListener("keydown", function (e) {
    if (e.key !== "Escape") return;
    menus.forEach(function (d) { if (d.open) { d.open = false; d.querySelector("summary").focus(); } });
  });
})();
