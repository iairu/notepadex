// What an XML schema (.xsd) lets an element have, for completion and hover.

const local = (name) => name?.slice(name.indexOf(":") + 1);
const attribute = (element, name) => element.attributes.find((a) => a.name === name)?.value;

/** `trees` are the schema and those it includes, as xml-tree.mjs reads them, with their `text`. */
export function schemaOf(trees) {
  const named = { element: new Map(), complexType: new Map(), simpleType: new Map(), group: new Map(), attributeGroup: new Map(), attribute: new Map() };
  const root = [];
  for (const { roots, text } of trees) {
    for (const schema of roots) {
      for (const node of schema.children) {
        const name = attribute(node, "name");
        node.text = text;
        const map = named[local(node.name)];
        if (map && name && !map.has(name)) map.set(name, node);
        if (local(node.name) === "element" && name) root.push(name);
      }
    }
  }
  const words = (node, text) => {
    const note = node.children.find((c) => local(c.name) === "annotation");
    const said = note?.children.filter((c) => local(c.name) === "documentation" && c.close !== undefined);
    return said?.map((d) => text.slice(d.open, d.close).replace(/\s+/g, " ").trim()).join("\n") ?? "";
  };
  const known = new WeakMap();
  /** `{ elements, attributes }` of a declaration or type. */
  function content(node) {
    const cached = known.get(node);
    if (cached) return cached;
    const made = { elements: new Map(), attributes: new Map() };
    known.set(node, made); // (a type may have itself inside)
    const { text } = node;
    const take = (other) => {
      if (!other) return;
      const { elements, attributes } = content(other);
      for (const [k, v] of elements) made.elements.set(k, v);
      for (const [k, v] of attributes) made.attributes.set(k, v);
    };
    const walk = (parent) => {
      for (const child of parent.children) {
        child.text = text;
        const name = attribute(child, "name"), ref = local(attribute(child, "ref"));
        switch (local(child.name)) {
          case "element": {
            const declared = ref ? named.element.get(ref) : child;
            if (declared) made.elements.set(name ?? ref, declared);
            break;
          }
          case "attribute":
            if (name ?? ref) made.attributes.set(name ?? ref, named.attribute.get(ref) ?? child);
            break;
          case "group":
          case "attributeGroup":
            take(named[local(child.name)].get(ref));
            break;
          case "extension":
          case "restriction":
            take(named.complexType.get(local(attribute(child, "base"))));
            walk(child);
            break;
          case "annotation":
            break;
          default:
            walk(child);
        }
      }
    };
    take(named.complexType.get(local(attribute(node, "type"))));
    walk(node);
    return made;
  }
  /** The declaration of an element, found from the root of the document down. */
  function declaration(element) {
    if (!element) return undefined;
    const above = declaration(element.parent);
    const name = local(element.name);
    return (above && content(above).elements.get(name)) ?? named.element.get(name);
  }
  const values = (node) => {
    const type = named.simpleType.get(local(attribute(node, "type"))) ?? node;
    const list = [];
    const walk = (n) => {
      for (const c of n.children) {
        if (local(c.name) === "enumeration") list.push(attribute(c, "value") ?? "");
        else walk(c);
      }
    };
    walk(type);
    return list.length || local(attribute(node, "type")) !== "boolean" ? list : ["true", "false"];
  };
  const about = (node) => ({
    documentation: words(node, node.text) || words(named.complexType.get(local(attribute(node, "type"))) ?? { children: [] }, node.text),
    required: attribute(node, "use") === "required",
  });
  return {
    /** The names of what may be in `parent`, or be the root, with `about`. */
    elements(parent) {
      const node = declaration(parent);
      if (!parent) return root.map((name) => ({ name, ...about(named.element.get(name)) }));
      return node ? [...content(node).elements].map(([name, n]) => ({ name, ...about(n) })) : [];
    },
    attributes(element) {
      const node = declaration(element);
      return node ? [...content(node).attributes].map(([name, n]) => ({ name, values: values(n), ...about(n) })) : [];
    },
    about(element) {
      const node = declaration(element);
      return node && about(node);
    },
  };
}
