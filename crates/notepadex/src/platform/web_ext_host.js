// Between ext_host_web.rs and what runs the code of extensions in the web
// app (`page`: crates/nex-ext-host/web/src/page.mjs).

/**
 * `wasm(id)` gives the code of an extension. The others answer later:
 * `allow(id, kind, first, second, body, done)` calls `done(why)`, with an
 * empty text for yes; `read(root, path, done)` calls `done(text, why)`.
 */
export function extConfigure(page, wasm, allow, read, status) {
  page.configure({
    wasm,
    allow: (id, kind, first, second, body) =>
      new Promise((ok, no) => {
        allow(id, String(kind), String(first), String(second), !!body, (why) => (why ? no(new Error(why)) : ok()));
      }),
    readFile: (root, path) =>
      new Promise((ok, no) => read(root, path, (text, why) => (why ? no(new Error(why)) : ok(text)))),
    status,
    log: (id, text) => console.debug(`NotepadEX extension ${id}:`, text),
  });
}

export function extCall(page, id, name, args, settings) {
  return page.call(id, name, args, settings);
}

export function extUnload(page, id) {
  page.unload(id);
}

export function extForget(page, id) {
  return page.forget(id);
}
