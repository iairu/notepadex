// TypeScript and JavaScript.

import { serve } from "./server.mjs";
import { create } from "./typescript-service.mjs";

export { create };

if (globalThis.WorkerGlobalScope) serve((host) => create(host));
