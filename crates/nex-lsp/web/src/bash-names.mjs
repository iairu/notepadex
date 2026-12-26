import { ending } from "./project.mjs";

const SCRIPTS = new Set(["sh", "bash", "bats", "command", "ebuild", "inc", "zsh", "ksh"]);
/** Whether the file at `uri` is a shell script by its name. */
export const wanted = (uri) => SCRIPTS.has(ending(uri)) || /\/\.(bash|zsh)[^/]*$|\/\.profile$/.test(uri);
