// The port between a worker of the sandbox and the app (page.mjs):
//   { ask, op, args } from the worker gets { answer, ok } or { answer, err };
//   everything else is a message of its own kind.

/** `begin(port)` once the frame has sent the port. */
export function connect(begin) {
  self.onmessage = (event) => {
    self.onmessage = null;
    begin(new Port(event.ports[0]));
  };
}

class Port {
  constructor(port) {
    this.port = port;
    this.waiting = new Map();
    this.last = 0;
    port.onmessage = ({ data }) => {
      if (data.answer === undefined) return this.onmessage(data);
      const w = this.waiting.get(data.answer);
      this.waiting.delete(data.answer);
      if (data.err === undefined) w?.ok(data.ok);
      else w?.fail(new Error(data.err));
    };
  }

  post(message, transfer = []) {
    this.port.postMessage(message, transfer);
  }

  ask(op, ...args) {
    return new Promise((ok, fail) => {
      const ask = ++this.last;
      this.waiting.set(ask, { ok, fail });
      this.post({ ask, op, args });
    });
  }
}
