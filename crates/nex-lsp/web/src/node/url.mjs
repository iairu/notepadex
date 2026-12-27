import { pathOf, uriOf } from "../project.mjs";

export const fileURLToPath = (url) => pathOf(String(url));
export const pathToFileURL = (path) => new URL(uriOf(path));
export const { URL, URLSearchParams } = globalThis;
export default { fileURLToPath, pathToFileURL, URL, URLSearchParams };
