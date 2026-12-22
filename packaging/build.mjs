#!/usr/bin/env node
// Turns finished downloads into everything a release needs: install script, npm packages and Homebrew recipe.
//
//   node packaging/build.mjs <version> <owner/repo> <npm name> <folder with touchdown-*.tar.gz> <output folder>
import { execFileSync } from "node:child_process"
import { createHash } from "node:crypto"
import fs from "node:fs"
import path from "node:path"
import { fileURLToPath } from "node:url"

const [version, repo, npm, dist, out] = process.argv.slice(2)
if (!out) throw new Error("usage: build.mjs <version> <owner/repo> <npm name> <downloads> <output>")
if (!/^\d+\.\d+\.\d+(-[\w.]+)?$/.test(version)) throw new Error(`not a version: ${version}`)
if (!/^[\w.-]+\/[\w.-]+$/.test(repo)) throw new Error(`not owner/repo: ${repo}`)
if (!/^(@[a-z0-9-]+\/)?[a-z0-9-]+$/.test(npm)) throw new Error(`not an npm name: ${npm}`)

const here = path.dirname(fileURLToPath(import.meta.url))
const root = path.dirname(here)
const about = "A coding agent for your terminal that codes, tests and fixes until it works"
const targets = ["darwin-arm64", "darwin-x64", "linux-arm64", "linux-x64"]
const archive = (t) => path.join(dist, `touchdown-${t}.tar.gz`)
const missing = targets.filter((t) => !fs.existsSync(archive(t)))
if (missing.length && !process.env.ALLOW_MISSING) throw new Error(`missing downloads: ${missing.join(", ")}`)
const present = targets.filter((t) => !missing.includes(t))
const sum = (t) =>
  fs.existsSync(archive(t)) ? createHash("sha256").update(fs.readFileSync(archive(t))).digest("hex") : "0".repeat(64)

const write = (file, text, mode = 0o644) => {
  const to = path.join(out, file)
  fs.mkdirSync(path.dirname(to), { recursive: true })
  fs.writeFileSync(to, text, { mode })
}
const json = (v) => JSON.stringify(v, null, 2) + "\n"
const shared = { version, description: about, license: "Apache-2.0", repository: { type: "git", url: `git+https://github.com/${repo}.git` } }

// npm: one small package per system, and one that picks the right one.
for (const t of present) {
  const [os, cpu] = t.split("-")
  write(`npm/${t}/package.json`, json({ name: `${npm}-${t}`, ...shared, os: [os], cpu: [cpu], files: ["touchdown"], preferUnplugged: true }))
  execFileSync("tar", ["-xzf", archive(t), "-C", path.join(out, "npm", t), "touchdown"])
}
write(
  "npm/main/package.json",
  json({
    name: npm,
    ...shared,
    keywords: ["ai", "agent", "coding", "cli", "terminal"],
    bin: { touchdown: "bin/touchdown" },
    files: ["bin", "find.cjs", "postinstall.cjs"],
    scripts: { postinstall: "node postinstall.cjs" },
    optionalDependencies: Object.fromEntries(present.map((t) => [`${npm}-${t}`, version])),
    engines: { node: ">=16" },
  }),
)
for (const [from, to, mode] of [["launch.cjs", "bin/touchdown", 0o755], ["find.cjs", "find.cjs"], ["postinstall.cjs", "postinstall.cjs"]])
  write(`npm/main/${to}`, fs.readFileSync(path.join(here, "npm", from), "utf8"), mode)
// npm shows the README without the repository, so its files and pictures need full addresses.
const readme = fs
  .readFileSync(path.join(root, "README.md"), "utf8")
  .replace(/(src=")(?=assets\/)/g, `$1https://raw.githubusercontent.com/${repo}/v${version}/`)
  .replace(/(href="|\]\()(?!https?:|#)/g, `$1https://github.com/${repo}/blob/v${version}/`)
write("npm/main/README.md", readme)

// Everything else is a template with names and checksums filled in.
const values = { VERSION: version, REPO: repo, ABOUT: about }
for (const t of targets) values[`SHA_${t.toUpperCase().replace("-", "_")}`] = sum(t)
const fill = (file) => fs.readFileSync(file, "utf8").replace(/@([A-Z0-9_]+)@/g, (all, k) => values[k] ?? all)
write("install.sh", fill(path.join(root, "install.sh")), 0o755)
write("homebrew/touchdown.rb", fill(path.join(here, "touchdown.rb")))
console.log(`Prepared ${version} in ${out}`)
