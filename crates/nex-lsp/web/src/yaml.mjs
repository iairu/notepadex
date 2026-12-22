// YAML: Red Hat's yaml-language-server, which comes with an entry for web
// workers. It starts on its first message; the editor's messages then go to
// the listener it adds.

import "yaml-language-server/out/src/webworker/yamlServerMain.js";

const start = self.onmessage;
self.onmessage = null;
start({ data: {} });
