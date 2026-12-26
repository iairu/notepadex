// NotepadEX's profiler, which NODE_OPTIONS has every Node.js process and
// worker load first. It uses the profiler of V8 and writes what that says
// every few seconds, as a program may be stopped without a word.
'use strict';
(() => {
  const folder = process.env.NOTEPADEX_PROFILE_DIR;
  if (!folder) return;
  let inspector, fs, path, thread;
  try {
    inspector = require('node:inspector');
    fs = require('node:fs');
    path = require('node:path');
    thread = require('node:worker_threads').threadId;
  } catch {
    return; // built without the inspector
  }
  const later = setTimeout;
  const session = new inspector.Session();
  const post = (method, params) => {
    let out;
    session.post(method, params, (error, result) => {
      if (!error) out = result;
    });
    return out;
  };
  try {
    session.connect();
  } catch {
    return;
  }
  post('Profiler.enable');
  post('Profiler.setSamplingInterval', { interval: 1000 });
  post('Profiler.start');
  let part = 0;
  const maps = new Map();
  const write = () => {
    const profile = post('Profiler.stop')?.profile;
    if (!profile) return;
    try {
      // where TypeScript and bundles come from
      const used = new Set(profile.nodes.map((n) => n.callFrame.scriptId));
      const found = ({ params }) => {
        if (params.sourceMapURL) maps.set(params.scriptId, params.sourceMapURL);
      };
      session.on('Debugger.scriptParsed', found);
      post('Debugger.enable');
      post('Debugger.disable');
      session.off('Debugger.scriptParsed', found);
      profile.sourceMaps = {};
      for (const [id, url] of maps) if (used.has(id)) profile.sourceMaps[id] = url;
      const name = path.join(folder, `node-${process.pid}-${thread}-${part++}.cpuprofile`);
      fs.writeFileSync(name + '.new', JSON.stringify(profile));
      fs.renameSync(name + '.new', name);
    } catch {
      // the folder is gone: the recording is over
    }
  };
  let wait = 1000;
  const again = () => {
    later(() => {
      write();
      post('Profiler.start');
      wait = Math.min(wait * 2, 10000);
      again();
    }, wait).unref();
  };
  again();
  process.on('exit', write);
  if (thread === 0) {
    for (const signal of ['SIGTERM', 'SIGINT', 'SIGHUP']) {
      const end = () => {
        // the program has its own way to end
        if (process.listenerCount(signal) > 1) return;
        write();
        process.removeListener(signal, end);
        process.kill(process.pid, signal);
      };
      try {
        process.on(signal, end);
      } catch {
        // not on this system
      }
    }
  }
})();
