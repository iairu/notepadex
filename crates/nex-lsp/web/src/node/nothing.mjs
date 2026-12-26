// What a browser has not: other programs, and modules looked up while
// running.

function refused() {
  throw Object.assign(new Error("ENOENT: the web app starts no programs"), { code: "ENOENT" });
}
export { refused as spawn, refused as spawnSync, refused as exec, refused as execSync, refused as execFile };
export { refused as execFileSync, refused as fork, refused as createRequire, refused as createHash };
export default { spawn: refused, exec: refused, execFile: refused };
