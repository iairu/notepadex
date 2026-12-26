// Node's Buffer: the package `buffer`, and "base64url", which it lacks.

import * as base from "buffer/index.js";

const { Buffer } = base;
const isUrl = (e) => typeof e === "string" && e.toLowerCase() === "base64url";

const from = Buffer.from;
Buffer.from = function (value, encoding, length) {
  // (its base64 reads the other alphabet too)
  return from.call(this, value, isUrl(encoding) ? "base64" : encoding, length);
};
const { toString, write } = Buffer.prototype;
Buffer.prototype.toString = function (encoding, start, end) {
  if (!isUrl(encoding)) return toString.call(this, encoding, start, end);
  return toString.call(this, "base64", start, end).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
};
Buffer.prototype.write = function (...args) {
  return write.apply(this, args.map((a) => (isUrl(a) ? "base64" : a)));
};
const { isEncoding, byteLength } = Buffer;
Buffer.isEncoding = (e) => isUrl(e) || isEncoding(e);
Buffer.byteLength = (s, e) => byteLength(s, isUrl(e) ? "base64" : e);
Buffer.copyBytesFrom = (view, offset = 0, length = view.length - offset) => {
  const part = view.subarray(offset, offset + length);
  return Buffer.from(new Uint8Array(part.buffer, part.byteOffset, part.byteLength).slice().buffer);
};

export { Buffer };
export const module = {
  ...base,
  Buffer,
  Blob: globalThis.Blob,
  File: globalThis.File,
  atob: globalThis.atob?.bind(globalThis),
  btoa: globalThis.btoa?.bind(globalThis),
  constants: { MAX_LENGTH: 0x7fffffff, MAX_STRING_LENGTH: 0x1fffffe8 },
  isUtf8: (bytes) => {
    try {
      new TextDecoder("utf-8", { fatal: true }).decode(bytes);
      return true;
    } catch {
      return false;
    }
  },
  isAscii: (bytes) => new Uint8Array(bytes.buffer ?? bytes).every((b) => b < 128),
};
module.default = module;
