// What a plugin's `setup` gets, and what Basalt asks of the plugin. Follows opencode's packages/plugin/src/promise. What
// Basalt has no counterpart for is noted, so that the Add-ons page can say so, and answers with an error when it is
// called.
import { AsyncLocalStorage } from "node:async_hooks"
import { mkdirSync, readFileSync, renameSync, statSync, writeFileSync } from "node:fs"
import path from "node:path"
import { enter, leave } from "./messages.mjs"
import { ours, theirs } from "./names.mjs"
import { effect, named, parts, Tools } from "./tools.mjs"

const HOOKS = {
  tool: ["execute.before", "execute.after"],
  session: ["prompt", "context"],
  shell: ["create.before"],
}
const DOMAINS =
  "agent aisdk credential event experimental generate integration model permission plugin provider reference rpc vcs " +
  "websearch worktree"

/** Edits that are made again on a fresh value whenever one is added, removed or reloaded. */
class Edits {
  #all = new Set()
  constructor(changed) {
    this.changed = changed
  }
  api(more) {
    const add = async (edit) => {
      this.#all.add(edit)
      this.changed()
      return { dispose: async () => void (this.#all.delete(edit) && this.changed()) }
    }
    return { transform: add, reload: async () => this.changed(), ...more }
  }
  run(editor) {
    for (const edit of this.#all) edit(editor)
  }
}

const filled = (value) => {
  if (typeof value === "string") return value.replace(/\{env:([^}]+)\}/g, (_, name) => process.env[name] ?? "")
  if (Array.isArray(value)) return value.map(filled)
  if (value && typeof value === "object")
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, filled(v)]))
  return value
}

export class Host {
  #hooks = new Map()
  #missing = new Set()
  #commands = new Map()
  #servers = new Map()
  #asked = new AsyncLocalStorage()
  #started = false
  #stop = async () => {}
  skills = new Map()

  constructor(spec, changed) {
    this.spec = spec
    this.told = changed
    const root = statSync(spec.directory).isFile() ? path.dirname(spec.directory) : spec.directory
    this.tools = new Tools(root)
  }

