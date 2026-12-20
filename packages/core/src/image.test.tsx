import { afterAll, afterEach, beforeAll, describe, expect, test } from "bun:test";
import { rawBytePayloads, setRawBytePayloads } from "./bridge/bytes";
import { Image, Window } from "./components";
import { clearImageSourceCache, loadImageSource, serializeImageSource } from "./components/image";
import { compileTree, diffTreeMutations } from "./reconciler";

afterEach(() => clearImageSourceCache());

/** What JSON carries (`TARVE_WIRE=json`, the Go host): image bytes as base64. */
const asJson = (value: unknown): unknown => JSON.parse(JSON.stringify(value));

describe("dynamic image sources", () => {
  test("serializes encoded bytes, data URLs and raw RGBA without a temporary file", () => {
    const bytes = compileTree(
      <Window><Image id="bytes" src={Uint8Array.of(1, 2, 3)} width={10} height={10}/></Window>,
    ).nodes.get("bytes")!;
    expect(bytes.src).toBeUndefined();
    expect(bytes.image?.kind).toBe("encoded");
    expect(asJson(bytes.image?.data)).toBe("AQID");

    const dataUrl = compileTree(
      <Window><Image id="data-url" src="data:image/png;base64,AQID" width={10} height={10}/></Window>,
    ).nodes.get("data-url")!;
    expect(dataUrl.image?.kind).toBe("encoded");
    expect(asJson(dataUrl.image?.data)).toBe("AQID");
    expect(dataUrl.image?.kind === "encoded" ? dataUrl.image.mediaType : undefined).toBe("image/png");

    const rgba = compileTree(
      <Window><Image id="rgba" src={{ rgba: Uint8Array.of(255, 0, 0, 255), width: 1, height: 1, cacheKey: "preview" }}/></Window>,
    ).nodes.get("rgba")!;
    expect(asJson(rgba.image)).toEqual({
      kind: "rgba",
      key: "preview",
      data: "/wAA/w==",
      width: 1,
      height: 1,
    });
  });

  test("rejects malformed RGBA with an actionable error", () => {
    expect(() => compileTree(
      <Window><Image id="bad" src={{ rgba: Uint8Array.of(1, 2, 3), width: 1, height: 1 }}/></Window>,
    )).toThrow("exactly 4 bytes");
  });

  test("onError reaches the node and fallbackSrc replaces a failed source", () => {
    const errors: string[] = [];
    const view = () => <Window><Image id="cover" src="https://example.test/missing.png" fallbackSrc="placeholder.png" onError={event => errors.push(event.message)}/></Window>;
    const first = compileTree(view());
    expect(first.nodes.get("cover")?.src).toBe("https://example.test/missing.png");
    first.handlers.get("cover")?.onError?.({ src: "https://example.test/missing.png", message: "HTTP 404" });
    expect(errors).toEqual(["HTTP 404"]);
    expect(compileTree(view()).nodes.get("cover")?.src).toEndWith("placeholder.png");
    clearImageSourceCache();
    expect(compileTree(view()).nodes.get("cover")?.src).toBe("https://example.test/missing.png");
    const plain = compileTree(<Window><Image id="plain" src="a.png" onError={() => {}}/></Window>);
    expect(plain.handlers.get("plain")?.onError).toBeFunction();
  });

  test("onLoad asks native for load reports, and only on the images that have it", () => {
    const loads: unknown[] = [];
    const tree = compileTree(<Window>
      <Image id="tile" src="https://tiles.test/3/1/2.png" width={256} height={256} onLoad={event => loads.push(event)}/>
      <Image id="plain" src="https://tiles.test/3/1/3.png" width={256} height={256}/>
    </Window>);
    expect(tree.nodes.get("tile")?.reportLoad).toBe(true);
    expect(tree.nodes.get("plain")?.reportLoad).toBeUndefined();
    tree.handlers.get("tile")?.onLoad?.({ src: "https://tiles.test/3/1/2.png", width: 256, height: 256 });
    expect(loads).toEqual([{ src: "https://tiles.test/3/1/2.png", width: 256, height: 256 }]);
    const mutations = diffTreeMutations(tree, compileTree(<Window>
      <Image id="tile" src="https://tiles.test/3/1/2.png" width={256} height={256}/>
      <Image id="plain" src="https://tiles.test/3/1/3.png" width={256} height={256}/>
    </Window>));
    expect(mutations!.map(m => m.type === "patch" ? [m.node.id, m.node.reportLoad ?? false] : m.type)).toEqual([["tile", false]]);
  });

  test("paused reaches an Image or img node, and playing it again patches the node", () => {
    const view = (paused: boolean) => (
      <Window>
        <Image id="spinner" src="spinner.gif" paused={paused}/>
        <img id="intrinsic" src="spinner.webp" paused={paused}/>
      </Window>
    );
    const held = compileTree(view(true));
    expect(held.nodes.get("spinner")?.paused).toBe(true);
    expect(held.nodes.get("intrinsic")?.paused).toBe(true);
    const playing = compileTree(view(false));
    expect(diffTreeMutations(held, playing)!.map(m => m.type === "patch" ? [m.node.id, m.node.paused ?? false] : m.type))
      .toEqual([["spinner", false], ["intrinsic", false]]);
    expect(diffTreeMutations(playing, compileTree(view(false)))).toEqual([]);
  });

  test("passes HTTP(S) URLs to the native side, which fetches them once painted", () => {
    const tree = compileTree(<Window><Image id="remote" src="https://example.test/image.png"/></Window>);
    expect(tree.nodes.get("remote")?.src).toBe("https://example.test/image.png");
    expect(tree.nodes.get("remote")?.image).toBeUndefined();
  });

  test("HTTP loader reuses its bounded cache and forwards AbortSignal", async () => {
    const originalFetch = globalThis.fetch;
    const controller = new AbortController();
    let calls = 0;
    let seenSignal: AbortSignal | null | undefined;
    globalThis.fetch = (async (_input: RequestInfo | URL, init?: RequestInit) => {
      calls++;
      seenSignal = init?.signal;
      return new Response(Uint8Array.of(7, 8, 9), {
        status: 200,
        headers: { "content-type": "image/png", "content-length": "3" },
      });
    }) as typeof fetch;
    try {
      const first = await loadImageSource("https://example.test/image.png", { signal: controller.signal });
      const second = await loadImageSource("https://example.test/image.png");
      expect(calls).toBe(1);
      expect(seenSignal).toBe(controller.signal);
      expect([...first.bytes]).toEqual([7, 8, 9]);
      expect([...second.bytes]).toEqual([7, 8, 9]);
      expect(second.bytes).not.toBe(first.bytes);
      expect(first.mediaType).toBe("image/png");
    } finally {
      globalThis.fetch = originalFetch;
    }
  });

  test("HTTP loader enforces response limits before reading a declared oversized body", async () => {
    const originalFetch = globalThis.fetch;
    globalThis.fetch = (async () => new Response(Uint8Array.of(1, 2, 3), {
      status: 200,
      headers: { "content-length": "1024" },
    })) as unknown as typeof fetch;
    try {
      await expect(loadImageSource("https://example.test/large.png", { maxBytes: 16 })).rejects.toThrow("response limit");
    } finally {
      globalThis.fetch = originalFetch;
    }
  });

  test("HTTP cache still honors a stricter maxBytes on later reads", async () => {
    const originalFetch = globalThis.fetch;
    let calls = 0;
    globalThis.fetch = (async () => {
      calls++;
      return new Response(Uint8Array.of(1, 2, 3, 4), {
        status: 200,
        headers: { "content-length": "4" },
      });
    }) as unknown as typeof fetch;
    try {
      await loadImageSource("https://example.test/cached-limit.png", { maxBytes: 8 });
      await expect(loadImageSource(
        "https://example.test/cached-limit.png",
        { maxBytes: 3 },
      )).rejects.toThrow("3 byte response limit");
      expect(calls).toBe(1);
    } finally {
      globalThis.fetch = originalFetch;
    }
  });
});

