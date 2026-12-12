import { expect, test } from "bun:test";
import { remoteLibrary } from "./remote";

test("remote calls frame requests and copy buffer results as the C ABI does", () => {
  const response = new Uint8Array(8 + 5);
  const view = new DataView(response.buffer);
  view.setInt32(0, 5, true);
  view.setUint32(4, 5, true);
  response.set(new TextEncoder().encode("hello"), 8);
  const written: number[] = [];
  let position = 0;
  const library = remoteLibrary(-1, {
    write(source, offset, length) { written.push(...source.subarray(offset, offset + length)); return length; },
    // One byte at a time: partial reads must be completed.
    read(target, offset) { target[offset] = response[position++]!; return 1; },
  });
  const buffer = new Uint8Array(16);
  expect(library.symbols.tarve_poll_events(buffer, buffer.length)).toBe(5);
  expect(new TextDecoder().decode(buffer.subarray(0, 5))).toBe("hello");
  // op 3 (poll), payload length 4, capacity 16.
  expect(written).toEqual([3, 4, 0, 0, 0, 16, 0, 0, 0]);
});

test("byte handles go over the socket as the host reads them (native/src/android/bun_host.rs)", () => {
  /** The host's answers, in order: a result and its bytes. */
  const answers = [[7, []], [3, [9, 8, 7]], [1, []]] as const;
  const response = answers.flatMap(([result, bytes]) => {
    const header = new Uint8Array(8);
    new DataView(header.buffer).setInt32(0, result, true);
    new DataView(header.buffer).setUint32(4, bytes.length, true);
    return [...header, ...bytes];
  });
  const written: number[] = [];
  let position = 0;
  const library = remoteLibrary(-1, {
    write(source, offset, length) { written.push(...source.subarray(offset, offset + length)); return length; },
    read(target, offset, length) {
      const chunk = response.slice(position, position + length);
      target.set(chunk, offset);
      position += chunk.length;
      return chunk.length;
    },
  });
  expect(library.symbols.tarve_bytes_put(new Uint8Array([1, 2, 3, 4]), 3)).toBe(7);
  const out = new Uint8Array(3);
  expect(library.symbols.tarve_bytes_take(7, out, 3)).toBe(3);
  expect(out).toEqual(new Uint8Array([9, 8, 7]));
  expect(library.symbols.tarve_bytes_release(7)).toBe(1);
  expect(written).toEqual([
    8, 3, 0, 0, 0, 1, 2, 3,
    9, 8, 0, 0, 0, 7, 0, 0, 0, 3, 0, 0, 0,
    10, 8, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0,
  ]);
});

test("a closed bridge fails instead of hanging", () => {
  const library = remoteLibrary(-1, { write: (_, __, length) => length, read: () => 0 });
  expect(() => library.symbols.tarve_abi_version()).toThrow("closed the bridge");
});
