// Node's `http` and `https` for clients, over the app's `fetch`.

import EventEmitter from "events";
import { Buffer } from "./buffer.mjs";
import { Readable, Writable } from "./stream.mjs";

const STATUS_CODES = {
  200: "OK", 201: "Created", 202: "Accepted", 204: "No Content", 301: "Moved Permanently", 302: "Found", 304: "Not Modified",
  400: "Bad Request", 401: "Unauthorized", 403: "Forbidden", 404: "Not Found", 405: "Method Not Allowed", 409: "Conflict",
  422: "Unprocessable Entity", 429: "Too Many Requests", 500: "Internal Server Error", 502: "Bad Gateway", 503: "Service Unavailable",
};
const METHODS = ["DELETE", "GET", "HEAD", "OPTIONS", "PATCH", "POST", "PUT"];

export function makeHttp(fetch) {
  class IncomingMessage extends Readable {}
  class ServerResponse extends Writable {}
  class Agent {
    constructor(options) {
      this.options = options ?? {};
    }
    destroy() {}
  }

  class ClientRequest extends Writable {
    constructor(url, options, done) {
      const parts = [];
      super({
        write(chunk, encoding, next) {
          parts.push(typeof chunk === "string" ? Buffer.from(chunk, encoding) : chunk);
          next();
        },
        final: (next) => (this.#send(Buffer.concat(parts)), next()),
      });
      const o = { ...options };
      const port = o.port ? `:${o.port}` : "";
      const protocol = o.protocol ?? (o.port === 80 ? "http:" : "https:");
      this.url = url ? new URL(o.path ?? "", url).href : `${protocol}//${o.hostname ?? o.host ?? "localhost"}${port}${o.path ?? "/"}`;
      if (url && !o.path) this.url = String(url);
      this.method = (o.method ?? "GET").toUpperCase();
      this.path = new URL(this.url).pathname;
      this.headers = new Map();
      for (const [k, v] of Object.entries(o.headers ?? {})) this.setHeader(k, v);
      if (o.auth && !this.getHeader("authorization")) this.setHeader("Authorization", `Basic ${Buffer.from(o.auth).toString("base64")}`);
      this.ended = new AbortController();
      o.signal?.addEventListener("abort", () => this.destroy(o.signal.reason), { once: true });
      if (done) this.once("response", done);
    }
    setHeader(name, value) {
      this.headers.set(name.toLowerCase(), [name, String(value)]);
      return this;
    }
    getHeader(name) {
      return this.headers.get(name.toLowerCase())?.[1];
    }
    hasHeader(name) {
      return this.headers.has(name.toLowerCase());
    }
    removeHeader(name) {
      this.headers.delete(name.toLowerCase());
    }
    getHeaders() {
      return Object.fromEntries([...this.headers].map(([k, [, v]]) => [k, v]));
    }
    flushHeaders() {}
    setTimeout(ms, done) {
      if (done) this.once("timeout", done);
      return this;
    }
    setNoDelay() {}
    setSocketKeepAlive() {}
    abort() {
      this.destroy();
    }
    _destroy(err, done) {
      this.ended.abort();
      done(err);
    }
    async #send(body) {
      try {
        const response = await fetch(this.url, {
          method: this.method,
          headers: [...this.headers.values()],
          body: body.length ? new Uint8Array(body) : undefined,
          // (a browser does not say where a redirect goes)
          redirect: "follow",
          signal: this.ended.signal,
        });
        const bytes = Buffer.from(await response.arrayBuffer());
        const message = new IncomingMessage({
          read() {
            this.push(bytes.length ? bytes : null);
            if (bytes.length) this.push(null);
          },
        });
        Object.assign(message, {
          statusCode: response.status, statusMessage: response.statusText || (STATUS_CODES[response.status] ?? ""), httpVersion: "1.1",
          headers: Object.fromEntries(response.headers), rawHeaders: [...response.headers].flat(), url: this.url, method: this.method, complete: true,
          setTimeout: () => message,
        });
        this.res = message;
        if (!this.emit("response", message)) message.resume();
      } catch (err) {
        if (!this.ended.signal.aborted) this.destroy(Object.assign(err, { code: err.code ?? "ECONNREFUSED" }));
      }
    }
  }

  // (url, options, done), (url, done), (options, done)
  const request = (...args) => {
    const done = args.findLast((a) => typeof a === "function");
    const url = typeof args[0] === "string" || args[0] instanceof URL ? args.shift() : undefined;
    return new ClientRequest(url, typeof args[0] === "object" ? args[0] : undefined, done);
  };
  const createServer = () => {
    const s = new EventEmitter();
    s.listen = () => {
      const err = Object.assign(new Error("listen EACCES: a browser has no servers"), { code: "EACCES" });
      queueMicrotask(() => s.emit("error", err));
      return s;
    };
    s.close = (done) => (done && queueMicrotask(done), s);
    s.address = () => null;
    s.setTimeout = s.ref = s.unref = () => s;
    return s;
  };
  return {
    request,
    get: (...args) => {
      const r = request(...args);
      r.end();
      return r;
    },
    createServer, Server: EventEmitter, Agent, globalAgent: new Agent(), ClientRequest, IncomingMessage, ServerResponse, STATUS_CODES, METHODS,
    OutgoingMessage: Writable, maxHeaderSize: 16384, validateHeaderName() {}, validateHeaderValue() {},
  };
}
