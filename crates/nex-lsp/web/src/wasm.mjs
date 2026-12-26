// WebAssembly that a server brings along, in a file beside its script. The
// name of the file has a hash of what is in it (build.mjs).

/** The address of the file `name`, which an import of a .wasm file gives. */
export const address = (name) => new URL(name, self.location.href).href;

export async function bytes(name) {
  const response = await fetch(address(name));
  if (!response.ok) throw new Error(`${name} cannot be downloaded (${response.status})`);
  return new Uint8Array(await response.arrayBuffer());
}
