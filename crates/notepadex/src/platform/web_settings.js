// What the web app keeps in IndexedDB beside its settings, which are in
// localStorage: good copies of them (good_copies/web.rs), and the key that
// encrypts the saved API keys and the link of Cloud Sync
// (agent/secrets_web.rs).
//
// The key cannot be exported: scripts can use it in this browser, but never
// read it. The encrypted texts stay in localStorage, which web workers (the
// user's tasks, for one) cannot reach.

let database = null;

function db() {
  database ??= new Promise((resolve, reject) => {
    const open = indexedDB.open("notepadex-settings", 1);
    const timer = setTimeout(() => reject(new Error("IndexedDB does not answer")), 5000);
    open.onupgradeneeded = () => {
      open.result.createObjectStore("copies");
      open.result.createObjectStore("keys");
    };
    open.onsuccess = () => {
      clearTimeout(timer);
      open.result.onclose = () => (database = null);
      open.result.onversionchange = () => {
        open.result.close();
        database = null;
      };
      resolve(open.result);
    };
    open.onerror = () => {
      clearTimeout(timer);
      reject(open.error);
    };
  }).catch((err) => {
    database = null;
    throw err;
  });
  return database;
}

// `work(store)` returns a request, or a list of them; resolves to their
// results once everything is stored.
async function within(name, mode, work) {
  const tx = (await db()).transaction(name, mode);
  const requests = [work(tx.objectStore(name))].flat();
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve(requests.map((r) => r.result));
    tx.onerror = tx.onabort = () => reject(tx.error);
  });
}

// ----- good copies ------------------------------------------------------------

/** Every copy: its file, its day, its text, the next one's file, ... */
export async function copiesLoad() {
  const [keys, texts] = await within("copies", "readonly", (s) => [s.getAllKeys(), s.getAll()]);
  return keys.flatMap(([name, day], i) => [name, day, texts[i]]);
}

const warn = (err) => console.warn("NotepadEX: the copies of the settings:", err);

export function copyPut(name, day, text) {
  within("copies", "readwrite", (s) => s.put(text, [name, day])).catch(warn);
}

export function copyRemove(name, day) {
  within("copies", "readwrite", (s) => s.delete([name, day])).catch(warn);
}

// ----- secrets ----------------------------------------------------------------

const PREFIX = "notepadex:secret:";
const IV = 12;
let key = null;
// One change after the other, so that the last one stays.
let queue = Promise.resolve();

const utf8 = (text) => new TextEncoder().encode(text);

// Every tab must use the same key: the first one stored wins.
async function openKey() {
  if (!globalThis.crypto?.subtle) throw new Error("no encryption without https");
  const read = async () => (await within("keys", "readonly", (s) => s.get("secrets")))[0];
  let found = await read();
  if (!found) {
    const made = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
    await within("keys", "readwrite", (s) => {
      const there = s.get("secrets");
      there.onsuccess = () => {
        if (!there.result) s.put(made, "secrets");
      };
      return there;
    });
    found = await read();
  }
  if (!(found instanceof CryptoKey)) throw new Error("the browser does not keep the key");
  return found;
}

// The account is part of what is checked: a text moved to another account
// does not open.
async function seal(account, secret) {
  const iv = crypto.getRandomValues(new Uint8Array(IV));
  const how = { name: "AES-GCM", iv, additionalData: utf8(account) };
  const sealed = new Uint8Array(await crypto.subtle.encrypt(how, key, utf8(secret)));
  return btoa(String.fromCharCode(...iv, ...sealed));
}

async function unseal(account, text) {
  const bytes = Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
  const how = { name: "AES-GCM", iv: bytes.subarray(0, IV), additionalData: utf8(account) };
  return new TextDecoder().decode(await crypto.subtle.decrypt(how, key, bytes.subarray(IV)));
}

/** Every saved secret: account, secret, the next account, ... Rejects when
 * this browser cannot encrypt. */
export async function secretsLoad() {
  key = await openKey();
  const out = [];
  for (const name of Object.keys(localStorage).filter((k) => k.startsWith(PREFIX))) {
    const account = name.slice(PREFIX.length);
    try {
      out.push(account, await unseal(account, localStorage.getItem(name)));
    } catch (err) {
      console.warn("NotepadEX: a saved key cannot be decrypted:", account, err);
    }
  }
  return out;
}

/** Resolves once the secret is stored and could be read back. */
export function secretSave(account, secret) {
  const done = queue.then(async () => {
    const text = await seal(account, secret);
    if ((await unseal(account, text)) !== secret) throw new Error("it does not read back");
    localStorage.setItem(PREFIX + account, text);
  });
  queue = done.catch(() => {});
  return done;
}

export function secretRemove(account) {
  const done = queue.then(() => localStorage.removeItem(PREFIX + account));
  queue = done.catch(() => {});
}

/** Resolves once every change so far is stored. */
export function secretsStored() {
  return queue;
}

/** `changed(account, secret)` when another tab saved a secret, or removed it
 * (undefined). */
export function secretsWatch(changed) {
  window.addEventListener("storage", (event) => {
    if (!key || !event.key?.startsWith(PREFIX)) return;
    const account = event.key.slice(PREFIX.length);
    // what is stored by now, after this tab's own changes
    queue = queue
      .then(async () => {
        const text = localStorage.getItem(event.key);
        changed(account, text === null ? undefined : await unseal(account, text));
      })
      .catch((err) => console.warn("NotepadEX: a key of another tab cannot be decrypted:", account, err));
  });
}
