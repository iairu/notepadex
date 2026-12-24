// What the scripts of a .http file see (crate::script): `client`,
// `request` and `response` as in the HTTP Client of the JetBrains IDEs.
// Runs in QuickJS on the desktop and in a worker in the web app. The value
// is a function: from what is known (an object) to what the scripts did
// (JSON).
(function (input) {
  "use strict";
  const evaluate = (0, eval);
  // in the web app: the scripts of a file do not get at the network or at
  // the documents the browser keeps
  for (const name of [
    "fetch", "XMLHttpRequest", "WebSocket", "WebSocketStream", "WebTransport", "EventSource",
    "indexedDB", "caches", "importScripts", "Worker", "SharedWorker", "BroadcastChannel",
    "Notification", "navigator", "cookieStore",
  ]) {
    for (let o = globalThis; o; o = Object.getPrototypeOf(o)) {
      try {
        delete o[name];
      } catch {}
    }
  }

  const out = { tests: [], log: [], error: null, globals: input.globals, variables: input.variables };
  const EXIT = {};
  const own = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
  const text = (v) => {
    if (typeof v === "string") return v;
    if (v instanceof Error) return `${v.name}: ${v.message}`;
    try {
      const s = JSON.stringify(v, null, 2);
      return s === undefined ? String(v) : s;
    } catch {
      return String(v);
    }
  };
  const log = (...args) => {
    if (out.log.length < 1000) out.log.push(args.map(text).join(" ").slice(0, 100000));
  };
  const describe = (e) => {
    const line = e && /(?:nex-script|<input>|<eval\w*>)[^:\n]*:(\d+)/.exec(String(e.stack || ""));
    const said = e instanceof Error ? (e.name === "Error" ? e.message : `${e.name}: ${e.message}`) : text(e);
    return line ? `${said} (line ${line[1]})` : said;
  };

  const store = (values) => ({
    get: (name) => (own(values, name) ? values[name] : null),
    set: (name, value) => {
      if (value === undefined || value === null) delete values[name];
      else values[String(name)] = typeof value === "bigint" ? String(value) : value;
    },
    isEmpty: () => Object.keys(values).length === 0,
    clear: (name) => {
      delete values[name];
    },
    clearAll: () => {
      for (const k of Object.keys(values)) delete values[k];
    },
  });
  const headers = (list) => {
    const same = (name) => list.filter(([n]) => n.toLowerCase() === String(name).toLowerCase());
    return {
      valueOf: (name) => (same(name).length ? same(name)[0][1] : null),
      valuesOf: (name) => same(name).map(([, v]) => v),
      all: () => list.map(([name, value]) => ({ name, getRawValue: () => value, tryGetSubstitutedValue: () => value, value })),
      findByName: (name) => {
        const value = same(name).length ? same(name)[0][1] : null;
        return value === null ? null : { name, getRawValue: () => value, tryGetSubstitutedValue: () => value, value };
      },
    };
  };

  const variables = store(out.variables);
  const globals = store(out.globals);
  const filled = (s) =>
    s.replace(/\{\{\s*([^{}\s$]+)\s*\}\}/g, (whole, name) => {
      for (const values of [out.variables, out.globals, input.known]) {
        if (own(values, name)) return typeof values[name] === "string" ? values[name] : JSON.stringify(values[name]);
      }
      return whole;
    });

  const client = {
    global: globals,
    test: (name, run) => {
      const test = { name: String(name), error: null };
      try {
        run();
      } catch (e) {
        if (e === EXIT) throw e;
        test.error = describe(e) || "failed";
      }
      if (out.tests.length < 10000) out.tests.push(test);
    },
    assert: (condition, message) => {
      if (!condition) throw new Error(message === undefined ? "The assertion is false" : text(message));
    },
    log,
    exit: () => {
      throw EXIT;
    },
  };
  const r = input.request;
  const request = {
    method: r.method,
    variables,
    environment: { get: (name) => (own(input.environment, name) ? input.environment[name] : null) },
    url: { getRaw: () => r.url, tryGetSubstituted: () => filled(r.url) },
    body: { getRaw: () => r.body, tryGetSubstituted: () => filled(r.body) },
    headers: headers(r.headers),
  };
  let response;
  if (input.response) {
    const a = input.response;
    const type = (a.headers.find(([n]) => n.toLowerCase() === "content-type") || ["", ""])[1];
    const charset = /charset="?([^";\s]+)/i.exec(type);
    let body = a.body;
    if (a.json) {
      try {
        body = JSON.parse(a.body);
      } catch {}
    }
    response = {
      status: a.status,
      headers: headers(a.headers),
      trailers: headers(a.trailers),
      contentType: { mimeType: type.split(";")[0].trim(), charset: charset ? charset[1] : "" },
      body,
      millis: a.millis,
      version: a.version,
      grpc: a.grpc,
      messages: a.messages,
    };
  }

  globalThis.console = { log, info: log, warn: log, error: log, debug: log };
  for (const { name, code, line } of input.scripts) {
    try {
      // line numbers as in the document
      const run = evaluate(
        "\n".repeat(line) + "(function (client, request, response) {" + code + "\n})\n//# sourceURL=nex-script",
      );
      run(client, request, response);
    } catch (e) {
      if (e === EXIT) break;
      out.error = (name ? `${name}: ` : "") + describe(e);
      break;
    }
  }
  return JSON.stringify(out);
})
