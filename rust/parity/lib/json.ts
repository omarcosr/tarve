/** Keys sorted at every level; objects deeper than `inlineDepth` on one line. Ends with a newline. */
export function stableJson(value: unknown, inlineDepth = Infinity): string {
  return format(sortKeys(value), 0, inlineDepth) + "\n";
}

export function sortKeys(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(sortKeys);
  if (value && typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const key of Object.keys(value).sort()) {
      const item = (value as Record<string, unknown>)[key];
      if (item !== undefined) out[key] = sortKeys(item);
    }
    return out;
  }
  return value;
}

function format(value: unknown, depth: number, inlineDepth: number): string {
  if (depth >= inlineDepth || value === null || typeof value !== "object") return JSON.stringify(value);
  const pad = "  ".repeat(depth + 1), end = "  ".repeat(depth);
  if (Array.isArray(value)) {
    if (!value.length) return "[]";
    if (value.every(item => item === null || typeof item !== "object")) return JSON.stringify(value);
    return "[\n" + value.map(item => pad + format(item, depth + 1, inlineDepth)).join(",\n") + "\n" + end + "]";
  }
  const entries = Object.entries(value);
  if (!entries.length) return "{}";
  return "{\n" + entries.map(([key, item]) => pad + JSON.stringify(key) + ": " + format(item, depth + 1, inlineDepth)).join(",\n") + "\n" + end + "}";
}
