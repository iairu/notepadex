// `fs/promises` over files.mjs.

import * as files from "./files.mjs";

const later = (f) => async (...a) => f(...a);
export const readFile = later(files.readFileSync);
export const stat = later(files.statSync);
export const lstat = later(files.lstatSync);
export const readdir = later(files.readdirSync);
export const realpath = later(files.realpathSync);
export const access = later(files.accessSync);
export const writeFile = later(files.writeFileSync);
export const mkdir = later(files.mkdirSync);
export const unlink = later(files.unlinkSync);
export const rm = later(files.rmSync);
export default { readFile, stat, lstat, readdir, realpath, access, writeFile, mkdir, unlink, rm };
