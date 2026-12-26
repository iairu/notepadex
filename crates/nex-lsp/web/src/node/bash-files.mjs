// How bash-language-server finds the scripts of the folder (its util/fs.js).

import { pathOf } from "../project.mjs";
import { wanted } from "../bash-names.mjs";
import { list } from "./files.mjs";

export const untildify = (path) => path.replace(/^~(?=$|\/)/, "");
export const getFilePaths = async ({ maxItems }) => list().filter(wanted).slice(0, maxItems).map(pathOf);
