// Finds the program that npm downloaded for this system.
const path = require("node:path")
const { name } = require("./package.json")

module.exports = () => {
  const system = `${process.platform}-${process.arch}`
  try {
    return path.join(path.dirname(require.resolve(`${name}-${system}/package.json`)), "touchdown")
  } catch {
    throw new Error(
      `Touchdown has no program for ${system}, or optional packages were skipped. Reinstall without --omit=optional.`,
    )
  }
}
