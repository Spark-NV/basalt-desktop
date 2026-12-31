// A request as opencode's `context` hook sees it, and back. What a hook leaves alone is sent as it was. The shapes are
// those of opencode's packages/ai/src/schema/messages.ts.
import { ours, theirs } from "./names.mjs"

const parsed = (text) => {
  try {
    return JSON.parse(text || "{}")
  } catch {
    return text
  }
}

function content(value) {
  if (typeof value === "string") return value ? [{ type: "text", text: value }] : []
  return (value ?? []).map((p) =>
    p.type === "text" ? { ...p } : { type: "media", media: { source: { type: "url", url: p.image_url.url } } },
  )
}

const words = (parts) => parts.flatMap((p) => (p.type === "text" ? [p.text] : [])).join("\n")

function shown(message, names) {
  if (message.role === "tool") {
    const id = message.tool_call_id
    const [text, media] = [content(message.content), content(message.content).filter((p) => p.type === "media")]
    const result = { type: "tool-result", id, name: names.get(id) ?? "", result: { type: "text", value: words(text) } }
    return { role: "tool", content: [result, ...media] }
  }
  const calls = (message.tool_calls ?? []).map((c) => {
    const { name, input } = theirs(c.function.name, parsed(c.function.arguments))
    names.set(c.id, name)
    return { type: "tool-call", id: c.id, name, input }
  })
  return { role: message.role, content: [...content(message.content), ...calls] }
}

const picture = (p) => ({ type: "image_url", image_url: { url: p.media?.source?.url } })

function sent(message) {
  const parts = typeof message.content === "string" ? content(message.content) : (message.content ?? [])
  const media = parts.filter((p) => p.type === "media" && p.media?.source?.url)
  const body = (text) => (media.length ? [{ type: "text", text }, ...media.map(picture)] : text)
  const results = parts.filter((p) => p.type === "tool-result")
  if (results.length)
    return results.map((r) => {
      const { type, value } = r.result ?? {}
      const text = typeof value === "string" ? value : type === "content" ? words(value ?? []) : JSON.stringify(value)
      return { role: "tool", tool_call_id: r.id, content: body(text ?? "") }
    })
  const calls = parts
    .filter((p) => p.type === "tool-call")
    .map((p) => {
      const { name, input } = ours(p.name, p.input)
      return { id: p.id, type: "function", function: { name, arguments: JSON.stringify(input ?? {}) } }
    })
  return [{ role: message.role, content: body(words(parts)), ...(calls.length ? { tool_calls: calls } : {}) }]
}

export function enter({ messages, tools }) {
  const at = messages.findIndex((m) => m.role !== "system")
  const head = messages.slice(0, at < 0 ? messages.length : at)
  const names = new Map()
  const rest = messages.slice(head.length).map((m) => ({ before: m, now: shown(m, names) }))
  const event = {
    system: head.map((m) => ({ type: "text", text: m.content })),
    messages: rest.map((r) => r.now),
    options: {},
    tools: Object.fromEntries(
      tools.map(({ function: f }) => [theirs(f.name).name, { description: f.description, input: f.parameters }]),
    ),
  }
  const before = new Map(rest.map((r) => [r.now, { message: r.before, seen: JSON.stringify(r.now) }]))
  return { event, before, tools }
}

export function leave({ event, before, tools }) {
  const system = event.system.map((p) => p.text).filter(Boolean)
  const messages = event.messages.flatMap((m) => {
    const known = before.get(m)
    return known && known.seen === JSON.stringify(m) ? [known.message] : sent(m)
  })
  // a call without its result, or a result without its call, ends the request at the engine
  const calls = new Set(messages.flatMap((m) => (m.tool_calls ?? []).map((c) => c.id)))
  const results = new Set(messages.flatMap((m) => (m.role === "tool" ? [m.tool_call_id] : [])))
  const whole = messages
    .filter((m) => m.role !== "tool" || calls.has(m.tool_call_id))
    .map((m) => {
      if (!m.tool_calls || m.tool_calls.every((c) => results.has(c.id))) return m
      const { tool_calls, ...rest } = m
      const kept = tool_calls.filter((c) => results.has(c.id))
      return kept.length ? { ...rest, tool_calls: kept } : rest
    })
  const left = tools.flatMap((t) => {
    const now = event.tools[theirs(t.function.name).name]
    return now ? [{ ...t, function: { ...t.function, description: now.description, parameters: now.input } }] : []
  })
  const head = system.length ? [{ role: "system", content: system.join("\n\n") }] : []
  return { messages: [...head, ...whole], tools: left }
}
