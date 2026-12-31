// The tools of Basalt under the names and arguments opencode has for them, which is how plugins know them.
const TOOLS = {
  run: ["shell", {}],
  read: ["read", { from: "offset" }],
  write: ["write", {}],
  edit: ["edit", { old: "oldString", new: "newString" }],
  search: ["grep", { query: "pattern" }],
  task: ["subagent", { task: "prompt" }],
}

const flipped = (names) => Object.fromEntries(Object.entries(names).map(([a, b]) => [b, a]))
const BACK = Object.fromEntries(Object.entries(TOOLS).map(([name, [theirs, args]]) => [theirs, [name, flipped(args)]]))

function renamed(table, name, input, seconds) {
  if (!Object.hasOwn(table, name)) return { name, input }
  const [other, args] = table[name]
  if (!input || typeof input !== "object") return { name: other, input }
  const out = Object.fromEntries(Object.entries(input).map(([k, v]) => [Object.hasOwn(args, k) ? args[k] : k, v]))
  const timed = name === "run" || name === "shell"
  if (timed && typeof out.timeout === "number") out.timeout = Math.ceil(out.timeout * seconds)
  return { name: other, input: out }
}

export const theirs = (name, input) => renamed(TOOLS, name, input, 1000)
export const ours = (name, input) => renamed(BACK, name, input, 1 / 1000)
