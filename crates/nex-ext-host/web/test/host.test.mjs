// The code of an extension (../../tests/fixture), and `npm install`.

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import { Disk } from "../src/disk.mjs";
import { install, pick } from "../src/npm.mjs";
import { load } from "./broker.mjs";

const fixture = fileURLToPath(new URL("../../tests/fixture.wasm", import.meta.url));
const server = [{ $server: "fixture-ls", $language: "Fixture" }, { $worktree: "/proj" }];
const project = {
  readFile: async (root, path) => {
    assert.equal(root, "/proj");
    if (path !== "marker.txt") throw new Error(`no ${path}`);
    return "found\n";
  },
};

test("a language server's command, after the project file it needs", async () => {
  const { ext, asked, stored } = await load(fixture, project);
  const { value } = await ext.call("languageServerCommand", server);
  assert.equal(value.command, "/proj/fixture-server");
  assert.deepEqual(value.args, ["found", "Os::Linux"]);
  assert.deepEqual(value.env, [["FIXTURE", "1"]]);
  assert.equal(asked.filter(([op]) => op === "readFile").length, 1);
  // what it wrote is kept for the next time
  assert.deepEqual([...stored.keys()], ["written.txt"]);
  const again = await load(fixture, project, "test", [...stored.values()]);
  assert.equal(again.ext.disk.readText(`${again.ext.home}/written.txt`), "hello");

  const init = await ext.call("languageServerInitializationOptions", server);
  assert.deepEqual(JSON.parse(init.value), { fixture: true });
});

test("settings reach the extension", async () => {
  const { ext } = await load(fixture, project);
  const { value } = await ext.call("languageServerCommand", server, { lsp: { "fixture-ls": { binary: { path: "/opt/fx" } } } });
  assert.equal(value.command, "/opt/fx");
});

test("errors come back as errors", async () => {
  const none = { readFile: async () => { throw new Error("no such file"); } };
  const { ext } = await load(fixture, none);
  assert.match((await ext.call("languageServerCommand", server)).error, /no such file/);
});

test("slash commands and context servers", async () => {
  const { ext } = await load(fixture);
  const command = { name: "echo", description: "Echo", tooltipText: "Echo", requiresArgument: true };
  assert.equal((await ext.call("runSlashCommand", [command, ["a", "b"], undefined])).value.text, "echo: a b");
  const list = (await ext.call("completeSlashCommandArgument", [command, ["al"]])).value;
  assert.deepEqual(list, [{ label: "alpha", newText: "alpha", runCommand: true }]);
  const mcp = (await ext.call("contextServerCommand", ["fixture-mcp", { $project: 1 }])).value;
  assert.deepEqual([mcp.command, mcp.args], ["fixture-mcp", ["fixture-mcp"]]);
});

// ----- npm -------------------------------------------------------------------

/** A .tgz with `files`: name -> text. */
function tarball(files) {
  const blocks = [];
  for (const [name, text] of Object.entries(files)) {
    const data = Buffer.from(text);
    const head = Buffer.alloc(512);
    head.write(name, 0);
    head.write("0000644\0", 100);
    head.write(data.length.toString(8).padStart(11, "0") + "\0", 124);
    head.write("        0ustar\u000000", 148);
    const sum = head.reduce((n, b) => n + b, 0);
    head.write(sum.toString(8).padStart(6, "0") + "\0 ", 148);
    blocks.push(head, data, Buffer.alloc((512 - (data.length % 512)) % 512));
  }
  return gzipSync(Buffer.concat([...blocks, Buffer.alloc(1024)]));
}

/** A registry with `packages`: name -> version -> what its package.json adds. */
function registry(packages) {
  const files = new Map();
  const metas = {};
  for (const [name, all] of Object.entries(packages)) {
    const versions = {};
    for (const [version, more] of Object.entries(all)) {
      const manifest = { name, version, ...more };
      const url = `https://registry.npmjs.org/${name}-${version}.tgz`;
      files.set(url, tarball({ "package/package.json": JSON.stringify(manifest), "package/index.js": `module.exports = "${version}";` }));
      versions[version] = { ...manifest, dist: { tarball: url, integrity: `sha512-${createHash("sha512").update(files.get(url)).digest("base64")}` } };
    }
    metas[name] = { "dist-tags": { latest: Object.keys(versions).at(-1) }, versions };
  }
  return async (op, name) => {
    const found = op === "npmMeta" ? metas[name] : files.get(name);
    if (!found) throw new Error(`no ${name}`);
    return found;
  };
}

test("npm install: versions, folders, programs of other systems", async () => {
  const ask = registry({
    server: { "1.0.0": { bin: "./index.js", dependencies: { one: "^1.0.0", two: "2.x" }, optionalDependencies: { native: "1.0.0" } } },
    one: { "1.0.0": {}, "1.2.0": {}, "2.0.0": {} },
    two: { "2.1.0": { dependencies: { one: "2.0.0" } } },
    native: { "1.0.0": { os: ["darwin"] } },
  });
  const { folders, files } = await install("server", "1.0.0", new Disk(), "/w/node_modules", ask);
  assert.deepEqual(folders.sort(), ["one", "server", "two", "two/node_modules/one"]);
  const text = (path) => new TextDecoder().decode(files.find(([p]) => p === path)[1]);
  assert.equal(JSON.parse(text("one/package.json")).version, "1.2.0");
  assert.equal(JSON.parse(text("two/node_modules/one/package.json")).version, "2.0.0");
  assert.match(text(".bin/server"), /require\("\.\.\/server\/index\.js"\)/);
});

test("npm install refuses what is not in the registry", async () => {
  const ask = registry({ server: { "1.0.0": { dependencies: { x: "git+https://example.com/x.git" } } } });
  await assert.rejects(install("server", "1.0.0", new Disk(), "/w/node_modules", ask), /does not come from the npm registry/);
});

test("the version that npm takes", () => {
  const meta = { "dist-tags": { latest: "1.5.0", next: "2.0.0-rc.1" }, versions: { "1.4.0": {}, "1.5.0": {}, "1.6.0": {}, "2.0.0-rc.1": {} } };
  assert.equal(pick(meta, "^1.0.0"), "1.5.0");
  assert.equal(pick(meta, "~1.6.0"), "1.6.0");
  assert.equal(pick(meta, "next"), "2.0.0-rc.1");
  assert.equal(pick(meta, "3"), null);
});

// ----- what is built -----------------------------------------------------------

test("the sandbox runs its one script, and has no network", () => {
  const out = join(process.env.BUILT, "ext");
  const page = readFileSync(join(out, "frame/index.html"), "utf8");
  const script = /<script>([\s\S]*)<\/script>/.exec(page)[1];
  const policy = /Content-Security-Policy" content="([^"]*)"/.exec(page)[1];
  assert.ok(policy.startsWith("default-src 'none'; "));
  assert.ok(policy.includes(`'sha256-${createHash("sha256").update(script).digest("base64")}'`));
  assert.doesNotMatch(policy, /connect-src|unsafe-inline|https?:|\*/);
  for (const name of ["page.js", "host.js", "node.js"]) assert.ok(readdirSync(out).includes(name), name);
});
