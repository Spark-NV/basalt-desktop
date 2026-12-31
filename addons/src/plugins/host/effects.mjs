// Runs a plugin written with Effect on the context the others get: its calls answer Effects, and what it hands over is
// run as one. The way back is opencode's packages/plugin/src/promise/adapter.ts.
export async function effects({ Effect, Stream }, plugin, context) {
  const later = (call) => Effect.tryPromise({ try: call, catch: (error) => error })
  const surely = (call) => Effect.promise(call)
  const run = (callback) => (event) => Effect.runPromise(callback(event))
  const handedOver = (tool) => ({
    ...tool,
    execute: (input, at) => {
      const call = tool.execute(input, {
        ...at,
        progress: () => Effect.void,
        tool: { call: (name, input) => later(() => at.tool.call(name, input)) },
      })
      return Effect.runPromise(call, { signal: at.signal })
    },
  })
  const editor = (real) => ({
    ...real,
    ...(real.add ? { add: (one) => real.add(one.execute ? handedOver(one) : one) } : {}),
  })
  const registration = (made) => surely(() => made.then((r) => ({ dispose: surely(() => r.dispose()) })))

  const wrap = (value) =>
    new Proxy(value, {
      get(target, key) {
        const real = target[key]
        if (typeof real !== "function") return real
        if (key === "transform") return (edit) => registration(real((e) => void edit(editor(e))))
        if (key === "hook") return (name, callback) => registration(real(name, run(callback)))
        if (key === "subscribe") return () => Stream.never
        if (key === "reload") return () => surely(() => real())
        const inner = wrap(real)
        return new Proxy((...args) => later(() => real(...args)), { get: (_, k) => inner[k] })
      },
    })

  const plain = new Set(["app", "location", "options"])
  const given = Object.fromEntries(Object.entries(context).map(([k, v]) => [k, plain.has(k) ? v : wrap(v)]))
  const stop = new AbortController()
  let over
  await new Promise((resolve, reject) => {
    const whole = Effect.scoped(
      Effect.andThen(Effect.andThen(plugin.effect(given), Effect.sync(resolve)), Effect.never),
    )
    over = Effect.runPromise(whole, { signal: stop.signal }).catch(reject)
  })
  return async () => {
    stop.abort()
    await over
  }
}
