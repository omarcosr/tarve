import { describe, expect, test } from "bun:test";
import { publishOrder } from "./publish-order";

const release = (name: string, dependencies?: Record<string, string>, peerDependencies?: Record<string, string>) => ({ manifest: { name, dependencies, peerDependencies } });

describe("publish order", () => {
  test("@tarve/core goes after the @tarve/android-runtime it depends on, its companions after it", () => {
    const releases = [
      release("@tarve/core", { "@tarve/android-runtime": "1.0.0", esbuild: "0.25.0" }),
      release("@tarve/android-runtime"),
      release("@tarve/headless"),
      release("@tarve/test", undefined, { "@tarve/core": "^1.0.0", "@tarve/headless": "^1.0.0" }),
      release("@tarve/transitions", undefined, { "@tarve/router": "^1.0.0" }),
      release("@tarve/router", undefined, { "@tarve/core": "^1.0.0" }),
    ];
    expect(publishOrder(releases).map(({ manifest }) => manifest.name)).toEqual(["@tarve/android-runtime", "@tarve/core", "@tarve/headless", "@tarve/test", "@tarve/router", "@tarve/transitions"]);
  });

  test("a cycle is an error", () => {
    expect(() => publishOrder([release("a", { b: "1" }), release("b", undefined, { a: "1" })])).toThrow("Tarve dependency cycle");
  });
});
