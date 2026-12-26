// The files that the servers written for Node.js see: those of the opened
// folder, and what a server brings along. Nothing is written, and nothing
// outside of the folder can be read.

import { pathOf, uriOf } from "../project.mjs";

let project;
const own = new Map();

/** From now on `fs` has the files of `p` (project.mjs). */
export function mount(p) {
  project = p;
}
/** A file that the server itself comes with. */
export function bring(path, bytes) {
  own.set(path, bytes);
}

/** The URIs of the files of the opened folder. */
export const list = () => [...(project?.files.keys() ?? [])];

const missing = (path) => Object.assign(new Error(`ENOENT: no such file or directory, '${path}'`), { code: "ENOENT", path });
/** A path or a file URL as a path without `.` and `..`. */
function clean(path) {
  const text = path instanceof URL ? path.href : String(path);
  const parts = [];
  for (const part of (text.startsWith("file:") ? pathOf(text) : text).split("/")) {
    if (part === "..") parts.pop();
    else if (part && part !== ".") parts.push(part);
  }
  return `/${parts.join("/")}`;
}

function text(path, encoding) {
  const name = clean(path);
  const content = own.get(name) ?? project?.document(uriOf(name))?.getText();
  if (content === undefined) throw missing(name);
  const plain = typeof encoding === "string" || encoding?.encoding;
  if (typeof content === "string") return plain ? content : new TextEncoder().encode(content);
  return plain ? new TextDecoder().decode(content) : content;
}

/** The names in a folder. One around the opened folder is there, and shows nothing. */
function folder(name) {
  if (project && !project.host.root) {
    const inside = [...project.host.documents.keys()].map(pathOf).filter((p) => p.slice(0, p.lastIndexOf("/") + 1) === (name === "/" ? name : `${name}/`));
    if (inside.length) return new Map(inside.map((p) => [p.slice(p.lastIndexOf("/") + 1), false]));
  }
  const above = name === "/" || project?.host.root?.startsWith(`${uriOf(name)}/`);
  return project?.folders.get(uriOf(name)) ?? (above ? new Map() : undefined);
}
const isFile = (name) => own.has(name) || !!project?.has(uriOf(name));
export const existsSync = (path) => isFile(clean(path)) || !!folder(clean(path));

export function statSync(path) {
  const name = clean(path);
  const file = isFile(name);
  if (!file && !folder(name)) throw missing(name);
  return { isFile: () => file, isDirectory: () => !file, isSymbolicLink: () => false, size: 0, mode: 0o644, mtimeMs: 0 };
}

export function readdirSync(path, options) {
  const names = folder(clean(path));
  if (!names) throw missing(clean(path));
  const list = [...names].map(([name, isFolder]) => ({
    name: decodeURIComponent(name),
    isFile: () => !isFolder,
    isDirectory: () => isFolder,
    isSymbolicLink: () => false,
  }));
  return options?.withFileTypes ? list : list.map((e) => e.name);
}

export const readFileSync = text;
export const lstatSync = statSync;
export const realpathSync = clean;
export function accessSync(path) {
  statSync(path);
}
function refused() {
  throw Object.assign(new Error("EROFS: this file system can only be read"), { code: "EROFS" });
}
export { refused as writeFileSync, refused as mkdirSync, refused as unlinkSync, refused as rmSync };
export const constants = { F_OK: 0, R_OK: 4, W_OK: 2, X_OK: 1 };
