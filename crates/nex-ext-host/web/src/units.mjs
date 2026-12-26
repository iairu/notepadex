// What the browser keeps of the extensions that have run: the files they
// downloaded or wrote (units, disk.mjs), and their code as jco made it ready.
// It is only a copy: what is missing is made or downloaded again.

const NAME = "notepadex-extension-work";

const wait = (request) =>
  new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });

const finished = (tx) =>
  new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onerror = tx.onabort = () => reject(tx.error ?? new Error("the browser does not store it"));
  });

// every key of extension `id`
const all = (id) => IDBKeyRange.bound([id], [id, []]);

async function mark(wasm) {
  const sum = new Uint8Array(await crypto.subtle.digest("SHA-256", wasm));
  return `${JCO} ${btoa(String.fromCharCode(...sum))}`;
}

export class Units {
  #db() {
    this.db ??= new Promise((resolve, reject) => {
      const open = indexedDB.open(NAME, 1);
      open.onupgradeneeded = () => {
        open.result.createObjectStore("units");
        open.result.createObjectStore("code");
      };
      open.onsuccess = () => {
        open.result.onclose = () => (this.db = undefined);
        // another page wants a newer one
        open.result.onversionchange = () => (open.result.close(), (this.db = undefined));
        resolve(open.result);
      };
      open.onerror = () => reject(open.error);
    }).catch((err) => {
      this.db = undefined;
      throw err;
    });
    return this.db;
  }

  /** The files of extension `id`. */
  async of(id) {
    const tx = (await this.#db()).transaction("units");
    return wait(tx.objectStore("units").getAll(all(id)));
  }

  /** `changes`: [{ unit, pack }], without a pack where one went. */
  async store(id, changes) {
    const tx = (await this.#db()).transaction("units", "readwrite");
    const units = tx.objectStore("units");
    for (const { unit, pack } of changes) {
      if (pack) units.put(pack, [id, String(unit)]);
      else units.delete([id, String(unit)]);
    }
    await finished(tx);
  }

  async parts(id, wasm) {
    try {
      const kept = await wait((await this.#db()).transaction("code").objectStore("code").get(id));
      return kept && kept.mark === (await mark(wasm)) ? kept.parts : undefined;
    } catch {
      return undefined;
    }
  }

  async keepParts(id, wasm, parts) {
    const kept = { mark: await mark(wasm), parts };
    const tx = (await this.#db()).transaction("code", "readwrite");
    tx.objectStore("code").put(kept, id);
    await finished(tx);
  }

  async forget(id) {
    const tx = (await this.#db()).transaction(["units", "code"], "readwrite");
    tx.objectStore("units").delete(all(id));
    tx.objectStore("code").delete(id);
    await finished(tx);
  }
}
