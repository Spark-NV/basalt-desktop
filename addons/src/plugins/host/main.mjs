// Runs one opencode plugin for Basalt. It speaks MCP on standard input and output: the plugin's tools are MCP tools,
// its commands are prompts, and `plugin/hook` asks what it wants to change. Started by addons/src/plugins/mod.rs.
import * as module from "node:module"

const send = process.stdout.write.bind(process.stdout)
const say = (message) => send(JSON.stringify({ jsonrpc: "2.0", ...message }) + "\n")
// what a plugin prints is no message
process.stdout.write = process.stderr.write.bind(process.stderr)
globalThis.console = new console.Console(process.stderr, process.stderr)

if (!module.registerHooks || !module.stripTypeScriptTypes) {
  console.error(`Plugins need Node.js 22.15 or newer. This is ${process.version}.`)
  process.exit(1)
}

const spec = JSON.parse(Buffer.from(process.env.BASALT_PLUGIN ?? "", "base64").toString())
delete process.env.BASALT_PLUGIN

const { load } = await import("./load.mjs")
const { Host } = await import("./context.mjs")

const host = new Host(spec, () => {
  for (const kind of ["tools", "prompts"]) say({ method: `notifications/${kind}/list_changed` })
})
const running = new Map()

const answers = {
  async initialize() {
    await host.start(await load(spec))
    return {
      protocolVersion: "2025-11-25",
      serverInfo: { name: "basalt-plugin", version: "1" },
      capabilities: {
        tools: { listChanged: true },
        prompts: { listChanged: true },
        resources: {},
        extensions: { "io.modelcontextprotocol/skills": {} },
      },
      instructions: JSON.stringify(host.about()),
    }
  },
  ping: () => ({}),
  "tools/list": () => host.tools.listed(),
  "tools/call": (p, signal) => host.tools.call(p, signal),
  "prompts/list": () => host.commandList(),
  "prompts/get": (p) => host.command(p),
  "skills/list": () => ({ skills: [...host.skills.values()] }),
  "plugin/hook": (p) => host.hook(p.name, p.event),
}

async function answer({ id, method, params }) {
  const stop = new AbortController()
  running.set(id, stop)
  try {
    if (!answers[method]) return say({ id, error: { code: -32601, message: `Unknown method ${method}` } })
    say({ id, result: (await answers[method](params ?? {}, stop.signal)) ?? {} })
  } catch (error) {
    say({ id, error: { code: -32000, message: error?.message || String(error) } })
  } finally {
    running.delete(id)
  }
}

// what a plugin leaves unhandled must not end it
process.on("unhandledRejection", (error) => console.error(error))

let rest = ""
process.stdin.setEncoding("utf8")
process.stdin.on("data", (piece) => {
  const lines = (rest + piece).split("\n")
  rest = lines.pop()
  for (const line of lines.filter(Boolean)) {
    const message = JSON.parse(line)
    if (message.id !== undefined && message.method) void answer(message)
    else if (message.method === "notifications/cancelled") running.get(message.params?.requestId)?.abort()
  }
})
process.stdin.on("end", async () => {
  await host.stop().catch((error) => console.error(error))
  process.exit(0)
})
