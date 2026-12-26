// The worker that runs a program of an npm package: a language server (LSP)
// or a context server (MCP). The app's messages are JSON-RPC objects.

import "./node/first.mjs";
import { Buffer } from "./node/buffer.mjs";
import { framed, messages, startProgram } from "./node/main.mjs";
import { connect } from "./port.mjs";
import { Project } from "./project.mjs";

connect((port) => {
  let program;
  let project;
  const early = [];

  const send = (message) => {
    const text = JSON.stringify(message);
    program.stdin.push(program.lines ? Buffer.from(`${text}\n`) : framed(text));
  };
  const receive = (text) => {
    try {
      port.post({ message: JSON.parse(text) });
    } catch {
      // not JSON: something it printed
      port.post({ line: text.slice(0, 2000) });
    }
  };

  const fetchFor = async (url, init = {}) => {
    const request = init instanceof Request || !(url instanceof Request) ? undefined : url;
    const headers = [...new Headers(init.headers ?? request?.headers)];
    let body = init.body ?? (request && !["GET", "HEAD"].includes(request.method) ? await request.arrayBuffer() : undefined);
    if (body !== undefined && body !== null) {
      const plain = new Response(body);
      const type = plain.headers.get("content-type");
      if (type && !headers.some(([k]) => k.toLowerCase() === "content-type")) headers.push(["content-type", type]);
      body = new Uint8Array(await plain.arrayBuffer());
    }
    const signal = init.signal ?? request?.signal;
    signal?.throwIfAborted();
    const asked = port.ask("fetch", {
      method: (init.method ?? request?.method ?? "GET").toUpperCase(),
      url: String(request ? request.url : url),
      headers,
      body: body ?? undefined,
      follow: (init.redirect ?? "follow") === "follow",
      any: true,
    });
    const aborted = new Promise((_, fail) => signal?.addEventListener("abort", () => fail(signal.reason), { once: true }));
    const answer = await Promise.race([asked, aborted]);
    const response = new Response([101, 204, 205, 304].includes(answer.status) ? null : answer.body, {
      status: answer.status,
      headers: answer.headers,
    });
    Object.defineProperty(response, "url", { value: String(url) });
    return response;
  };

  port.onmessage = async ({ init, message }) => {
    if (message) {
      if (message.method === "nex/changed") project?.changed();
      else if (project?.answers.has(message.id) && !message.method) project.answers.get(message.id)(message.result);
      else if (program) send(message);
      else early.push(message);
      return;
    }
    const { units, home, argv, env, cwd, root, lines } = init;
    if (root) {
      project = new Project(root, (m) => port.post({ message: m }));
      await project.load();
    }
    let gone = false;
    const ended = (why) => {
      if (gone) return;
      gone = true;
      port.post({ ended: why || "it ended" });
    };
    const lsp = messages(receive);
    let rest = "";
    const write = (fd, chunk) => {
      if (fd !== 1) return port.post({ line: chunk.toString().trimEnd().slice(0, 2000) });
      if (!lines) return lsp(chunk);
      const all = (rest + chunk.toString()).split("\n");
      rest = all.pop();
      for (const line of all) if (line.trim()) receive(line);
    };
    const files = project ? project.texts() : [];
    const p = await startProgram({ units, home, argv, env, cwd, files }, { write, fetch: fetchFor, ended });
    self.addEventListener("error", (event) => {
      event.preventDefault();
      p.failed(event.error ?? event.message);
    });
    self.addEventListener("unhandledrejection", (event) => {
      event.preventDefault();
      p.rejected(event.reason);
    });
    if (project) {
      project.onchange = (changes) => {
        for (const { path, text } of changes) {
          if (text === undefined) p.disk.drop(path);
          else p.disk.place(path, text, Date.now());
        }
        const kinds = { created: 1, changed: 2, deleted: 3 };
        const list = changes.map(({ uri, kind }) => ({ uri, type: kinds[kind] }));
        send({ jsonrpc: "2.0", method: "workspace/didChangeWatchedFiles", params: { changes: list } });
      };
    }
    await p.run();
    program = Object.assign(p, { lines });
    for (const m of early.splice(0)) send(m);
  };
  port.post({ ready: true });
});
