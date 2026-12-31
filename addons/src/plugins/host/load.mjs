// Finds a plugin's entry and imports it. Follows opencode's packages/plugin/src/host.ts and core/src/plugin/module.ts.
import { readFileSync, realpathSync, statSync } from "node:fs"
import { registerHooks, stripTypeScriptTypes } from "node:module"
import path from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"

const ENTRY = "basalt-plugin-entry:"
const MISSING = new Set([
  "ENOENT",
  "ENOTDIR",
  "MODULE_NOT_FOUND",
  "ERR_MODULE_NOT_FOUND",
  "ERR_PACKAGE_PATH_NOT_EXPORTED",
  "ERR_UNSUPPORTED_DIR_IMPORT",
])
const SHARED = /^(effect|@opencode\/plugin)(\/|$)/
/** What the Agent looks for to offer the download. */
const NEEDS_PARTS = "It needs opencode's parts for plugins"

const isFile = (file) => statSync(file, { throwIfNoEntry: false })?.isFile() ?? false

/** A path as a bundler reads it: without its ending, or with the ending it has once it is built. */
function guessed(url) {
  if (!url.startsWith("file:")) return undefined
  const file = fileURLToPath(url)
  const endings = [".ts", ".js", ".mts", ".mjs", "/index.ts", "/index.js", "/index.mjs"]
  const tries = endings.map((e) => file + e)
  if (/\.m?js$/.test(file)) tries.unshift(file.replace(/js$/, "ts"))
  const found = tries.find(isFile)
  return found && pathToFileURL(found).href
}

function resolver(spec) {
  const shared = pathToFileURL(path.join(spec.shared, "from-here.mjs")).href
  const standIn = new URL("./stand-in.mjs", import.meta.url).href
  return (specifier, context, next) => {
    if (specifier.startsWith(ENTRY)) {
      const [parent, wanted] = JSON.parse(decodeURIComponent(specifier.slice(ENTRY.length)))
      return find(wanted, { ...context, parentURL: parent })
    }
    if (SHARED.test(specifier)) {
      // one copy for the plugin and all it brings, as opencode gives it
      for (const parentURL of [shared, context.parentURL]) {
        try {
          return next(specifier, { ...context, parentURL })
        } catch (error) {
          if (!MISSING.has(error.code)) throw error
        }
      }
      if (/^@opencode\/plugin(\/(effect|promise)(\/(plugin|tool))?|\/tool)?$/.test(specifier))
        return { url: standIn, format: "module", shortCircuit: true }
      throw new Error(`${NEEDS_PARTS} (${specifier}).`)
    }
    return find(specifier, context)

    function find(wanted, from) {
      try {
        return next(wanted, from)
      } catch (error) {
        if (!MISSING.has(error.code) || !/^(\.{0,2}\/|file:)/.test(wanted)) throw error
        const url = guessed(new URL(wanted, from.parentURL).href)
        if (!url) throw error
        return next(url, from)
      }
    }
  }
}

function typescript(url, context, next) {
  if (!/^file:.*\.m?ts(\?|$)/.test(url)) return next(url, context)
  // Node itself refuses TypeScript in node_modules, where packages may bring it
  const source = readFileSync(fileURLToPath(url), "utf8")
  return { format: "module", source: stripTypeScriptTypes(source), shortCircuit: true }
}

/** The places the entry may be at, each as what to import and from where. */
function places(spec) {
  if (isFile(spec.directory)) return [[pathToFileURL(spec.directory).href, undefined]]
  const at = realpathSync(spec.directory)
  const parent = pathToFileURL(path.join(at, "from-here.mjs")).href
  const names = (name) => [`${name}/server`, name].map((n) => [n, parent])
  if (spec.name) return names(spec.name)
  let manifest = {}
  try {
    manifest = JSON.parse(readFileSync(path.join(at, "package.json"), "utf8"))
  } catch {
    // one that cannot be read counts as none
  }
  if (typeof manifest.name === "string" && manifest.exports != null) return names(manifest.name)
  return ["./server", "./index"].map((n) => [n, parent])
}

export async function load(spec) {
  registerHooks({ resolve: resolver(spec), load: typescript })
  for (const [wanted, parent] of places(spec)) {
    const entry = parent ? ENTRY + encodeURIComponent(JSON.stringify([parent, wanted])) : wanted
    let url
    try {
      url = import.meta.resolve(entry)
      if (!isFile(fileURLToPath(url))) continue
    } catch (error) {
      if (MISSING.has(error.code)) continue
      throw error
    }
    const plugin = (await imported(url)).default
    const known = typeof plugin?.id === "string" && [plugin.setup, plugin.effect].some((f) => typeof f === "function")
    if (!known) throw new Error("Plugin must export a default definition with an id and an effect or setup function.")
    return plugin
  }
  throw new Error(`Plugin entrypoint not found: ${spec.target}`)
}

async function imported(url) {
  try {
    return await import(url)
  } catch (error) {
    // the stand-in has only what most plugins take from the package
    if (error instanceof SyntaxError && /@opencode\/plugin.*does not provide an export/.test(error.message))
      throw new Error(`${NEEDS_PARTS} (${error.message}).`)
    throw error
  }
}
