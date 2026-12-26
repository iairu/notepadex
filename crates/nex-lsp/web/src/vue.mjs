// Vue components, with the tools of Vue's own language server.

import { createVueLanguagePlugin, CompilerOptionsResolver, createParsedCommandLine } from "@vue/language-core";
import helpers from "nex:vue-types";
import ts from "typescript";
import { start } from "./components.mjs";
import { LIB } from "./typescript-service.mjs";

start({
  ending: "vue",
  package: "vue",
  libraries: Object.fromEntries(Object.entries(helpers).map(([name, text]) => [`vue/${name}`, text])),
  plugins(project, host) {
    const read = (path) => host.readFile(path);
    let options;
    if (project.path) {
      const { readDirectory, fileExists } = host;
      options = createParsedCommandLine(ts, { useCaseSensitiveFileNames: true, readFile: read, fileExists, readDirectory }, project.path).vueOptions;
    } else options = new CompilerOptionsResolver(ts, read).build();
    // plugins are scripts of the project: none is run here
    options = { ...options, plugins: [], typesRoot: `${LIB}vue` };
    return [createVueLanguagePlugin(ts, host.getCompilationSettings(), options, (path) => path)];
  },
  problems({ sfc }) {
    const block = sfc?.template;
    return (block?.errors ?? []).filter((e) => e.loc).map((e) => ({
      start: block.startTagEnd + e.loc.start.offset,
      end: block.startTagEnd + e.loc.end.offset,
      message: e.message,
      code: e.code,
    }));
  },
});
