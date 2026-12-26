// The files of the opened folder for a program, which reads files at once:
// they are there before it starts, and follow what changes. The app lists
// and reads them (crates/nex-lsp/src/web_project.rs).

/** Files read with one question, and at most. */
const BATCH = 40;
const MOST_FILES = 4000;
const MOST_TEXT = 40 * 1024 * 1024;
/** Milliseconds: the program starts after this, whatever is there. */
const PATIENCE = 15_000;
/** After a change before the files are looked at again. */
const SETTLE = 300;

const pathOf = (uri) => decodeURIComponent(new URL(uri).pathname);
const depth = (uri) => uri.split("/").length;

export class Project {
  constructor(root, post) {
    this.root = root;
    this.post = post;
    this.answers = new Map();
    /** URI -> { stamp, text } */
    this.files = new Map();
    this.last = 0;
    this.onchange = undefined;
  }

  ask(method, params) {
    return new Promise((ok) => {
      const id = `project-${++this.last}`;
      this.answers.set(id, (result) => (this.answers.delete(id), ok(result ?? {})));
      this.post({ jsonrpc: "2.0", id, method, params });
    });
  }

  async load() {
    const patience = new Promise((ok) => setTimeout(ok, PATIENCE));
    await Promise.race([this.#refresh(), patience]);
  }

  texts() {
    return [...this.files].filter(([, f]) => f.text !== undefined).map(([uri, f]) => [pathOf(uri), f.text]);
  }

  changed() {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.#refresh().catch(() => {}), SETTLE);
  }

  async #refresh() {
    if (this.busy) {
      this.again = true;
      return;
    }
    this.busy = true;
    try {
      const { files = [] } = await this.ask("nex/files", { uri: this.root });
      const now = new Set(files.map((f) => f.uri));
      const changes = [];
      for (const [uri] of this.files) {
        if (now.has(uri)) continue;
        this.files.delete(uri);
        changes.push({ uri, path: pathOf(uri), kind: "deleted" });
      }
      // the settings of a project are nearer to its root than its sources
      const wanted = files
        .filter(({ uri, stamp }) => {
          const old = this.files.get(uri);
          return !old || (stamp !== null && old.stamp !== stamp);
        })
        .sort((a, b) => depth(a.uri) - depth(b.uri))
        .slice(0, Math.max(0, MOST_FILES - this.files.size));
      let size = 0;
      for (const f of this.files.values()) size += f.text?.length ?? 0;
      for (let i = 0; i < wanted.length && size < MOST_TEXT; i += BATCH) {
        const uris = wanted.slice(i, i + BATCH).map((f) => f.uri);
        const { files: read = [] } = await this.ask("nex/read", { uris });
        read.forEach((f, n) => {
          const old = this.files.get(uris[n]);
          this.files.set(uris[n], { stamp: f?.stamp ?? null, text: f?.text });
          size += f?.text?.length ?? 0;
          if (f && f.text !== old?.text) {
            changes.push({ uri: uris[n], path: pathOf(uris[n]), text: f.text, kind: old ? "changed" : "created" });
          }
        });
      }
      if (changes.length) this.onchange?.(changes);
    } finally {
      this.busy = false;
      if (this.again) {
        this.again = false;
        this.changed();
      }
    }
  }
}
