// The tools of a plugin: their schemas, the check of what a model sends, and what a call answers. Follows opencode's
// packages/core/src/tool.ts and tool/runtime.ts.
import path from "node:path"
import { createRequire } from "node:module"
import { pathToFileURL } from "node:url"

const isStandard = (s) => s != null && (typeof s === "object" || typeof s === "function") && "~standard" in s
const isEffect = (s) => s != null && !isStandard(s) && "ast" in s

export const effect = () => import("effect")

export const named = (tool) => {
  const name = tool.name.replace(/[^a-zA-Z0-9_-]/g, "_")
  return tool.options?.namespace === undefined ? name : `${tool.options.namespace.replaceAll(".", "_")}_${name}`
}

export class Tools {
  #known = new Map()
  #schemas = new WeakMap()

  constructor(directory) {
    this.require = createRequire(pathToFileURL(path.join(directory, "from-here.mjs")))
  }

  /** The tools after every transform, by the name a model calls them. */
  set(known) {
    this.#known = known
  }
  get known() {
    return [...this.#known].map(([id, tool]) => ({ ...tool, id }))
  }

  async #schema(input) {
    if (input == null) return { type: "object", properties: {} }
    if (this.#schemas.has(input)) return this.#schemas.get(input)
    const made = await this.#made(input)
    this.#schemas.set(input, made)
    return made
  }

  async #made(input) {
    if (isStandard(input)) {
      const { jsonSchema, vendor } = input["~standard"]
      if (jsonSchema) return jsonSchema.input({ target: "draft-2020-12" })
      if (vendor !== "zod") throw new Error(`Schema vendor "${vendor}" does not support JSON Schema conversion`)
      const zod = await import(pathToFileURL(this.require.resolve("zod/v4/core")).href)
      return zod.toJSONSchema(input, { target: "draft-2020-12", io: "input" })
    }
    if (!isEffect(input)) return input
    const { Schema } = await effect()
    const { schema, definitions } = Schema.toJsonSchemaDocument(input, { onExcessProperty: "error" })
    if (schema.not) return { type: "object", properties: {}, additionalProperties: false }
    return Object.keys(definitions).length ? { ...schema, $defs: definitions } : schema
  }

  async listed() {
    const tools = []
    for (const [name, tool] of this.#known) {
      try {
        tools.push({ name, description: tool.description, inputSchema: await this.#schema(tool.input) })
      } catch (error) {
        // the others are still of use
        console.error(`${name}: ${error.message}`)
      }
    }
    return { tools }
  }

  async #checked(name, schema, value) {
    let issues = []
    if (isStandard(schema)) {
      const result = await schema["~standard"].validate(value)
      if (!result.issues) return result.value
      issues = result.issues.map((i) => [i.path?.map((p) => p?.key ?? p).join(".") || "root", i.message])
    } else if (isEffect(schema)) {
      const { Effect, Schema } = await effect()
      try {
        return await Effect.runPromise(Schema.decodeUnknownEffect(schema)(value, { errors: "all" }))
      } catch (error) {
        issues = [["root", error.message]]
      }
    } else {
      issues = (schema?.required ?? []).filter((k) => value[k] === undefined).map((k) => [k, "Missing key"])
      if (!issues.length) return value
    }
    const lines = issues.slice(0, 5).map(([at, why]) => `- ${at}: ${why}`)
    throw new Error(
      `Invalid arguments for tool "${name}":\n${lines.join("\n")}\n\nArguments provided:\n` +
        `${JSON.stringify(value, null, 2)}\n\nUpdate the arguments and call the tool again.`,
    )
  }

  async #output(schema, output) {
    if (!isEffect(schema)) return output
    const { Effect, Schema } = await effect()
    return Effect.runPromise(Schema.encodeEffect(schema)(output))
  }

  async run(name, value, context) {
    const tool = this.#known.get(name)
    if (!tool) throw new Error(`Tool is not available for this request: ${name}`)
    const input = await this.#checked(name, tool.input, value ?? {})
    const nested = { call: (other, input) => this.run(other, input, context) }
    const result = (await tool.execute(input, { ...context, tool: nested })) ?? {}
    if (tool.output !== undefined && !("output" in result)) throw new Error("Tool did not return its declared output")
    return { ...result, output: await this.#output(tool.output, result.output) }
  }

  async call({ name, arguments: input, _meta: at }, signal) {
    const context = {
      sessionID: at?.session ?? "",
      agent: "build",
      messageID: at?.message ?? "",
      id: at?.call ?? "",
      signal,
      progress: async () => {},
    }
    try {
      const result = await this.run(name, input, context)
      return { content: parts(result).map(told) }
    } catch (error) {
      return { isError: true, content: [{ type: "text", text: error?.message || String(error) }] }
    }
  }
}

/** The content of a result as opencode's `normalizeContent` has it. */
export function parts({ content, output }) {
  if (typeof content === "string") return [{ type: "text", text: content }]
  if (content?.length) return content
  const text = typeof output === "string" ? output : (JSON.stringify(output) ?? "")
  return [{ type: "text", text }]
}

function told(part) {
  if (part.type === "text") return part
  const [, data] = /^data:[^,]*;base64,(.*)$/s.exec(part.uri) ?? []
  if (data === undefined) return { type: "text", text: part.uri }
  if (part.mime.startsWith("image/")) return { type: "image", data, mimeType: part.mime }
  return { type: "resource", resource: { uri: part.name ?? "content", mimeType: part.mime, blob: data } }
}