describe("image source validation", () => {
  test("RGBA sources must have valid dimensions and exact byte length", () => {
    expect(() => serializeImageSource({ width: 0, height: 1, rgba: new Uint8Array(0) })).toThrow("dimensions");
    expect(() => serializeImageSource({ width: 1.5, height: 1, rgba: new Uint8Array(4) })).toThrow("dimensions");
    expect(() => serializeImageSource({ width: 2, height: 2, rgba: new Uint8Array(4) })).toThrow("exactly 16 bytes");
    const ok = serializeImageSource({ width: 1, height: 1, rgba: new Uint8Array([1, 2, 3, 4]), premultiplied: true });
    expect(ok).toMatchObject({ image: { kind: "rgba", width: 1, height: 1, premultiplied: true } });
  });

  test("encoded sources reject empty bytes and keep the media type in the key", () => {
    expect(() => serializeImageSource(new Uint8Array(0))).toThrow("empty");
    const a = serializeImageSource({ bytes: new Uint8Array([1]), mediaType: "image/png" });
    const b = serializeImageSource({ bytes: new Uint8Array([1]), mediaType: "image/webp" });
    expect("image" in a && "image" in b && a.image.key !== b.image.key).toBe(true);
  });

  test("percent-encoded data URLs decode bytes and UTF-8 text", () => {
    const source = serializeImageSource("data:image/svg+xml,%3Csvg%3E\u00e9");
    expect(source).toMatchObject({ image: { kind: "encoded", mediaType: "image/svg+xml" } });
    const data = "image" in source ? Buffer.from(asJson(source.image.data) as string, "base64").toString("utf8") : "";
    expect(data).toBe("<svg>\u00e9");
    expect(() => serializeImageSource("data:")).toThrow("Invalid image data URL");
  });

  test("empty paths are rejected", () => {
    expect(() => serializeImageSource("")).toThrow("must not be empty");
  });

  test("loadImageSource validates protocol, cache mode and byte limit", async () => {
    await expect(loadImageSource("file:///tmp/a.png")).rejects.toThrow("only HTTP(S)");
    await expect(loadImageSource("https://example.test/a.png", { cache: "bogus" as never })).rejects.toThrow("cache mode");
    await expect(loadImageSource("https://example.test/a.png", { maxBytes: 0 })).rejects.toThrow("maxBytes");
  });
});

