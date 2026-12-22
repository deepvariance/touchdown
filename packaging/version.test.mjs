// node --test packaging/
import assert from "node:assert/strict"
import { spawnSync } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { test } from "node:test"
import { fileURLToPath } from "node:url"

const script = path.join(path.dirname(fileURLToPath(import.meta.url)), "version.mjs")

function project(version, changelog = "# Changelog\n\n## Unreleased\n\n- New thing\n") {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "version-"))
  const file = (name) => path.join(dir, name)
  fs.writeFileSync(file("Cargo.toml"), `[workspace.package]\nversion = "${version}"\n\n[x]\nversion = "9.9.9"\n`)
  const entry = (name, v) => `[[package]]\nname = "${name}"\nversion = "${v}"\n`
  fs.writeFileSync(file("Cargo.lock"), entry("other", version) + entry("touchdown-cli", version) + entry("touchdown-core", version))
  fs.writeFileSync(file("CHANGELOG.md"), changelog)
  const run = (...args) => {
    const r = spawnSync(process.execPath, [script, ...args], { env: { ...process.env, TOUCHDOWN_ROOT: dir }, encoding: "utf8" })
    return { ok: r.status === 0, out: r.stdout.trim(), err: r.stderr.trim() }
  }
  return { run, read: (name) => fs.readFileSync(file(name), "utf8") }
}

test("a bump changes all three files and nothing else", () => {
  const p = project("0.1.0")
  assert.equal(p.run("ready").out, "false")
  assert.equal(p.run("bump", "minor").out, "0.2.0")
  assert.match(p.read("Cargo.toml"), /version = "0\.2\.0"[\s\S]*version = "9\.9\.9"/)
  assert.match(p.read("Cargo.lock"), /"other"\nversion = "0\.1\.0"/)
  assert.equal(p.read("Cargo.lock").match(/0\.2\.0/g).length, 2)
  assert.match(p.read("CHANGELOG.md"), /## Unreleased\n\n## 0\.2\.0 - \d{4}-\d\d-\d\d\n\n- New thing/)
  assert.equal(p.run("ready").out, "true")
  assert.equal(p.run("notes").out, "- New thing")
  assert.ok(p.run("check").ok)
  // Nothing new since then.
  assert.match(p.run("bump", "patch").err, /Nothing to release/)
})

test("every kind of bump", () => {
  for (const [from, which, to] of [
    ["1.2.3", "patch", "1.2.4"],
    ["1.2.3", "major", "2.0.0"],
    ["1.2.3-beta.1", "patch", "1.2.3"],
    ["1.2.3-beta.9", "1.2.3-beta.10", "1.2.3-beta.10"],
    ["0.1.0", "0.1.0", "0.1.0"], // the first release
  ])
    assert.equal(project(from).run("bump", which).out, to)
})

test("mistakes change nothing", () => {
  for (const which of ["0.0.9", "0.1.0-beta.1", "banana", "", "1.0.0; rm -rf /"]) {
    const p = project("0.1.0")
    assert.ok(!p.run("bump", which).ok, which)
    assert.match(p.read("Cargo.toml"), /0\.1\.0/)
  }
  const done = project("0.1.0", "## Unreleased\n\n- b\n\n## 0.1.0 - 2026-01-01\n\n- a\n")
  assert.match(done.run("bump", "0.1.0").err, /already/)
  assert.equal(done.run("notes").out, "- a")
})
