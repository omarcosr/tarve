import { expect, test } from "bun:test";
import { Lines, is } from "./steps";

test("a line printed before a fence can't stand for a later step's", async () => {
  let push!: (text: string) => void;
  let end!: () => void;
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      push = text => controller.enqueue(new TextEncoder().encode(text));
      end = () => controller.close();
    },
  });
  const lines = new Lines("app", stream);
  // A held D-pad repeated before its release.
  push("focus left\nfocus right\nrest\n");
  expect(await lines.next("D-pad right focuses the first button", is("focus left"))).toBe("focus left");
  expect(await lines.next("the controller at rest", is("rest"), true)).toBe("rest");
  end();
  await expect(lines.next("D-pad right moves to the second", is("focus right"))).rejects.toThrow("it ended");
  expect(lines.unexpected()).toEqual(["focus right"]);
});
