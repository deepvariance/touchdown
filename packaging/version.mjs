#!/usr/bin/env node
// The version lives in Cargo.toml; Cargo.lock and CHANGELOG.md follow it. This keeps the three together.
//
//   node packaging/version.mjs show            the version in Cargo.toml
//   node packaging/version.mjs check           fail when the files disagree
//   node packaging/version.mjs bump <which>    which: patch, minor, major, or a number such as 0.1.0
//   node packaging/version.mjs ready           "true" when the changelog has a part for this version
//   node packaging/version.mjs notes           that part, for the release page
import fs from "node:fs"
import path from "node:path"
import { fileURLToPath } from "node:url"

const root = process.env.TOUCHDOWN_ROOT ?? path.dirname(path.dirname(fileURLToPath(import.meta.url)))
const read = (f) => fs.readFileSync(path.join(root, f), "utf8")
const write = (f, text) => fs.writeFileSync(path.join(root, f), text)
const fail = (m) => {
  console.error(m)
  process.exit(1)
}

const SHAPE = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$/
const LOCKED = /(\[\[package\]\]\nname = "touchdown-[a-z]+"\nversion = ")([^"]+)(")/g
const UNRELEASED = "## Unreleased\n"

const current = read("Cargo.toml").match(/\[workspace\.package\]\nversion = "([^"]+)"/)?.[1]
if (!SHAPE.test(current ?? "")) fail("Cargo.toml has no version under [workspace.package]")

/** Text of one part of the changelog, or undefined. */
const part = (title) => {
  const parts = read("CHANGELOG.md").split(/^## /m).slice(1)
  const found = parts.find((p) => p.split("\n")[0].split(" ")[0] === title)
  return found?.slice(found.indexOf("\n")).trim()
}

const numbers = (v) => v.match(SHAPE).slice(1, 4).map(Number)
/** Newer than: a finished version is newer than its own previews. */
const newer = (a, b) => {
  const [x, y] = [numbers(a), numbers(b)]
  const at = x.findIndex((n, i) => n !== y[i])
  if (at >= 0) return x[at] > y[at]
  const [p, q] = [a.match(SHAPE)[4], b.match(SHAPE)[4]]
  if (!p || !q) return !p && !!q
  return p.localeCompare(q, "en", { numeric: true }) > 0
}

const next = (which) => {
  const [major, minor, patch] = numbers(current)
  if (which === "major") return `${major + 1}.0.0`
  if (which === "minor") return `${major}.${minor + 1}.0`
  // 1.2.3-beta.1 becomes 1.2.3.
  if (which === "patch") return `${major}.${minor}.${current.includes("-") ? patch : patch + 1}`
  if (!SHAPE.test(which ?? "")) fail("Say patch, minor, major, or a number such as 0.1.0")
  return which
}

const check = () => {
  const locked = [...read("Cargo.lock").matchAll(LOCKED)].map((m) => m[2])
  if (!locked.length || locked.some((v) => v !== current)) fail(`Cargo.lock does not have ${current}. Run: cargo check`)
  if (!read("CHANGELOG.md").includes(UNRELEASED)) fail('CHANGELOG.md has no "## Unreleased" part')
  if (part(current) === "") fail(`The changelog says nothing about ${current}`)
}

const bump = (which) => {
  const version = next(which)
  if (part(version) !== undefined) fail(`${version} is already in the changelog`)
  // The first release may keep the number that is already there.
  if (version !== current && !newer(version, current)) fail(`${version} is not newer than ${current}`)
  if (!part("Unreleased")) fail('Nothing to release: "Unreleased" in CHANGELOG.md is empty')
  const today = new Date().toISOString().slice(0, 10)
  write("Cargo.toml", read("Cargo.toml").replace(/(\[workspace\.package\]\nversion = ")[^"]+/, `$1${version}`))
  write("Cargo.lock", read("Cargo.lock").replace(LOCKED, `$1${version}$3`))
  write("CHANGELOG.md", read("CHANGELOG.md").replace(UNRELEASED, `${UNRELEASED}\n## ${version} - ${today}\n`))
  console.log(version)
}

const [command, which] = process.argv.slice(2)
if (command === "show") console.log(current)
else if (command === "check") check()
else if (command === "bump") bump(which)
else if (command === "ready") console.log(part(current) !== undefined)
else if (command === "notes") console.log(part(current) || fail(`The changelog says nothing about ${current}`))
else fail("Commands: show, check, bump, ready, notes")
