interface Release {
  manifest: { name: string; dependencies?: Record<string, string>; peerDependencies?: Record<string, string> };
}

/**
 * The packages in the order release.yml publishes them: each after the released packages it
 * depends or peers on, otherwise in the given order, so a publish that stops partway never leaves
 * a package on npm whose Tarve dependencies or peers are not.
 */
export function publishOrder<T extends Release>(releases: readonly T[]): T[] {
  const order: T[] = [];
  const byName = new Map(releases.map(entry => [entry.manifest.name, entry]));
  const visiting = new Set<string>();
  const visit = (entry: T): void => {
    if (order.includes(entry)) return;
    if (visiting.has(entry.manifest.name)) throw new Error(`Tarve dependency cycle through ${entry.manifest.name}`);
    visiting.add(entry.manifest.name);
    for (const name of Object.keys({ ...entry.manifest.dependencies, ...entry.manifest.peerDependencies })) {
      const required = byName.get(name);
      if (required) visit(required);
    }
    order.push(entry);
  };
  for (const entry of releases) visit(entry);
  return order;
}
