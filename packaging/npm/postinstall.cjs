// Puts the real program in place of the launcher, so starting it does not start Node first.
// If anything goes wrong, or install scripts are off, the launcher keeps working.
const fs = require("node:fs")
const path = require("node:path")

try {
  const from = require("./find.cjs")()
  const to = path.join(__dirname, "bin", "touchdown")
  const next = to + ".new"
  fs.rmSync(next, { force: true })
  fs.copyFileSync(from, next)
  fs.chmodSync(next, 0o755)
  fs.renameSync(next, to)
} catch (e) {
  console.warn(e.message)
}
