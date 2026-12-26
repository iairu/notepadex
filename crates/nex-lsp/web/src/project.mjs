// The files of the opened folder, as a server sees them. The editor lists
// and reads them (crates/nex-lsp/src/web_project.rs); this keeps them, and
// follows when they change.

import { TextDocument } from "vscode-languageserver-textdocument";

/** Files read with one question. */
const BATCH = 40;
/** Milliseconds after a change before the files are looked at again. */
const SETTLE = 300;
/** The longest a request waits for the files to be read. */
const PATIENCE = 8000;

export class Project {
  /**
   * `wanted(uri)` says which files are read; all are listed. `changed()` is
   * called after what is known has changed.
   */
  constructor(host, wanted, changed = () => {}) {
    this.host = host;
    this.wanted = wanted;
    this.changed = changed;
    /** URI -> `{ stamp, document }`, the document undefined if it was not read. */
    this.files = new Map();
    /** Folder URI -> name -> whether it is a folder. */
    this.folders = new Map();
    const earlier = host.onFilesChanged;
    let timer;
    host.onFilesChanged = () => {
      earlier?.();
      // nothing asked for yet: nothing to refresh
      if (!this.loading) return;
      clearTimeout(timer);
      timer = setTimeout(() => (this.loading = this.refresh()), SETTLE);
    };
  }

  /** Resolves once the files are known, or after a while. */
  async ready() {
    if (!this.host.root) return;
    this.loading ??= this.refresh();
    let timer;
    await Promise.race([
      this.loading.catch((err) => console.error("NotepadEX language server:", err)),
      new Promise((resolve) => (timer = setTimeout(resolve, PATIENCE))),
    ]);
    clearTimeout(timer);
  }

  async refresh() {
    const { files } = await this.host.request("nex/files", { uri: this.host.root });
    const known = new Map();
    const toRead = [];
    let different = files.length !== this.files.size;
    for (const { uri, stamp } of files) {
      const old = this.files.get(uri);
      different ||= !old;
      const read = this.wanted(uri);
      known.set(uri, old ?? { stamp: undefined, document: undefined });
      // (null: it was not read yet)
      if (read && (!old || old.stamp === undefined || (stamp !== null && old.stamp !== stamp))) {
        toRead.push(uri);
      }
    }
    this.files = known;
    if (different) this.listFolders();
    for (let i = 0; i < toRead.length; i += BATCH) {
      const uris = toRead.slice(i, i + BATCH);
      const answer = await this.host.request("nex/read", { uris });
      answer.files.forEach((f, n) => {
        const file = known.get(uris[n]);
        file.stamp = f?.stamp ?? null;
        if (f && f.text !== file.document?.getText()) {
          const version = (file.document?.version ?? 0) + 1;
          file.document = TextDocument.create(uris[n], languageOf(uris[n]), version, f.text);
          different = true;
        } else if (!f) {
          file.document = undefined;
        }
      });
    }
    if (different) this.changed();
  }

  listFolders() {
    this.folders = new Map();
    const add = (uri, isFolder) => {
      const slash = uri.lastIndexOf("/");
      const parent = uri.slice(0, slash);
      let names = this.folders.get(parent);
      if (!names) {
        this.folders.set(parent, (names = new Map()));
        if (parent.length > this.host.root.length) add(parent, true);
      }
      names.set(uri.slice(slash + 1), isFolder);
    };
    for (const uri of this.files.keys()) add(uri, false);
  }

  /** A file's text as a document: as it is in the editor, if it is open there. */
  document(uri) {
    return this.host.documents.get(uri) ?? this.files.get(uri)?.document;
  }

  /** The documents of the folder and those that are open. */
  *all() {
    yield* this.host.documents.values();
    for (const [uri, { document }] of this.files) {
      if (document && !this.host.documents.has(uri)) yield document;
    }
  }

  has(uri) {
    return this.files.has(uri) || this.host.documents.has(uri);
  }

  /** For the services of Visual Studio Code: what is where. */
  get fileSystem() {
    const UNKNOWN = 0, FILE = 1, FOLDER = 2;
    const bare = (uri) => uri.replace(/\/$/, "");
    return {
      stat: async (uri) => {
        await this.ready();
        const type = this.has(uri) ? FILE : this.folders.has(bare(uri)) ? FOLDER : UNKNOWN;
        return { type, ctime: -1, mtime: -1, size: -1 };
      },
      readDirectory: async (uri) => {
        await this.ready();
        const names = this.folders.get(bare(uri)) ?? [];
        return [...names].map(([name, folder]) => [decodeURIComponent(name), folder ? FOLDER : FILE]);
      },
    };
  }
}

/** The path in a file URI, and the URI of a path as the editor writes it (uri.rs). */
export const pathOf = (uri) => decodeURIComponent(uri.slice("file://".length));
export const uriOf = (path) =>
  `file://${encodeURIComponent(path).replace(/%2F/g, "/").replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`)}`;

/** The part of a URI after the last dot, in small letters. */
export const ending = (uri) => /\.([^./]+)$/.exec(uri)?.[1].toLowerCase() ?? "";

const LANGUAGES = {
  htm: "html", xhtml: "html", js: "javascript", mjs: "javascript", cjs: "javascript",
  jsx: "javascriptreact", ts: "typescript", mts: "typescript", cts: "typescript",
  tsx: "typescriptreact",
};
const languageOf = (uri) => LANGUAGES[ending(uri)] ?? ending(uri);
