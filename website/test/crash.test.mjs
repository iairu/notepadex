// node --test test/crash.test.mjs (after npm ci)
import assert from "node:assert/strict";
import test from "node:test";
import { countsOf, GET, nameOf, POST } from "../api/crash.js";

const crash = { version: "0.6.20", system: "windows x86_64", function: "crates/notepadex/src/app.rs:12" };

test("takes only what the program sends", async () => {
  assert.match(nameOf(crash), /^crashes\/0\.6\.20\/windows-x86_64\/[\w-]+\/$/);
  for (const bad of [null, {}, { ...crash, version: "../x" }, { ...crash, system: "dos" }, { ...crash, function: "a\nb" }, { ...crash, function: "x".repeat(201) }, { ...crash, function: ["a"] }]) {
    assert.equal(nameOf(bad), null);
  }
  for (const body of ["", "null", "{", JSON.stringify(crash).padEnd(2000)]) {
    assert.equal((await POST(new Request("https://x/", { method: "POST", body }))).status, 400);
  }
});

test("counts", () => {
  const file = (version, day) => ({ pathname: `${nameOf({ ...crash, version })}${Math.random()}`, uploadedAt: new Date(`2027-01-0${day}`) });
  const counts = countsOf([file("0.6.9", 1), file("0.6.20", 3), file("0.6.20", 2)]);
  assert.deepEqual(counts.map((c) => [c.version, c.count, c.last, c.name]), [
    ["0.6.20", 2, "2027-01-03", crash.function],
    ["0.6.9", 1, "2027-01-01", crash.function],
  ]);
});

test("shows the counts only where Vercel asks who it is", async () => {
  const get = await GET(new Request("https://www.notepadex.com/api/crash/", { headers: { host: "www.notepadex.com" } }));
  assert.equal(get.status, 404);
});
