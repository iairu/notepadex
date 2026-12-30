// What a screen reader reads of the web app (src/a11y_web.rs): an element
// for each control and each line of the text, over the canvas and not to be
// seen. The pointer goes through them; a screen reader's own click does not.

const KEY = "notepadex:screen-reader";
const HIDDEN =
  "position:fixed;width:1px;height:1px;margin:-1px;padding:0;border:0;overflow:hidden;clip-path:inset(50%);white-space:nowrap";

let ask = () => {};
let page = null; // { box, tree, say: [two live regions], turn, elements }

function button(text, press) {
  const b = document.createElement("button");
  b.type = "button";
  b.textContent = text;
  b.style.cssText = HIDDEN;
  // whoever comes to it with the Tab key sees it
  b.addEventListener("focus", () => {
    b.style.cssText = "position:fixed;top:8px;left:8px;z-index:3;padding:8px 16px;font:inherit";
  });
  b.addEventListener("blur", () => (b.style.cssText = HIDDEN));
  b.addEventListener("click", press);
  return b;
}

function stored() {
  try {
    return localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
}

function store(on) {
  try {
    if (on) localStorage.setItem(KEY, "1");
    else localStorage.removeItem(KEY);
  } catch {
    /* no storage: it is asked again the next time */
  }
}

const canvas = () => document.getElementById("notepadex");

// The keyboard goes back to the app after a click of a screen reader.
function focusApp() {
  canvas()?.focus({ preventScroll: true });
}

export function start(deliver) {
  ask = deliver;
  const on = button("Turn on screen reader support", () => {
    store(true);
    turnOn();
    focusApp();
  });
  on.id = "screen-reader-on";
  document.body.prepend(on);
  if (stored()) turnOn();
}

function turnOn() {
  if (page) return;
  document.getElementById("screen-reader-on").hidden = true;
  const box = document.createElement("div");
  box.id = "screen-reader";
  const turn = button("Turn off screen reader support", () => {
    store(false);
    turnOff();
    focusApp();
  });
  const say = [0, 1].map(() => {
    const region = document.createElement("div");
    region.setAttribute("aria-live", "assertive");
    region.style.cssText = HIDDEN;
    return region;
  });
  const tree = document.createElement("div");
  tree.style.cssText = "position:fixed;inset:0;opacity:0;pointer-events:none;overflow:hidden";
  tree.addEventListener("click", onClick);
  box.append(turn, tree, ...say);
  document.body.prepend(box);
  page = { box, tree, say, said: 0, elements: new Map() };
  // the field that egui reads the keyboard from
  canvas()?.parentNode.querySelector("input[type=text]")?.setAttribute("aria-label", "NotepadEX");
  // it has the keyboard when no text does; its keys are the app's
  canvas()?.setAttribute("role", "application");
  canvas()?.setAttribute("aria-label", "NotepadEX");
  ask("on", "", "");
}

function turnOff() {
  page?.box.remove();
  page = null;
  canvas()?.removeAttribute("role");
  canvas()?.removeAttribute("aria-label");
  document.getElementById("screen-reader-on").hidden = false;
  ask("off", "", "");
}

function onClick(event) {
  event.preventDefault();
  const line = event.target.closest("[data-line]");
  const text = line?.closest("[data-document]");
  if (text) {
    ask("caret", text.dataset.id, line.dataset.id);
  } else {
    const control = event.target.closest("[data-click]");
    if (!control || control.getAttribute("aria-disabled") === "true") return;
    ask("click", control.dataset.id, "");
  }
  focusApp();
}

function attribute(element, name, value) {
  if (value === undefined || value === null || value === "") element.removeAttribute(name);
  else if (element.getAttribute(name) !== String(value)) element.setAttribute(name, value);
}

function tagOf(node) {
  if (node.line) return node.level ? `h${node.level}` : "div";
  return node.text !== undefined && node.role === undefined ? "span" : "div";
}

function describe(node, zoom, corner) {
  const tag = tagOf(node);
  let element = page.elements.get(node.id);
  if (!element || element.localName !== tag) {
    const made = document.createElement(tag);
    if (element) element.replaceWith(made);
    element = made;
    element.dataset.id = node.id;
    element.id = `a11y-${node.id}`;
    page.elements.set(node.id, element);
  }
  if (node.role === undefined) {
    // text: a line of a document, or a part of one
    if (node.line) element.dataset.line = "";
    if (node.line && !node.text) element.replaceChildren(document.createElement("br"));
    else element.textContent = node.text;
    // what is underlined on it
    attribute(element, "aria-description", node.description);
    attribute(element, "aria-invalid", node.invalid);
    return;
  }
  const doc = node.document;
  if (doc) element.dataset.document = "";
  else delete element.dataset.document;
  if (node.click) element.dataset.click = "";
  else delete element.dataset.click;
  attribute(element, "role", doc ? "document" : node.role);
  attribute(element, "aria-label", node.label);
  attribute(element, "aria-description", node.description);
  attribute(element, "aria-labelledby", node.labelledBy?.map((id) => `a11y-${id}`).join(" "));
  attribute(element, "aria-checked", node.checked);
  const selects = ["tab", "gridcell", "columnheader"].includes(node.role);
  attribute(element, "aria-selected", selects ? node.selected : undefined);
  attribute(element, "aria-rowcount", node.rows);
  attribute(element, "aria-colcount", node.columns);
  attribute(element, "aria-rowindex", node.row);
  attribute(element, "aria-colindex", node.column);
  attribute(element, "aria-posinset", node.position);
  attribute(element, "aria-sort", node.sort);
  attribute(element, "aria-current", node.role === "listitem" && node.selected ? "true" : undefined);
  attribute(element, "aria-expanded", node.expanded);
  attribute(element, "aria-disabled", node.disabled);
  attribute(element, "aria-hidden", node.hidden);
  attribute(element, "aria-modal", node.modal);
  attribute(element, "aria-readonly", node.role === "textbox" && !doc ? node.readOnly : undefined);
  attribute(element, "aria-multiline", node.role === "textbox" && !doc ? node.multiline : undefined);
  const [now, min, max] = node.range ?? [];
  attribute(element, "aria-valuenow", now);
  attribute(element, "aria-valuemin", min);
  attribute(element, "aria-valuemax", max);
  if (node.block) {
    // hundreds of lines: laid out by the browser when it needs them
    element.style.cssText = "content-visibility:auto;contain-intrinsic-size:auto 5000px";
  } else if (node.bounds) {
    const [x, y, w, h] = node.bounds.map((v) => v * zoom);
    element.style.cssText =
      `position:fixed;left:${corner.left + x}px;top:${corner.top + y}px;` +
      `width:${w}px;height:${h}px;overflow:hidden;white-space:pre`;
  }
}

function hang(node) {
  const element = page.elements.get(node.id);
  if (node.role === undefined) return;
  const children = (node.children ?? []).map((id) => page.elements.get(id)).filter(Boolean);
  if (!children.length) {
    if (element.textContent !== (node.text ?? "") || element.firstElementChild) {
      element.textContent = node.text ?? "";
    }
    return;
  }
  // only what is not in its place is moved: a screen reader keeps its place
  let at = element.firstChild;
  for (const child of children) {
    if (child === at) at = at.nextSibling;
    else element.insertBefore(child, at);
  }
  while (at) {
    const next = at.nextSibling;
    at.remove();
    at = next;
  }
}

export function update(json, zoom) {
  if (!page) return;
  const changes = JSON.parse(json);
  const corner = canvas().getBoundingClientRect();
  for (const node of changes.nodes) describe(node, zoom, corner);
  for (const node of changes.nodes) hang(node);
  for (const id of changes.gone) {
    page.elements.get(id)?.remove();
    page.elements.delete(id);
  }
  const root = page.elements.get(changes.root);
  if (root && root.parentNode !== page.tree) page.tree.replaceChildren(root);
  if (changes.say) {
    // the other region, so that the same words again are a change too
    page.say[page.said].textContent = "";
    page.said = 1 - page.said;
    page.say[page.said].textContent = changes.say;
  }
}
