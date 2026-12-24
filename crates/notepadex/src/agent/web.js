// The agent of the web app (agent/web.rs): requests to the model servers
// with the page's fetch, and the threads in the browser's IndexedDB.

function request(method, url, headers, body, signal) {
  return fetch(url, {
    method,
    headers: Object.fromEntries(headers.map((h) => h.split("\n"))),
    body: body || undefined,
    signal,
  });
}

const reason = (err) => String((err && err.message) || err);

/** Status and body; status 0 and the reason when there was no answer. */
export async function agentText(method, url, headers, body) {
  try {
    const r = await request(method, url, headers, body, AbortSignal.timeout(30000));
    return [r.status, await r.text()];
  } catch (err) {
    return [0, reason(err)];
  }
}

/**
 * Reads an answer line by line: `line(text)` for each, then `end(status,
 * text)` once, as agentText gives them (without the body when it was
 * streamed). Given up once `stopped()` is true.
 */
export async function agentStream(url, headers, body, stopped, line, end) {
  const ctl = new AbortController();
  const timer = setInterval(() => stopped() && ctl.abort(), 200);
  let outcome;
  try {
    const r = await request("POST", url, headers, body, ctl.signal);
    if (r.ok) {
      const reader = r.body.pipeThrough(new TextDecoderStream()).getReader();
      let rest = "";
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        const lines = (rest + value).split("\n");
        rest = lines.pop();
        lines.forEach((l) => line(l));
      }
      if (rest) line(rest);
      outcome = [r.status, ""];
    } else {
      outcome = [r.status, await r.text()];
    }
  } catch (err) {
    outcome = [0, reason(err)];
  }
  clearInterval(timer);
  end(...outcome);
}

let database = null;

function db() {
  database ??= new Promise((resolve, reject) => {
    const open = indexedDB.open("notepadex-agent", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("threads");
    open.onsuccess = () => {
      open.result.onclose = () => (database = null);
      resolve(open.result);
    };
    open.onerror = () => reject(open.error);
  }).catch((err) => {
    database = null;
    throw err;
  });
  return database;
}

async function threads(mode, work) {
  const tx = (await db()).transaction("threads", mode);
  const store = tx.objectStore("threads");
  const requests = [work(store)].flat();
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve(requests.map((r) => r.result));
    tx.onerror = tx.onabort = () => reject(tx.error);
  });
}

/** Every thread: its id, its JSON, the next one's id, ... */
export async function agentThreads() {
  try {
    const [ids, texts] = await threads("readonly", (s) => [s.getAllKeys(), s.getAll()]);
    return ids.flatMap((id, i) => [id, texts[i]]);
  } catch (err) {
    console.warn("NotepadEX: the agent's threads could not be read:", err);
    return [];
  }
}

export function agentKeep(id, text) {
  threads("readwrite", (s) => s.put(text, id)).catch((err) =>
    console.warn("NotepadEX: a thread of the agent is not stored:", err),
  );
}

export function agentForget(id) {
  threads("readwrite", (s) => s.delete(id)).catch((err) =>
    console.warn("NotepadEX: a thread of the agent is still stored:", err),
  );
}
