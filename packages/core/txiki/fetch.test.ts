import { afterEach, expect, test } from "bun:test";
import { createFetch } from "./fetch";

const globals = globalThis as { tjs?: unknown };
const own = globals.tjs;
afterEach(() => { globals.tjs = own; });

/** txiki.js's `connect`, to a peer that sends `response` and closes the connection. */
function peer(response: string): void {
  globals.tjs = {
    version: "test",
    async connect() {
      const readable = new ReadableStream<Uint8Array>({ start(controller) { controller.enqueue(new TextEncoder().encode(response)); controller.close(); } });
      return { opened: Promise.resolve({ readable, writable: new WritableStream<Uint8Array>() }), close() {} };
    },
  };
}
const body = async () => (await createFetch(fetch)("http://peer.test/")).text();
const HEAD = "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n";

test("a chunked body ends at its last chunk", async () => {
  peer(`${HEAD}5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n`);
  expect(await body()).toBe("hello world");
});

test.each([
  ["before the first chunk", ""],
  ["between chunks", "5\r\nhello\r\n"],
  ["after a chunk's data", "5\r\nhello"],
  ["inside a chunk", "5\r\nhel"],
])("a chunked body whose connection closes %s fails, not a short body", async (_where, sent) => {
  peer(HEAD + sent);
  await expect(body()).rejects.toThrow("connection closed");
});
