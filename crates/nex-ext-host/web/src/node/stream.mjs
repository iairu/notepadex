// Node's streams, of the package `readable-stream`.

import stream from "readable-stream/lib/stream.js";

const web = Object.fromEntries(
  ["ReadableStream", "WritableStream", "TransformStream", "ByteLengthQueuingStrategy", "CountQueuingStrategy",
    "TextEncoderStream", "TextDecoderStream", "CompressionStream", "DecompressionStream", "ReadableStreamDefaultReader"]
    .map((name) => [name, globalThis[name]]),
);

const { Readable, Writable } = stream;
Readable.toWeb ??= (s) => {
  const chunks = s[Symbol.asyncIterator]();
  return new ReadableStream({
    async pull(c) {
      const { done, value } = await chunks.next();
      if (done) c.close();
      else c.enqueue(typeof value === "string" ? value : new Uint8Array(value));
    },
    cancel: (why) => void s.destroy(why),
  });
};
Readable.fromWeb ??= (s, options) => {
  async function* chunks() {
    const reader = s.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return;
      yield value;
    }
  }
  return Readable.from(chunks(), { objectMode: false, ...options });
};
Writable.toWeb ??= (s) =>
  new WritableStream({
    write: (chunk) => new Promise((ok, fail) => s.write(chunk, (err) => (err ? fail(err) : ok()))),
    close: () => new Promise((ok) => s.end(ok)),
    abort: (why) => void s.destroy(why),
  });

export { stream, web, Readable, Writable };
export const { Duplex, Transform, PassThrough } = stream;