  #note(what) {
    this.#missing.add(what)
  }
  #changed() {
    if (this.#started) this.told()
  }

  async start(plugin) {
    this.id = plugin.id
    const context = this.#context()
    if (plugin.setup) {
      const stop = await plugin.setup(context)
      if (typeof stop === "function") this.#stop = async () => stop()
    } else {
      const { effects } = await import("./effects.mjs")
      this.#stop = await effects(await effect(), plugin, context)
    }
    this.#started = true
  }
  stop() {
    return this.#stop()
  }

  about() {
    const servers = [...this.#servers].map(([name, config]) => ({ name, config }))
    return { id: this.id, hooks: [...this.#hooks.keys()], missing: [...this.#missing], servers }
  }

  commandList() {
    return { prompts: [...this.#commands.values()].map(({ name, description }) => ({ name, description })) }
  }

  /** Run a command. What it asks in the chat is the answer. */
  async command({ name, arguments: { text = "", session = "" } = {} }) {
    const command = this.#commands.get(name)
    if (!command) throw new Error(`There is no command ${name}`)
    const asked = []
    const input = { sessionID: session, prompt: { text }, delivery: "queue" }
    await this.#asked.run(asked, () => command.execute(input))
    return { messages: asked.map((text) => ({ role: "user", content: { type: "text", text } })) }
  }

  #context() {
    const directory = process.cwd()
    const location = { directory, project: { id: "", directory, canonical: directory } }
    const all = async (map) => ({ location: { directory: location.directory }, data: [...map.values()] })
    const map = (known, key, changed) => ({
      list: () => [...known.values()],
      get: (id) => known.get(id),
      add: (one) => void known.set(one[key], one),
      update: (id, edit) => (known.has(id) ? void edit(known.get(id)) : changed(id)),
      remove: (id) => (known.delete(id) ? undefined : changed(id)),
    })
    const others = (what) => () => this.#note(`changes to the ${what} of others`)

    const tools = new Edits(() => {
      const known = new Map()
      const wrap = (id) => known.has(id) && { ...known.get(id), id }
      tools.run({
        ...map(known, "id", others("tools")),
        list: () => [...known.keys()].map(wrap),
        get: (id) => wrap(id) || undefined,
        namespace: () => {},
        add: (tool) => void known.set(named(tool), { ...tool }),
      })
      this.tools.set(known)
      this.#changed()
    })
    const skills = new Edits(() => {
      const known = new Map()
      skills.run(map(known, "id", others("skills")))
      this.skills = known
      this.#changed()
    })
    const commands = new Edits(() => {
      const known = new Map()
      commands.run({ add: (one) => void known.set(one.name, one) })
      this.#commands = known
      this.#changed()
    })
    const servers = new Edits(() => {
      const known = new Map()
      const editor = map(known, "", others("MCP servers"))
      servers.run({ ...editor, list: () => [...known], set: (name, config) => void known.set(name, config) })
      this.#servers = known
      this.#changed()
    })

    const ask = async ({ text }) => {
      const asked = this.#asked.getStore()
      if (!asked) throw new Error("In Basalt a plugin writes to the chat only while one of its commands runs")
      asked.push(text)
      return { data: {} }
    }
    const context = {
      app: { name: "basalt", version: this.spec.version, channel: "latest" },
      location,
      options: filled(this.spec.options ?? {}),
      storage: this.#storage(),
      tool: tools.api({ list: async () => this.tools.known, hook: this.#on("tool") }),
      skill: skills.api({ list: () => all(this.skills) }),
      command: commands.api({ list: () => all(this.#commands) }),
      mcp: servers.api({ list: async () => ({ location, data: [] }) }),
      shell: this.#absent("shell", { hook: this.#on("shell") }),
      session: this.#absent("session", { hook: this.#on("session"), prompt: ask, synthetic: ask }),
    }
    for (const domain of DOMAINS.split(" ")) context[domain] = this.#absent(domain, {})
    context.event = this.#absent("event", { subscribe: () => (this.#note("event.subscribe"), silence()) })
    return context
  }

  /** A part of the context where only `known` works. */
  #absent(at, known) {
    const call = async () => {
      this.#note(at)
      throw new Error(`Basalt has no ctx.${at} for plugins`)
    }
    return new Proxy(Object.assign(call, known), {
      get: (target, key) => {
        if (Object.hasOwn(known, key)) return known[key]
        // a promise would ask for `then`
        if (typeof key !== "string" || key === "then") return undefined
        const name = `${at}.${key}`
        if (key === "transform" || key === "hook")
          return async (what) => {
            this.#note(key === "hook" ? `${name} ${what}` : name)
            return { dispose: async () => {} }
          }
        if (key === "reload") return async () => {}
        return this.#absent(name, {})
      },
    })
  }

  #on(domain) {
    return async (name, callback) => {
      if (!HOOKS[domain].includes(name)) this.#note(`${domain}.hook ${name}`)
      const key = `${domain}.${name}`
      const all = this.#hooks.get(key) ?? []
      this.#hooks.set(key, all)
      all.push(callback)
      return { dispose: async () => void all.splice(all.indexOf(callback) >>> 0, 1) }
    }
  }

  /** Let the plugin change what is about to happen. Empty when it has no hook for it. */
  async hook(name, given) {
    const hooks = this.#hooks.get(name)
    if (!hooks?.length) return undefined
    const { session = "", message = "", call = "", ...rest } = given
    const at = { sessionID: session, messageID: message, agent: "build" }
    const run = async (event) => {
      for (const hook of [...hooks]) await hook(event)
      return event
    }
    if (name === "session.context") {
      const request = enter(rest)
      await run(Object.assign(request.event, { ...at, model: { id: rest.model, providerID: "basalt" } }))
      return leave(request)
    }
    if (name === "session.prompt") {
      const event = await run({ ...at, prompt: { text: rest.text }, delivery: "queue" })
      return { text: event.prompt.text }
    }
    if (name === "shell.create.before") {
      const event = await run({ ...rest, timeout: 0, shell: "sh", env: {} })
      if (event.command !== rest.command) this.#note("shell.hook create.before for another command")
      return { env: Object.fromEntries(Object.entries(event.env).filter(([, v]) => typeof v === "string")) }
    }
    const { name: tool, input } = theirs(rest.tool, rest.input)
    const event = { ...at, id: call, codemode: false, tool, input }
    if (name === "tool.execute.before") {
      try {
        await run(event)
      } catch (error) {
        return { refused: error?.message || String(error) }
      }
      const { name: now, input: changed } = ours(event.tool, event.input)
      return { tool: now, input: changed }
    }
    const { text, failed } = rest
    const result = { content: [{ type: "text", text }] }
    const outcome = failed ? { status: "error", error: { message: text } } : { status: "completed", result }
    await run(Object.assign(event, outcome))
    const said = parts(event.result ?? {})
    return { text: failed ? event.error.message : said.map((p) => p.text ?? p.uri).join("\n") }
  }

  #storage() {
    const file = path.join(this.spec.data, `${this.id.replace(/[^a-zA-Z0-9_.-]/g, "_")}.json`)
    const read = () => {
      try {
        return JSON.parse(readFileSync(file, "utf8"))
      } catch (error) {
        if (error.code === "ENOENT") return {}
        throw error
      }
    }
    // read anew each time: the plugin may run for several projects at once
    const change = (edit) => {
      const all = read()
      edit(all)
      mkdirSync(this.spec.data, { recursive: true, mode: 0o700 })
      writeFileSync(`${file}.${process.pid}`, JSON.stringify(all), { mode: 0o600 })
      renameSync(`${file}.${process.pid}`, file)
    }
    return {
      get: async (key) => (Object.hasOwn(read(), key) ? read()[key] : undefined),
      set: async (key, value) => change((all) => (all[key] = value)),
      remove: async (key) => change((all) => delete all[key]),
      scan: async ({ prefix, after = "", limit = 100 }) => {
        const all = read()
        const keys = Object.keys(all).filter((k) => k.startsWith(prefix) && k > after).sort()
        const entries = keys.slice(0, limit).map((key) => ({ key, value: all[key] }))
        return { entries, ...(keys.length > limit ? { next: keys[limit - 1] } : {}) }
      },
    }
  }
}

/** Events that never come. */
function silence() {
  return {
    [Symbol.asyncIterator]() {
      let end = () => {}
      const over = new Promise((resolve) => (end = () => resolve({ done: true, value: undefined })))
      return { next: () => over, return: async () => (end(), over) }
    },
  }
}
