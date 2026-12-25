// NotepadEX Web Clipper: the page (or the selection) as Markdown.
//
// Injected into the tab when the user clips, never before. It defines
// globalThis.__nexMarkdown once:
//
//   extract(mode)  mode is "article", "page" or "selection"; returns
//                  { title, url, markdown, hasSelection }
//   preview()      { title, hasSelection } for the popup
//   toMarkdown(node, options)  the converter itself (tests use it)
//
// No libraries: the converter walks the DOM and writes CommonMark with
// GitHub's tables and strikethrough.
(() => {
  if (globalThis.__nexMarkdown) return;

  // Never part of a note.
  const SKIP = new Set([
    "SCRIPT", "STYLE", "NOSCRIPT", "TEMPLATE", "IFRAME", "OBJECT", "EMBED",
    "CANVAS", "BUTTON", "INPUT", "SELECT", "TEXTAREA", "OPTION", "DIALOG",
    "svg", "SVG", "LINK", "META", "HEAD",
  ]);
  // The page's furniture, left out of an article.
  const FURNITURE = new Set(["NAV", "ASIDE", "FOOTER", "FORM"]);
  const FURNITURE_ROLES = new Set([
    "navigation", "banner", "contentinfo", "complementary", "search", "dialog",
  ]);
  const BLOCKS = new Set([
    "ADDRESS", "ARTICLE", "ASIDE", "BLOCKQUOTE", "BODY", "DD", "DETAILS",
    "DIV", "DL", "DT", "FIELDSET", "FIGCAPTION", "FIGURE", "FOOTER", "FORM",
    "H1", "H2", "H3", "H4", "H5", "H6", "HEADER", "HR", "LI", "MAIN", "NAV",
    "OL", "P", "PRE", "SECTION", "SUMMARY", "TABLE", "UL",
  ]);

  const isElement = (n) => n && n.nodeType === 1;
  const tag = (n) => (n.tagName || "").toUpperCase();

  function hidden(el) {
    if (el.hidden || el.getAttribute("aria-hidden") === "true") return true;
    if (!el.isConnected || typeof getComputedStyle !== "function") return false;
    const style = getComputedStyle(el);
    return style.display === "none" || style.visibility === "hidden";
  }

  function furniture(el) {
    if (FURNITURE.has(tag(el))) return true;
    const role = el.getAttribute("role");
    return role !== null && FURNITURE_ROLES.has(role);
  }

  // Characters that would mean something in Markdown.
  function escapeText(text) {
    return text.replace(/([\\`*_[\]<>])/g, "\\$1");
  }

  // What would start a block at the start of a line: a heading, a quote,
  // a list item, a rule.
  function escapeLineStart(line) {
    return line
      .replace(/^(\s*)([#>+-])(?=\s|$)/, "$1\\$2")
      .replace(/^(\s*)(\d+)([.)])(?=\s)/, "$1$2\\$3")
      .replace(/^(\s*)(=+|-{3,})\s*$/, "$1\\$2");
  }

  function absolute(url) {
    if (!url) return "";
    try {
      return new URL(url, document.baseURI).href;
    } catch {
      return "";
    }
  }

  function linkTarget(url) {
    // spaces and parentheses would end the link
    return url.replace(/[\s()]/g, (c) => `%${c.charCodeAt(0).toString(16).padStart(2, "0").toUpperCase()}`);
  }

  // `code` with a fence longer than any run of backticks inside.
  function inlineCode(text) {
    const longest = Math.max(0, ...(text.match(/`+/g) || []).map((r) => r.length));
    const fence = "`".repeat(longest + 1);
    const pad = text.startsWith("`") || text.endsWith("`") ? " " : "";
    return fence + pad + text + pad + fence;
  }

  function codeLanguage(el) {
    for (const n of [el, el.querySelector && el.querySelector("code")]) {
      if (!n || !n.className || typeof n.className !== "string") continue;
      const m = n.className.match(/(?:^|\s)(?:language|lang|highlight-source)-([\w+#.-]+)/);
      if (m) return m[1];
    }
    return (el.getAttribute && el.getAttribute("data-lang")) || "";
  }

  function fenced(text, language) {
    const longest = Math.max(2, ...(text.match(/`+/g) || []).map((r) => r.length));
    const fence = "`".repeat(longest + 1);
    return `${fence}${language}\n${text.replace(/\n+$/, "")}\n${fence}`;
  }

  class Converter {
    constructor(options) {
      this.article = !!options.article;
    }

    // The Markdown of the children of `node`, as inline text.
    inline(node) {
      let out = "";
      for (const child of node.childNodes) out += this.inlineNode(child);
      return out;
    }

    inlineNode(node) {
      if (node.nodeType === 3) {
        return escapeText(node.nodeValue.replace(/\s+/g, " "));
      }
      if (!isElement(node) || SKIP.has(node.tagName) || SKIP.has(tag(node))) return "";
      if (hidden(node) || (this.article && furniture(node))) return "";
      const t = tag(node);
      if (BLOCKS.has(t)) return ` ${this.inline(node)} `;
      switch (t) {
        case "BR":
          return "\u0000BR\u0000";
        case "STRONG":
        case "B":
          return this.wrap(this.inline(node), "**");
        case "EM":
        case "I":
        case "CITE":
        case "DFN":
          return this.wrap(this.inline(node), "*");
        case "DEL":
        case "S":
        case "STRIKE":
          return this.wrap(this.inline(node), "~~");
        case "CODE":
        case "KBD":
        case "SAMP":
        case "TT": {
          const text = node.textContent.replace(/\s+/g, " ");
          return text.trim() ? inlineCode(text) : "";
        }
        case "A":
          return this.link(node);
        case "IMG":
          return this.image(node);
        case "PICTURE":
        case "VIDEO":
        case "AUDIO": {
          const img = node.querySelector("img");
          return img ? this.image(img) : "";
        }
        case "SUP":
          return `^${this.inline(node).trim()}^`.replace(/^\^\^$/, "");
        default:
          return this.inline(node);
      }
    }

    // **x** with the spaces kept outside the markers.
    wrap(text, marker) {
      const m = text.match(/^(\s*)([\s\S]*?)(\s*)$/);
      if (!m[2]) return text;
      return `${m[1]}${marker}${m[2]}${marker}${m[3]}`;
    }

    link(a) {
      const text = this.inline(a).trim();
      const raw = a.getAttribute("href") || "";
      if (!raw || raw.startsWith("#") || /^\s*javascript:/i.test(raw)) return text;
      const href = absolute(raw);
      if (!href) return text;
      if (!text) return "";
      const title = a.getAttribute("title");
      const t = title ? ` "${title.replace(/[\\"]/g, "\\$&")}"` : "";
      return `[${text}](${linkTarget(href)}${t})`;
    }

    image(img) {
      let src = img.currentSrc || img.getAttribute("src") || img.getAttribute("data-src") || "";
      if (src.startsWith("data:") && src.length > 4096) return "";
      src = src.startsWith("data:") ? src : absolute(src);
      if (!src) return "";
      const alt = (img.getAttribute("alt") || "").replace(/[\[\]\n]/g, " ").trim();
      return `![${alt}](${linkTarget(src)})`;
    }

    // Inline Markdown as finished lines: spaces collapsed, <br> kept.
    finish(text) {
      return text
        .replace(/[ \t]+/g, " ")
        .split("\u0000BR\u0000")
        .map((part) => part.trim())
        .join("  \n")
        .split("\n")
        .map(escapeLineStart)
        .join("\n")
        .trim();
    }

    // The blocks of `node`, as a list of Markdown blocks.
    blocks(node) {
      const out = [];
      let run = "";
      const flush = () => {
        const text = this.finish(run);
        if (text) out.push(text);
        run = "";
      };
      for (const child of node.childNodes) {
        if (child.nodeType === 3) {
          run += this.inlineNode(child);
          continue;
        }
        if (!isElement(child) || SKIP.has(child.tagName) || SKIP.has(tag(child))) continue;
        if (hidden(child) || (this.article && furniture(child))) continue;
        if (BLOCKS.has(tag(child))) {
          flush();
          out.push(...this.block(child));
        } else {
          run += this.inlineNode(child);
        }
      }
      flush();
      return out;
    }

    block(el) {
      const t = tag(el);
      switch (t) {
        case "H1":
        case "H2":
        case "H3":
        case "H4":
        case "H5":
        case "H6": {
          const text = this.finish(this.inline(el)).replace(/\s*\n\s*/g, " ");
          return text ? [`${"#".repeat(Number(t[1]))} ${text.replace(/^\\(?=[#>+-])/, "")}`] : [];
        }
        case "HR":
          return ["---"];
        case "PRE":
          return [fenced(el.textContent, codeLanguage(el))];
        case "BLOCKQUOTE": {
          const inner = this.blocks(el).join("\n\n");
          return inner ? [inner.split("\n").map((l) => (l ? `> ${l}` : ">")).join("\n")] : [];
        }
        case "UL":
        case "OL":
          return this.list(el);
        case "TABLE":
          return this.table(el);
        case "DT": {
          const text = this.finish(this.inline(el));
          return text ? [`**${text}**`] : [];
        }
        case "DD":
          return this.blocks(el).map((b) => b.replace(/^/gm, "  "));
        case "FIGCAPTION": {
          const text = this.finish(this.inline(el));
          return text ? [`*${text}*`] : [];
        }
        default:
          return this.blocks(el);
      }
    }

    list(el) {
      const ordered = tag(el) === "OL";
      let n = Number(el.getAttribute("start")) || 1;
      const items = [];
      for (const li of el.children) {
        if (tag(li) !== "LI" || hidden(li)) continue;
        let marker = ordered ? `${n++}.` : "-";
        const box = li.querySelector(":scope > input[type=checkbox], :scope > p > input[type=checkbox]");
        if (box) marker += box.checked ? " [x]" : " [ ]";
        // a nested list follows its item's text on the next line
        const body = this.blocks(li).reduce(
          (all, b) => (all ? all + (/^(?:-|\d+\.) /.test(b) ? "\n" : "\n\n") + b : b),
          "",
        );
        const pad = " ".repeat(marker.replace(/ \[.\]$/, "").length + 1);
        const lines = body.split("\n");
        items.push(
          `${marker} ${lines[0]}` +
            lines
              .slice(1)
              .map((l) => (l ? `\n${pad}${l}` : "\n"))
              .join(""),
        );
      }
      // a tight list: one block
      return items.length ? [items.join("\n")] : [];
    }

    cell(td) {
      return this.finish(this.inline(td))
        .replace(/\s*\n\s*/g, "<br>")
        // a "|" would end the cell. In `code` a backslash before it is not
        // escaped yet and would undo the one put here.
        .replace(/(\\*)\|/g, (_, slashes) => `${slashes}${slashes.length % 2 ? "\\" : ""}\\|`);
    }

    table(el) {
      const rows = [...el.querySelectorAll("tr")].filter((r) => r.closest("table") === el);
      if (!rows.length) return [];
      const grid = rows.map((r) => [...r.children].filter((c) => /^T[HD]$/.test(tag(c))));
      // a layout table (nested tables, one column): its text, as blocks
      if (el.querySelector("table") || grid.every((r) => r.length <= 1)) return this.blocks(el);
      const width = Math.max(...grid.map((r) => r.length));
      const line = (cells) => {
        const all = cells.map((c) => this.cell(c));
        while (all.length < width) all.push("");
        return `| ${all.join(" | ")} |`;
      };
      const out = [line(grid[0]), `|${" --- |".repeat(width)}`];
      for (const r of grid.slice(1)) out.push(line(r));
      const caption = el.querySelector("caption");
      const blocks = [out.join("\n")];
      if (caption) blocks.unshift(`*${this.finish(this.inline(caption))}*`);
      return blocks;
    }
  }

  function toMarkdown(node, options = {}) {
    const blocks = new Converter(options).blocks(node);
    return blocks
      .join("\n\n")
      .replace(/\n{3,}/g, "\n\n")
      .trim();
  }

  function meta(name) {
    const el = document.querySelector(`meta[property="${name}"], meta[name="${name}"]`);
    return el ? (el.getAttribute("content") || "").trim() : "";
  }

  function pageTitle() {
    return meta("og:title") || document.title.trim() || location.hostname;
  }

  // The element that holds the article: <article>, <main>, or the one
  // whose paragraphs have the most text.
  function articleRoot() {
    const textLength = (el) => (el.innerText || el.textContent || "").trim().length;
    const articles = [...document.querySelectorAll("article")].filter((a) => !hidden(a));
    if (articles.length) {
      return articles.reduce((best, a) => (textLength(a) > textLength(best) ? a : best));
    }
    const main = document.querySelector("main, [role=main]");
    if (main && textLength(main) > 200) return main;
    const scores = new Map();
    for (const p of document.querySelectorAll("p, pre, li")) {
      const len = (p.textContent || "").trim().length;
      if (len < 25) continue;
      const parent = p.parentElement;
      if (!parent) continue;
      scores.set(parent, (scores.get(parent) || 0) + len);
      const grand = parent.parentElement;
      if (grand) scores.set(grand, (scores.get(grand) || 0) + len / 2);
    }
    let best = document.body;
    let bestScore = 0;
    for (const [el, score] of scores) {
      if (score > bestScore) {
        best = el;
        bestScore = score;
      }
    }
    return best || document.body;
  }

  function selectionContainer() {
    const sel = getSelection();
    if (!sel || sel.isCollapsed || !sel.toString().trim()) return null;
    const box = document.createElement("div");
    for (let i = 0; i < sel.rangeCount; i++) {
      const range = sel.getRangeAt(i);
      let fragment = range.cloneContents();
      // a part of a code block or list keeps being one
      const anc = range.commonAncestorContainer;
      const el = isElement(anc) ? anc : anc.parentElement;
      const pre = el && el.closest("pre");
      // several items of one list: the cloned items, in that list
      const list = !pre && el && /^(UL|OL)$/.test(tag(el)) ? el : null;
      const wrapper = pre || list;
      if (wrapper) {
        const wrap = wrapper.cloneNode(false);
        wrap.appendChild(fragment);
        fragment = wrap;
      }
      box.appendChild(fragment);
    }
    return box;
  }

  function hasSelection() {
    const sel = getSelection();
    return !!sel && !sel.isCollapsed && !!sel.toString().trim();
  }

  function extract(mode) {
    let markdown;
    if (mode === "selection") {
      const box = selectionContainer();
      if (!box) throw new Error("Nothing is selected on the page");
      markdown = toMarkdown(box, {});
    } else if (mode === "page") {
      markdown = toMarkdown(document.body, {});
    } else {
      const root = articleRoot();
      markdown = toMarkdown(root, { article: true });
      // the title is usually outside the article: a heading of its own
      // is added by NotepadEX when the text has none
    }
    return {
      title: pageTitle(),
      url: location.href,
      markdown,
      hasSelection: hasSelection(),
    };
  }

  globalThis.__nexMarkdown = {
    extract,
    preview: () => ({ title: pageTitle(), hasSelection: hasSelection() }),
    toMarkdown,
  };
})();
