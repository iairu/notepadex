// Tables that a page's own script draws, written into the page when the site is
// built. The crawlers of most AI assistants run no scripts, and without this
// they would find the comparison page empty. In a browser the script still
// runs, and draws the same again with its filters and buttons.

import vm from "node:vm";

/** `html` with what its inline scripts put into the empty elements `ids`. */
export function prerender(html, ids, name) {
  const elements = new Map();
  const element = (id) => {
    if (!elements.has(id)) elements.set(id, { innerHTML: "", textContent: "", value: "", addEventListener() {} });
    return elements.get(id);
  };
  const document = { getElementById: element, querySelectorAll: () => [] };
  for (const [, code] of html.matchAll(/<script>([\s\S]*?)<\/script>/g)) vm.runInNewContext(code, { document }, { filename: name });
  for (const id of ids) {
    const drawn = element(id).innerHTML || element(id).textContent;
    const empty = new RegExp(`(<(\\w+)[^>]*\\sid="${id}"[^>]*>)(</\\2>)`);
    if (!drawn || !empty.test(html)) throw new Error(`${name}: nothing to write into #${id}`);
    html = html.replace(empty, (m, open, tag, close) => open + drawn + close);
  }
  return html;
}