// Sources serialize as base64 (JSON, the Go host, a bridge without byte handles) or as a payload
// a bridge puts into native by handle: both behave alike.
describe.each([["base64", false], ["byte handles", true]] as const)("image sources as %s", (_, raw) => {
  const previous = rawBytePayloads();
  beforeAll(() => setRawBytePayloads(raw));
  afterAll(() => setRawBytePayloads(previous));

  test("changing an image's bytes or cache key patches the node", () => {
    const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3]);
    const view = (key: string) => <Window title="i"><Image id="img" src={{ bytes: png, cacheKey: key }} width={10} height={10} /></Window>;
    const a = compileTree(view("a"));
    const b = compileTree(view("b"));
    expect(typeof b.nodes.get("img")?.image?.data).toBe(raw ? "object" : "string");
    expect(diffTreeMutations(a, b)!.map(m => m.type === "patch" ? m.node.id : m.type)).toEqual(["img"]);
    expect(diffTreeMutations(b, compileTree(view("b")))).toEqual([]);
  });

  test("the same bytes rendered again from a new array leave the node alone", () => {
    const view = () => <Window title="i"><Image id="img" src={new Uint8Array([0x89, 0x50, 0x4e, 0x47, 4, 5])} width={10} height={10} /></Window>;
    expect(diffTreeMutations(compileTree(view()), compileTree(view()))).toEqual([]);
  });

  test("pixels changed in place and rendered again under their cache key patch the node", () => {
    const rgba = new Uint8Array([255, 0, 0, 255]);
    const view = () => <Window title="i"><Image id="img" src={{ rgba, width: 1, height: 1, cacheKey: "live" }} width={10} height={10} /></Window>;
    const red = compileTree(view());
    expect(diffTreeMutations(red, compileTree(view()))).toEqual([]);
    rgba.set([0, 255, 0, 255]);
    const green = compileTree(view());
    const patched = diffTreeMutations(red, green)!.map(m => m.type === "patch" ? asJson(m.node.image?.data) : m.type);
    expect(patched).toEqual([Buffer.from([0, 255, 0, 255]).toString("base64")]);
  });
});
