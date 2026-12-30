// A second copy of the NotepadEX web app without its window: it searches,
// compares and parses long texts, so that the page goes on meanwhile. It has
// a memory of its own and gets copies of the texts. The page starts it
// (crates/notepadex/src/platform/web_work.js) and hands it its own compiled
// program first; what comes after that is for `serveWork` there.
onmessage = async ({ data }) => {
  onmessage = null;
  try {
    globalThis.NOTEPADEX_BUILD = data.build;
    globalThis.notepadexParts = data.parts;
    const { default: init } = await import(`./notepadex.js?v=${data.build}`);
    await init({ module_or_path: data.app });
  } catch (err) {
    postMessage({ gone: String((err && err.stack) || err) });
  }
};
