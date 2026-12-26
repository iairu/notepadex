// `fs` over files.mjs.

import * as files from "./files.mjs";
import * as promises from "./fs-promises.mjs";

const called = (f) => (...a) => {
  const done = a.pop();
  f(...a).then((value) => done(null, value), done);
};
export * from "./files.mjs";
export { promises };
export const readFile = called(promises.readFile);
export const stat = called(promises.stat);
export const lstat = called(promises.lstat);
export const readdir = called(promises.readdir);
export const realpath = called(promises.realpath);
export default { ...files, promises, readFile, stat, lstat, readdir, realpath };
