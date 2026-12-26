// The elements of an XML document and where they are. It reads broken
// documents too: whether one is right is libxml2's to say (xml.mjs).

const NAME = "[\\p{L}_:][\\p{L}\\p{N}_:.\\-·]*";
const TOKEN = new RegExp(
  `<!--[^]*?(?:-->|$)|<!\\[CDATA\\[[^]*?(?:\\]\\]>|$)|<\\?[^]*?(?:\\?>|$)|<!DOCTYPE(?:[^[>"']|"[^"]*"|'[^']*'|\\[[^]*?\\](?=\\s*>))*>?|<(/?)(${NAME})?`, "gu");
const ATTRIBUTE = new RegExp(`\\s+|(${NAME})(\\s*=\\s*("[^"<]*"?|'[^'<]*'?))?|/?>|[^]`, "yu");

/**
 * `{ roots, tags }`. An element is `{ name, start, open, close, end, parent,
 * children, attributes }`: `open` is the end of its first tag, and `close`
 * the start of its last one, if it has one. A tag is `{ element, closing,
 * start, name, end }` with `name` the offset of the name.
 */
export function read(text) {
  const roots = [], tags = [], stack = [];
  TOKEN.lastIndex = 0;
  for (let m = TOKEN.exec(text); m; m = TOKEN.exec(text)) {
    const start = m.index;
    if (m[1] === undefined) continue;
    const name = m[2] ?? "";
    if (m[1]) {
      const stop = text.indexOf(">", TOKEN.lastIndex);
      const next = text.indexOf("<", TOKEN.lastIndex);
      const end = stop < 0 || (next >= 0 && next < stop) ? TOKEN.lastIndex : stop + 1;
      const at = stack.findLastIndex((e) => e.name === name);
      let element;
      if (at >= 0) {
        // those inside that nothing closes end here
        for (const open of stack.splice(at)) {
          open.end = open.name === name && open === stack[at] ? end : start;
          element ??= open;
        }
        element.close = start;
        element.end = end;
      }
      tags.push({ element, closing: true, start, name: start + 2, end });
      TOKEN.lastIndex = end;
      continue;
    }
    const element = { name, start, open: 0, close: undefined, end: text.length, parent: stack.at(-1), children: [], attributes: [] };
    let at = TOKEN.lastIndex, empty = false;
    for (;;) {
      ATTRIBUTE.lastIndex = at;
      const a = ATTRIBUTE.exec(text);
      if (!a || a[0] === "<") break;
      at = ATTRIBUTE.lastIndex;
      if (a[0] === ">" || a[0] === "/>") {
        empty = a[0] === "/>";
        break;
      }
      if (a[1]) element.attributes.push({ name: a[1], start: a.index, end: at, value: a[3]?.replace(/^["']|["']$/g, "") });
    }
    element.open = at;
    tags.push({ element, closing: false, start, name: start + 1, end: at });
    (element.parent?.children ?? roots).push(element);
    if (empty) element.end = at;
    else stack.push(element);
    TOKEN.lastIndex = at;
  }
  return { roots, tags };
}

/** The deepest element with `offset` in it. */
export function elementAt({ roots }, offset) {
  let found, list = roots;
  for (;;) {
    const next = list.find((e) => e.start < offset && offset < e.end) ?? list.findLast((e) => e.start < offset && offset <= e.end && !e.close);
    if (!next) return found;
    found = next;
    list = next.children;
  }
}

/** The element that would be closed at `offset`: the last one still open there. */
export function openAt({ tags }, offset) {
  const stack = [];
  for (const { element, closing, start, end } of tags) {
    if (end > offset || start >= offset) break;
    if (closing) {
      const at = element ? stack.lastIndexOf(element) : -1;
      if (at >= 0) stack.length = at;
    } else if (element.end !== element.open || element.close !== undefined) stack.push(element);
  }
  return stack.at(-1);
}
