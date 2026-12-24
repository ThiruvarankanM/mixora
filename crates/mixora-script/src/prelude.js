(host) => {
  const { parse, stringify } = JSON;
  const text = (value) =>
    typeof value === "string" || value instanceof Error
      ? String(value)
      : (stringify(value) ?? String(value));
  const log = (...values) => host.log(values.map(text).join(" "));
  const apply = (action) => parse(host.apply(stringify(action) ?? "null"));
  const functions = Object.freeze({
    __proto__: null,
    apply,
    log,
    state: () => parse(host.state()),
    sleep: (time) => host.sleep(Number(time)),
    next_event: (limit) => parse(host.next_event(limit === undefined ? null : Number(limit))),
  });
  // mixora.set_preview({ input: 2 })
  const get = (_, name) => {
    if (name in functions) return functions[name];
    // Asked by await, which would take it for a promise.
    if (typeof name !== "string" || name === "then") return undefined;
    return (fields) => apply({ ...fields, action: name });
  };
  globalThis.mixora = new Proxy(functions, { get });
  globalThis.console = { log, info: log, warn: log, error: log, debug: log };
};
