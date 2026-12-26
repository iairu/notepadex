// Unpacks what an extension downloads: [path, bytes] of each file, or one
// with an empty path for a single file.

/** What an archive may hold when it is unpacked. */
const MOST = 300 * 1024 * 1024;

export async function inflate(bytes, format = "gzip") {
  const reader = new Blob([bytes]).stream().pipeThrough(new DecompressionStream(format)).getReader();
  const parts = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.length;
    if (size > MOST) {
      await reader.cancel();
      throw new Error("the archive is too large for the browser");
    }
    parts.push(value);
  }
  const out = new Uint8Array(size);
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

// A path that stays inside: null for one that climbs out.
function inside(path) {
  const parts = path.split("/").filter((p) => p !== "" && p !== ".");
  return parts.length && !parts.includes("..") ? parts.join("/") : null;
}

/** The files of a tar archive. Links are left out. */
export function untar(bytes) {
  const decoder = new TextDecoder();
  const text = (from, length) => {
    const part = bytes.subarray(from, from + length);
    const end = part.indexOf(0);
    return decoder.decode(end < 0 ? part : part.subarray(0, end));
  };
  const files = [];
  let long = null;
  for (let at = 0; at + 512 <= bytes.length; ) {
    if (bytes[at] === 0) break;
    const size = parseInt(text(at + 124, 12).trim() || "0", 8);
    if (!(size >= 0) || at + 512 + size > bytes.length) throw new Error("the archive is damaged");
    const type = String.fromCharCode(bytes[at + 156]);
    const body = at + 512;
    at = body + Math.ceil(size / 512) * 512;
    if (type === "L") {
      long = text(body, size);
      continue;
    }
    if (type === "x" || type === "g") {
      // records "<length> key=value\n", the length counting the bytes
      const records = bytes.subarray(body, body + size);
      for (let r = 0; r < records.length; ) {
        const length = parseInt(decoder.decode(records.subarray(r, r + 12)), 10);
        if (!(length > 0)) break;
        const record = decoder.decode(records.subarray(r, r + length - 1));
        const path = /^\d+ path=([^]*)$/.exec(record);
        if (path && type === "x") long = path[1];
        r += length;
      }
      continue;
    }
    const header = body - 512;
    const ustar = text(header + 257, 5) === "ustar";
    const prefix = ustar ? text(header + 345, 155) : "";
    const name = long ?? (prefix ? `${prefix}/${text(header, 100)}` : text(header, 100));
    long = null;
    const path = inside(name);
    if ((type === "0" || type === "\0" || type === "7") && path) {
      files.push([path, bytes.slice(body, body + size)]);
    }
  }
  return files;
}

/** The files of a zip archive, by its list at the end. */
export async function unzip(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let end = bytes.length - 22;
  while (end >= 0 && view.getUint32(end, true) !== 0x06054b50) end--;
  if (end < 0) throw new Error("not a ZIP archive");
  const files = [];
  const decoder = new TextDecoder();
  let total = 0;
  let at = view.getUint32(end + 16, true);
  for (let n = view.getUint16(end + 10, true); n > 0; n--) {
    if (view.getUint32(at, true) !== 0x02014b50) throw new Error("the archive is damaged");
    const method = view.getUint16(at + 10, true);
    const packed = view.getUint32(at + 20, true);
    const size = view.getUint32(at + 24, true);
    const nameLength = view.getUint16(at + 28, true);
    const name = decoder.decode(bytes.subarray(at + 46, at + 46 + nameLength));
    const local = view.getUint32(at + 42, true);
    at += 46 + nameLength + view.getUint16(at + 30, true) + view.getUint16(at + 32, true);
    const path = inside(name.replaceAll("\\", "/"));
    if (!path || name.endsWith("/")) continue;
    total += size;
    if (total > MOST) throw new Error("the archive is too large for the browser");
    const from = local + 30 + view.getUint16(local + 26, true) + view.getUint16(local + 28, true);
    const body = bytes.slice(from, from + packed);
    if (method !== 0 && method !== 8) throw new Error("the archive is packed in a way the browser cannot read");
    files.push([path, method === 0 ? body : await inflate(body, "deflate-raw")]);
  }
  return files;
}

/** `type`: the `downloaded-file-type` of Zed's WIT. */
export async function extract(type, bytes) {
  switch (type) {
    case "uncompressed":
      return [["", bytes]];
    case "gzip":
      return [["", await inflate(bytes)]];
    case "gzip-tar":
      return untar(await inflate(bytes));
    case "zip":
      return unzip(bytes);
    default:
      throw new Error(`the web app cannot unpack ${type} files`);
  }
}
