// What most plugins take from @opencode/plugin, for a computer without the package.
export const Plugin = { define: (plugin) => plugin }

class ToolError extends Error {
  _tag = "Tool.Error"
  constructor({ message, error, metadata } = {}) {
    super(message)
    Object.assign(this, { error, metadata })
  }
}
export const Tool = { Error: ToolError }
export const define = Plugin.define
export { ToolError as Error }
