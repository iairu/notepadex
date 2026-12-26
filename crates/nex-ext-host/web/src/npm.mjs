// `npm install <package>@<version>` for the web app: finds what a package
// needs, gets it from the registry and lays it out in node_modules. Install
// scripts do not run. Packages with programs for one system are left out, as
// npm leaves out those of other systems.

import semver from "semver";
import { inflate, untar } from "./archive.mjs";

const MOST_PACKAGES = 600;
/** Downloads at the same time. */
const AT_ONCE = 8;

const parentOf = (at) => {
  const i = at.lastIndexOf("/node_modules/");
  return i < 0 ? "" : at.slice(0, i);
};

/** The version of `meta` that fits `range`: "latest", "next", "^1.2.0"... */
export function pick(meta, range) {
  const tag = meta["dist-tags"]?.[range];
  if (tag) return tag;
  if (range === "" || range === "*" || range === "latest") return meta["dist-tags"]?.latest;
  const versions = Object.keys(meta.versions);
  // npm takes the latest one if it fits, and none that is deprecated if it can
  const latest = meta["dist-tags"]?.latest;
  if (latest && semver.satisfies(latest, range, { loose: true })) return latest;
  const good = versions.filter((v) => !meta.versions[v].deprecated);
  return semver.maxSatisfying(good, range, { loose: true }) ?? semver.maxSatisfying(versions, range, { loose: true });
}

/**
 * `broker("npmMeta", name)` gives what the registry says of a package,
 * `broker("npmTarball", url, integrity)` a file of it, checked. Resolves to
 * `{ folders, files }`: the packages that are new (paths in node_modules) and
 * their files.
 */
export async function install(name, version, disk, root, broker) {
  // what is to be in node_modules: path -> { name, version, dist }
  const placed = new Map();
  const metas = new Map();
  const meta = (n) => {
    if (!metas.has(n)) metas.set(n, broker("npmMeta", n));
    return metas.get(n);
  };
  // what an earlier install put right in node_modules, which is used again
  const there = (at) => {
    const p = placed.get(at);
    if (p) return p.version;
    const file = `${root}/${at}/package.json`;
    if (disk.kind(file) !== "file") return null;
    try {
      return JSON.parse(disk.readText(file)).version;
    } catch {
      return null;
    }
  };
  // the package `n` that a file of the package at `from` finds
  const found = (n, from) => {
    for (let dir = from; dir; dir = parentOf(dir)) {
      const at = `${dir}/node_modules/${n}`;
      const v = there(at);
      if (v) return { at, version: v };
    }
    const v = there(n);
    return v ? { at: n, version: v } : null;
  };

  const queue = [{ name, range: version, from: "", wanted: true }];
  // asked for now, needed when its turn comes
  const add = (item) => {
    queue.push(item);
    if (!/[:/]/.test(item.range) && !there(item.name)) meta(item.name).catch(() => {});
  };
  while (queue.length) {
    const { name: as, range: spec, from, wanted, optional } = queue.shift();
    let [n, range] = [as, spec];
    const alias = /^npm:(@?[^@]+)(?:@(.*))?$/.exec(spec);
    if (alias) [n, range] = [alias[1], alias[2] ?? "latest"];
    else if (/[:/]/.test(spec)) {
      if (optional) continue;
      throw new Error(`${as}@${spec} does not come from the npm registry`);
    }
    const have = found(as, from);
    if (have && !wanted && (range === "" || semver.satisfies(have.version, range, { loose: true, includePrerelease: true }))) {
      continue;
    }
    let info;
    let v;
    try {
      const m = await meta(n);
      v = pick(m, range);
      info = v && m.versions[v];
      if (!info) throw new Error(`no version of ${n} fits "${range}"`);
    } catch (err) {
      if (optional) continue;
      throw err;
    }
    // of one system: not of this one
    const all = (list, own) => !list?.length || list.every((x) => x.startsWith("!")) || list.includes(own);
    if (!all(info.os, "linux") || !all(info.cpu, "x64") || !all(info.libc, "glibc")) {
      if (optional) continue;
      throw new Error(`${n} is a program for certain systems, which the browser cannot run`);
    }
    if (optional && (info.cpu?.length || info.os?.length)) continue;
    // as far out as nothing else is in its place
    const top = found(as, "");
    const at = wanted || !top ? as : `${from}/node_modules/${as}`;
    if (placed.get(at)?.version === v) continue;
    placed.set(at, { version: v, dist: info.dist, bin: at.includes("/node_modules/") ? undefined : info.bin });
    if (placed.size > MOST_PACKAGES) throw new Error(`${name} needs more than ${MOST_PACKAGES} packages`);
    for (const [d, r] of Object.entries(info.dependencies ?? {})) {
      if (info.optionalDependencies?.[d] === undefined) add({ name: d, range: r, from: at });
    }
    for (const [d, r] of Object.entries(info.optionalDependencies ?? {})) {
      add({ name: d, range: r, from: at, optional: true });
    }
    for (const [d, r] of Object.entries(info.peerDependencies ?? {})) {
      if (!info.peerDependenciesMeta?.[d]?.optional) add({ name: d, range: r, from: at });
    }
  }

  const files = [];
  const todo = [...placed];
  const work = async () => {
    for (let next = todo.shift(); next; next = todo.shift()) {
      const [at, { dist }] = next;
      const archive = await broker("npmTarball", dist.tarball, dist.integrity ?? dist.shasum);
      for (const [path, bytes] of untar(await inflate(archive))) {
        // the first folder is "package", whatever its name; nothing needs the maps
        const rest = path.slice(path.indexOf("/") + 1);
        if (!rest.endsWith(".map")) files.push([`${at}/${rest}`, bytes]);
      }
    }
  };
  await Promise.all(Array.from({ length: AT_ONCE }, work));
  // npm links the programs into .bin; here they are files that load them
  for (const [at, { bin }] of placed) {
    const programs = typeof bin === "string" ? { [at.replace(/^@[^/]*\//, "")]: bin } : bin ?? {};
    for (const [program, path] of Object.entries(programs)) {
      if (!/^[\w.@-]+$/.test(program)) continue;
      const target = JSON.stringify(`../${at}/${path.replace(/^\.?\//, "")}`);
      files.push([`.bin/${program}`, new TextEncoder().encode(`#!/usr/bin/env node\nrequire(${target});\n`)]);
    }
  }
  return { folders: [...placed.keys()], files };
}
