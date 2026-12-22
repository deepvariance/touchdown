#!/usr/bin/env node
// Only used when install scripts are off; normally postinstall.cjs replaces this file with the program.
const { spawnSync } = require("node:child_process")
const { constants } = require("node:os")

try {
  const r = spawnSync(require("../find.cjs")(), process.argv.slice(2), { stdio: "inherit" })
  if (r.error) throw r.error
  process.exitCode = r.signal ? 128 + (constants.signals[r.signal] ?? 0) : r.status
} catch (e) {
  console.error(e.message)
  process.exitCode = 1
}
