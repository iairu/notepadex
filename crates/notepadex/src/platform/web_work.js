// The workers of the web app (platform/web_work.rs): each is a second copy of
// the program (website/static/app/work.js) that takes one piece of work after
// the other. Nothing is shared with the page: texts are copied.

/** Milliseconds a worker has to load the program. */
const START = 60_000;
/** A worker whose work nobody waits for any more may end it by itself for
 *  this long. Then it is ended, and the next one starts afresh. */
const PATIENCE = 150;
/** Without work a worker is ended after this, for its memory. */
const REST = 60_000;
/** A worker that broke down this often in a row is not started again. */
const FAILURES = 3;

const CRASHED = 1;
const NO_WORKER = 2;

const crews = new Map();
let next = 1;
/** Workers cannot be used here: an old browser, or the program did not load. */
let none = typeof Worker !== "function";

function crewOf(name) {
  let crew = crews.get(name);
  if (!crew) {
    crew = { name, worker: null, ready: false, text: "", waiting: [], now: null, timer: 0, failures: 0, stays: false };
    crews.set(name, crew);
  }
  return crew;
}

function end(crew) {
  clearTimeout(crew.timer);
  if (crew.worker) {
    crew.worker.onmessage = crew.worker.onerror = null;
    crew.worker.terminate();
  }
  Object.assign(crew, { worker: null, ready: false, text: "", timer: 0 });
}

/** The worker is no more: its work fails, and what waits gets another one. */
function broken(crew, why) {
  console.warn(`NotepadEX: the worker "${crew.name}" ended: ${why}`);
  const started = crew.ready;
  end(crew);
  crew.failures += 1;
  if (!started || crew.failures >= FAILURES) none = true;
  const lost = crew.now;
  crew.now = null;
  // what it broke down over is not tried again
  lost?.deliver?.(started ? CRASHED : NO_WORKER, undefined);
  // (another worker goes on)
  if (none) for (const work of crew.waiting.splice(0)) work.deliver(NO_WORKER, undefined);
  go(crew);
}

function start(crew, app) {
  const build = globalThis.NOTEPADEX_BUILD ?? "";
  try {
    crew.worker = new Worker(new URL(`work.js?v=${build}`, document.baseURI), { type: "module", name: crew.name });
  } catch (err) {
    broken(crew, String(err));
    return;
  }
  crew.worker.onmessage = ({ data }) => heard(crew, data);
  crew.worker.onerror = (e) => {
    e.preventDefault();
    broken(crew, e.message || "it could not be loaded");
  };
  crew.timer = setTimeout(() => broken(crew, "it took too long to start"), START);
  crew.worker.postMessage({ build, app, parts: globalThis.notepadexParts ?? [] });
}

function heard(crew, data) {
  if (data.gone !== undefined) {
    broken(crew, data.gone);
    return;
  }
  clearTimeout(crew.timer);
  if (data.ready) {
    crew.ready = true;
  } else {
    crew.failures = 0;
    const work = crew.now;
    crew.now = null;
    work?.deliver?.(0, data.answer);
  }
  go(crew);
}

/** Gives the worker the next piece of work, when it has none. */
function go(crew) {
  if (crew.now) return;
  if (!crew.waiting.length) {
    clearTimeout(crew.timer);
    if (crew.worker && crew.ready && !crew.stays) crew.timer = setTimeout(() => end(crew), REST);
    return;
  }
  if (!crew.worker) {
    start(crew, crew.waiting[0].app);
    return;
  }
  if (!crew.ready) return;
  clearTimeout(crew.timer);
  const work = crew.waiting.shift();
  crew.now = work;
  const message = { kind: work.kind, head: work.head };
  const move = [work.head.buffer];
  // it still has the text it got last
  if (work.name && crew.text !== work.name) {
    message.text = work.text();
    crew.text = work.name;
    move.push(message.text.buffer);
  }
  crew.worker.postMessage(message, move);
}

/** Whether there can be workers. */
export function canWork() {
  return !none;
}

/**
 * Has the worker `crew` do something: `head` tells what, and `text()` gives
 * the text it is about, which goes by `name`. `deliver(0, answer)` is called
 * once, or `deliver(why, undefined)` when there is none. Returns the number
 * for `dropWork`.
 */
export function askWork(crew, app, kind, head, name, text, deliver) {
  const c = crewOf(crew);
  const id = next++;
  if (none) {
    setTimeout(() => deliver(NO_WORKER, undefined));
    return id;
  }
  c.waiting.push({ id, app, kind, head, name, text, deliver });
  go(c);
  return id;
}

/** Nobody waits for the work `id` any more. */
export function dropWork(crew, id) {
  const c = crewOf(crew);
  const at = c.waiting.findIndex((work) => work.id === id);
  if (at >= 0) {
    c.waiting.splice(at, 1)[0].deliver(CRASHED, undefined);
    return;
  }
  const work = c.now;
  if (work?.id !== id || !work.deliver) return;
  work.deliver(CRASHED, undefined);
  work.deliver = null;
  c.timer = setTimeout(() => {
    end(c);
    c.now = null;
    go(c);
  }, PATIENCE);
}

/** Whether the worker keeps something, and is not ended without work. */
export function keepWorker(crew, stays) {
  const c = crewOf(crew);
  if (c.stays === stays) return;
  c.stays = stays;
  go(c);
}

/** In the worker: hands `take(kind, head, text)` each piece of work. */
export function serveWork(take) {
  const failed = (err) => postMessage({ gone: String((err && err.stack) || err) });
  onmessage = ({ data }) => {
    try {
      take(data.kind, data.head, data.text);
    } catch (err) {
      failed(err);
    }
  };
  addEventListener("unhandledrejection", (e) => failed(e.reason));
  postMessage({ ready: true });
}

/** In the worker: the answer to the piece of work it got last. */
export function answerWork(answer) {
  postMessage({ answer }, [answer.buffer]);
}
