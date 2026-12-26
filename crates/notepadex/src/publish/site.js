// The menu, the tree of notes, the search, boards and the graph of a website
// that NotepadEX made. It loads nothing but the files beside it, by script
// tags: pages opened from a folder can't fetch.
(() => {
  "use strict";
  const root = document.body.dataset.root;
  const here = document.body.dataset.page;
  const pages = window.nxPages || [];
  const get = (id) => document.getElementById(id);
  const make = (tag, props, ...inside) => {
    const e = Object.assign(document.createElement(tag), props);
    e.append(...inside);
    return e;
  };

  // ----- the menu of small screens
  const side = get("nx-side");
  const menu = get("nx-menu");
  const showMenu = (on) => {
    side.classList.toggle("nx-open", on);
    menu.setAttribute("aria-expanded", on);
  };
  menu.addEventListener("click", () => showMenu(!side.classList.contains("nx-open")));
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && side.classList.contains("nx-open")) {
      showMenu(false);
      menu.focus();
    }
  });

  // ----- the tree
  const top = { folders: new Map(), notes: [] };
  pages.forEach(([url, title, folder]) => {
    let at = top;
    for (const name of folder ? folder.split("/") : []) {
      if (!at.folders.has(name)) at.folders.set(name, { folders: new Map(), notes: [] });
      at = at.folders.get(name);
    }
    at.notes.push([url, title]);
  });
  const tree = (at) => {
    const list = make("ul");
    let holds = false;
    for (const [name, inside] of at.folders) {
      const [ul, current] = tree(inside);
      list.append(make("li", {}, make("details", { open: current }, make("summary", { textContent: name }), ul)));
      holds ||= current;
    }
    for (const [url, title] of at.notes) {
      const a = make("a", { href: root + url, textContent: title });
      if (url === here) {
        a.setAttribute("aria-current", "page");
        holds = true;
      }
      list.append(make("li", {}, a));
    }
    return [list, holds];
  };
  get("nx-tree").append(tree(top)[0]);
  const current = side.querySelector("#nx-tree [aria-current]");
  if (current) side.scrollTop = Math.max(0, current.offsetTop - side.clientHeight / 2);

  // ----- the search
  const query = get("nx-query");
  const found = get("nx-found");
  query.closest(".nx-search").hidden = false;
  // letters without their accents, one for one, so that places stay
  const fold = (s) =>
    Array.from(s, (c) => {
      const plain = c.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();
      return plain.length === c.length ? plain : c.toLowerCase().length === c.length ? c.toLowerCase() : c;
    }).join("");
  let notes = null;
  let loading = false;
  const load = () => {
    if (notes || loading) return;
    loading = true;
    const s = make("script", { src: root + "assets/search.js" });
    s.onload = () => {
      notes = window.nxText.map(([heads, tags, text], i) => ({
        url: pages[i][0],
        title: pages[i][1],
        text,
        inTitle: fold(pages[i][1]),
        inHeads: fold(heads),
        inTags: fold(tags),
        inText: fold(text),
      }));
      search();
    };
    s.onerror = () => {
      loading = false;
      found.replaceChildren(make("p", { textContent: "The search could not be loaded." }));
    };
    document.head.append(s);
  };
  const marked = (text, words) => {
    // text with the words found in it marked
    const low = fold(text);
    const out = [];
    let at = 0;
    while (at < text.length) {
      let next = -1;
      let len = 0;
      for (const w of words) {
        const i = low.indexOf(w, at);
        if (i >= 0 && (next < 0 || i < next || (i === next && w.length > len))) [next, len] = [i, w.length];
      }
      if (next < 0) break;
      out.push(text.slice(at, next), make("mark", { textContent: text.slice(next, next + len) }));
      at = next + len;
    }
    out.push(text.slice(at));
    return out;
  };
  let chosen = -1;
  const choose = (i) => {
    const all = found.querySelectorAll("a");
    all[chosen]?.classList.remove("nx-on");
    chosen = all.length ? (i + all.length) % all.length : -1;
    all[chosen]?.classList.add("nx-on");
    all[chosen]?.scrollIntoView({ block: "nearest" });
  };
  const search = () => {
    const words = fold(query.value).split(/\s+/).filter(Boolean);
    chosen = -1;
    found.hidden = !words.length;
    if (!words.length) return;
    if (!notes) {
      found.replaceChildren(make("p", { textContent: "Loading…" }));
      load();
      return;
    }
    const hits = [];
    for (const n of notes) {
      let score = 0;
      for (const w of words) {
        const tag = w.replace(/^#/, "");
        let s = 0;
        if (n.inTitle === w) s += 60;
        if (n.inTitle.includes(w)) s += n.inTitle.startsWith(w) ? 40 : 30;
        if (tag && n.inTags.split(" ").some((t) => t === tag || t.startsWith(tag + "/"))) s += 20;
        if (n.inHeads.includes(w)) s += 12;
        for (let i = n.inText.indexOf(w), k = 0; i >= 0 && k < 5; i = n.inText.indexOf(w, i + w.length), k++) s += 1;
        if (!s) {
          score = 0;
          break;
        }
        score += s;
      }
      if (score) hits.push([score, n]);
    }
    hits.sort((a, b) => b[0] - a[0]);
    const shown = hits.slice(0, 30).map(([, n]) => {
      const places = words.map((w) => n.inText.indexOf(w)).filter((i) => i >= 0);
      const at = places.length ? Math.max(0, Math.min(...places) - 50) : 0;
      const part = (at ? "…" : "") + n.text.slice(at, at + 170).replace(/\n/g, " ") + (n.text.length > at + 170 ? "…" : "");
      return make("a", { href: root + n.url }, make("b", {}, ...marked(n.title, words)), make("span", {}, ...marked(part, words)));
    });
    if (hits.length > shown.length) shown.push(make("p", { textContent: `and ${hits.length - shown.length} more` }));
    found.replaceChildren(...(shown.length ? shown : [make("p", { textContent: "No notes found." })]));
    found.scrollTop = 0;
  };
  let wait = 0;
  query.addEventListener("focus", load);
  query.addEventListener("input", () => {
    clearTimeout(wait);
    wait = setTimeout(search, 80);
  });
  query.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown") choose(chosen + 1);
    else if (e.key === "ArrowUp") choose(chosen < 0 ? -1 : chosen - 1);
    else if (e.key === "Enter") (found.querySelectorAll("a")[Math.max(chosen, 0)] || { click() {} }).click();
    else if (e.key === "Escape") found.hidden = true;
    else return;
    e.preventDefault();
  });
  document.addEventListener("click", (e) => {
    if (!e.target.closest(".nx-search")) found.hidden = true;
  });
  query.addEventListener("click", () => query.value && search());
  document.addEventListener("keydown", (e) => {
    const typing = e.target.closest?.("input, textarea, [contenteditable]");
    if (e.key === "/" && !typing && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      query.focus();
    }
  });

  // ----- boards: small enough to be seen whole, a double-click for full size
  for (const board of document.querySelectorAll(".nx-board")) {
    const cards = board.firstElementChild;
    const [w, h] = [cards.offsetWidth, cards.offsetHeight];
    let whole = true;
    const fit = () => {
      const zoom = whole ? Math.min(1, board.clientWidth / w) : 1;
      cards.style.transform = `scale(${zoom})`;
      cards.style.marginRight = `${w * (zoom - 1)}px`;
      cards.style.marginBottom = `${h * (zoom - 1)}px`;
    };
    fit();
    addEventListener("resize", fit);
    board.addEventListener("dblclick", (e) => {
      if (e.target.closest("a")) return;
      whole = !whole;
      fit();
    });
  }

  // ----- the graph
  const canvas = get("nx-graph");
  const graph = window.nxGraph;
  if (!canvas || !graph) return;
  const draw = canvas.getContext("2d");
  const near = graph.dots.map(() => new Set());
  for (const [a, b] of graph.lines) {
    near[a].add(b);
    near[b].add(a);
  }
  const dots = graph.dots.map(([x, y, hue], i) => ({ x, y, hue, r: 4 + Math.sqrt(near[i].size) * 1.8, title: pages[i][1] }));
  const view = { x: 0, y: 0, zoom: 1 };
  let over = -1;
  const size = () => [canvas.clientWidth, canvas.clientHeight];
  const place = (d) => {
    const [w, h] = size();
    return [(d.x - view.x) * view.zoom + w / 2, (d.y - view.y) * view.zoom + h / 2];
  };
  const radius = (d) => Math.max(2.5, d.r * Math.min(1.6, Math.sqrt(view.zoom)));
  const paint = () => {
    const [w, h] = size();
    const sharp = devicePixelRatio || 1;
    if (canvas.width !== Math.round(w * sharp) || canvas.height !== Math.round(h * sharp)) {
      canvas.width = Math.round(w * sharp);
      canvas.height = Math.round(h * sharp);
    }
    const style = getComputedStyle(canvas);
    const color = (name) => style.getPropertyValue(name).trim();
    const dark = matchMedia("(prefers-color-scheme: dark)").matches;
    draw.setTransform(sharp, 0, 0, sharp, 0, 0);
    draw.clearRect(0, 0, w, h);
    draw.lineWidth = 1;
    for (const on of over < 0 ? [false] : [false, true]) {
      draw.strokeStyle = color(on ? "--link" : "--soft");
      draw.globalAlpha = on ? 1 : over < 0 ? 0.45 : 0.15;
      draw.beginPath();
      for (const [a, b] of graph.lines) {
        if (on !== (over >= 0 && (a === over || b === over))) continue;
        draw.moveTo(...place(dots[a]));
        draw.lineTo(...place(dots[b]));
      }
      draw.stroke();
    }
    draw.font = `12px ${style.fontFamily}`;
    draw.textAlign = "center";
    draw.textBaseline = "top";
    const names = dots.length <= 40 ? 1 : Math.min(1, Math.max(0, (view.zoom - 0.8) / 0.5));
    dots.forEach((d, i) => {
      const [x, y] = place(d);
      if (x < -200 || y < -50 || x > w + 200 || y > h + 50) return;
      const lit = over < 0 || i === over || near[over].has(i);
      draw.globalAlpha = lit ? 1 : 0.2;
      draw.fillStyle = i === over ? color("--link") : d.hue === null ? color("--soft") : `hsl(${d.hue} ${dark ? "60% 70%" : "55% 45%"})`;
      draw.beginPath();
      draw.arc(x, y, radius(d), 0, 7);
      draw.fill();
      const name = over >= 0 && lit ? 1 : lit ? names : names * 0.2;
      if (name > 0) {
        draw.globalAlpha = name;
        draw.fillStyle = color("--text");
        const title = d.title.length > 36 ? d.title.slice(0, 36) + "…" : d.title;
        draw.fillText(title, x, y + radius(d) + 3);
      }
    });
    draw.globalAlpha = 1;
  };
  let asked = 0;
  const repaint = () => (asked ||= requestAnimationFrame(() => ((asked = 0), paint())));
  const fit = () => {
    if (!dots.length) return;
    const [w, h] = size();
    const range = (k) => [Math.min(...dots.map((d) => d[k])), Math.max(...dots.map((d) => d[k]))];
    const [[l, r], [t, b]] = [range("x"), range("y")];
    view.x = (l + r) / 2;
    view.y = (t + b) / 2;
    view.zoom = Math.min(2, (w - 120) / Math.max(60, r - l), (h - 80) / Math.max(60, b - t));
    view.zoom = Math.max(0.03, view.zoom);
  };
  const dotAt = (x, y) => {
    let best = -1;
    let far = Infinity;
    dots.forEach((d, i) => {
      const [dx, dy] = place(d);
      const away = Math.hypot(dx - x, dy - y) - radius(d);
      if (away < 6 && away < far) [best, far] = [i, away];
    });
    return best;
  };
  const zoomBy = (factor, x, y) => {
    const [w, h] = size();
    const zoom = Math.min(6, Math.max(0.03, view.zoom * factor));
    view.x += (x - w / 2) * (1 / view.zoom - 1 / zoom);
    view.y += (y - h / 2) * (1 / view.zoom - 1 / zoom);
    view.zoom = zoom;
    touched = true;
    repaint();
  };
  let touched = false;
  const held = new Map();
  let moved = 0;
  canvas.addEventListener("pointerdown", (e) => {
    canvas.setPointerCapture(e.pointerId);
    held.set(e.pointerId, [e.offsetX, e.offsetY]);
    if (held.size === 1) moved = 0;
  });
  canvas.addEventListener("pointermove", (e) => {
    const was = held.get(e.pointerId);
    const now = [e.offsetX, e.offsetY];
    if (!was) {
      const dot = dotAt(...now);
      canvas.style.cursor = dot < 0 ? "grab" : "pointer";
      if (dot !== over) {
        over = dot;
        repaint();
      }
      return;
    }
    if (held.size === 2) {
      // two fingers
      const other = [...held].find(([id]) => id !== e.pointerId)[1];
      const span = (p) => Math.max(1, Math.hypot(p[0] - other[0], p[1] - other[1]));
      zoomBy(span(now) / span(was), (now[0] + other[0]) / 2, (now[1] + other[1]) / 2);
      moved = 99;
    } else {
      moved += Math.hypot(now[0] - was[0], now[1] - was[1]);
      if (moved > 4) {
        view.x -= (now[0] - was[0]) / view.zoom;
        view.y -= (now[1] - was[1]) / view.zoom;
        touched = true;
        repaint();
      }
    }
    held.set(e.pointerId, now);
  });
  canvas.addEventListener("pointerup", (e) => {
    if (held.delete(e.pointerId) && moved <= 4) {
      const dot = dotAt(e.offsetX, e.offsetY);
      if (dot >= 0) location.href = root + pages[dot][0];
    }
  });
  canvas.addEventListener("pointercancel", (e) => held.delete(e.pointerId));
  canvas.addEventListener("pointerleave", () => {
    if (over >= 0) {
      over = -1;
      repaint();
    }
  });
  canvas.addEventListener("wheel", (e) => {
    e.preventDefault();
    zoomBy(Math.exp(-e.deltaY * (e.deltaMode ? 0.05 : 0.0015)), e.offsetX, e.offsetY);
  }, { passive: false });
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", repaint);
  new ResizeObserver(() => {
    if (!touched) fit();
    repaint();
  }).observe(canvas);
})();
