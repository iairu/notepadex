// Python: Ruff, compiled to WebAssembly. It formats, and checks the
// documents of a folder that is set up for it. It is downloaded for that,
// not when a Python file is opened.

import init, { PositionEncoding, Workspace } from "@astral-sh/ruff-wasm-web";
import wasm from "@astral-sh/ruff-wasm-web/ruff_wasm_bg.wasm";
import { serve, wholeRange } from "./server.mjs";
import { bytes } from "./wasm.mjs";

const NAMES = ["ruff.toml", ".ruff.toml", "pyproject.toml"];

/** The `[tool.ruff]` tables of a pyproject.toml as a ruff.toml. */
export function ownSettings(pyproject) {
  const lines = [];
  let ours = false;
  for (const line of pyproject.split(/\r?\n/)) {
    const table = /^\s*(\[\[?)\s*([^\]]+?)\s*(\]\]?)/.exec(line);
    if (table) {
      const [, open, name, close] = table;
      ours = /^tool\s*\.\s*ruff(\s*\.|$)/.test(name);
      const rest = name.replace(/^tool\s*\.\s*ruff\s*\.?\s*/, "");
      if (ours && rest) lines.push(`${open}${rest}${close}`);
    } else if (ours) lines.push(line);
  }
  return lines.some((l) => l.trim()) ? lines.join("\n") : undefined;
}

serve((host) => {
  let loading;
  /** Settings text -> its workspace. */
  const workspaces = new Map();
  let chosen = new Map();
  host.onFilesChanged = () => {
    chosen = new Map();
    host.checkAll();
  };

  /** The settings for a document: those of the closest folder that has some. */
  async function settings(document) {
    if (!host.root) return undefined;
    const folder = document.uri.slice(0, document.uri.lastIndexOf("/"));
    if (!chosen.has(folder)) chosen.set(folder, find(folder));
    return chosen.get(folder);
  }
  async function find(folder) {
    while (folder.startsWith(host.root)) {
      const { files } = await host.request("nex/read", { uris: NAMES.map((n) => `${folder}/${n}`) });
      for (const [i, file] of files.entries()) {
        const text = file && NAMES[i] === "pyproject.toml" ? ownSettings(file.text) : file?.text;
        if (text !== undefined) return text;
      }
      folder = folder.slice(0, folder.lastIndexOf("/"));
    }
    return undefined;
  }

  async function workspace(text = "") {
    loading ??= bytes(wasm).then((module_or_path) => init({ module_or_path }));
    await loading;
    if (!workspaces.has(text)) {
      let made;
      try {
        made = Workspace.fromToml(text, PositionEncoding.Utf16);
      } catch (err) {
        console.warn("NotepadEX language server ruff:", String(err?.message ?? err));
        made = Workspace.fromToml("", PositionEncoding.Utf16);
      }
      // (settings that are being written: one for each change)
      if (workspaces.size > 8) {
        for (const old of workspaces.values()) old.free();
        workspaces.clear();
      }
      workspaces.set(text, made);
    }
    return workspaces.get(text);
  }

  const place = ({ row, column }) => ({ line: row - 1, character: column - 1 });
  const range = (start, end) => ({ start: place(start), end: place(end) });
  const UNUSED = 1, DEPRECATED = 2;
  const checks = async (document) => {
    const text = await settings(document);
    return text === undefined ? [] : (await workspace(text)).check(document.getText());
  };
  const diagnostic = (d) => ({
    range: range(d.start_location, d.end_location),
    severity: d.code && d.code !== "invalid-syntax" ? 2 : 1,
    code: d.code ?? undefined,
    source: "Ruff",
    message: d.message,
    tags: d.tags?.map((t) => (t === "deprecated" ? DEPRECATED : UNUSED)),
  });

  return {
    capabilities: {
      documentFormattingProvider: true,
      codeActionProvider: { codeActionKinds: ["quickfix", "source.fixAll.ruff"] },
    },
    validate: async (document) => (await checks(document)).map(diagnostic),
    requests: {
      "textDocument/formatting": async (document) => {
        const old = document.getText();
        const newText = (await workspace(await settings(document))).format(old);
        return newText === old ? [] : [{ range: wholeRange(document), newText }];
      },
      "textDocument/codeAction": async (document, { range: at, context }) => {
        const wanted = (kind) => !context?.only || context.only.some((o) => kind === o || kind.startsWith(`${o}.`));
        const found = (await checks(document)).filter((d) => d.fix);
        const edits = (d) => d.fix.edits.map((e) => ({ range: range(e.location, e.end_location), newText: e.content ?? "" }));
        const before = (a, b) => a.line < b.line || (a.line === b.line && a.character <= b.character);
        const actions = [];
        if (wanted("quickfix")) {
          for (const d of found) {
            const r = range(d.start_location, d.end_location);
            if (!before(r.start, at.end) || !before(at.start, r.end)) continue;
            actions.push({
              title: `Ruff (${d.code}): ${d.fix.message ?? "Fix"}`,
              kind: "quickfix",
              diagnostics: [diagnostic(d)],
              edit: { changes: { [document.uri]: edits(d) } },
            });
          }
        }
        if (wanted("source.fixAll.ruff") && context?.only) {
          // one after the other, without those that touch what another has changed
          const all = [];
          for (const list of found.map(edits)) {
            const free = list.every((e) => all.every((o) => before(e.range.end, o.range.start) || before(o.range.end, e.range.start)));
            if (free) all.push(...list);
          }
          if (all.length) {
            actions.push({
              title: "Ruff: Fix all problems that it can",
              kind: "source.fixAll.ruff",
              edit: { changes: { [document.uri]: all } },
            });
          }
        }
        return actions;
      },
    },
  };
});
