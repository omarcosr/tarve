import { describe, expect, test } from "bun:test";
import { nativePath } from "./bridge/runtime";
import { controlSystemMediaSession, onSystemMediaSessionsChange, readAnswer, readMediaSessions, systemMediaSessions, type ExternalMediaSession } from "./media-sessions";

const hasNative = (() => { try { nativePath(); return true; } catch { return false; } })();

// The native calls themselves are covered by native/src/media_sessions.rs; here a stand-in
// library checks the buffer protocol and the argument handling around them.
function fakeLibrary(sessions: ExternalMediaSession[]) {
  const json = new TextEncoder().encode(JSON.stringify(sessions));
  const calls: string[] = [];
  const library = {
    symbols: {
      tarve_media_sessions(buffer: Uint8Array, capacity: number): number {
        calls.push(`list ${capacity}`);
        if (capacity < json.length) return -json.length;
        buffer.set(json);
        return json.length;
      },
      tarve_last_error(buffer: Uint8Array): number {
        const message = new TextEncoder().encode("COM failed");
        buffer.set(message);
        return message.length;
      },
    },
    close() {},
  };
  return { library: library as never, calls };
}

const session = (index: number): ExternalMediaSession => ({ appId: `App.${index}`, title: "x".repeat(4096), playing: index === 0, current: index === 0 });

describe("system media sessions", () => {
  test("the list is read whole, asking again with the capacity native reports", () => {
    const sessions = Array.from({ length: 80 }, (_, index) => session(index));
    const { library, calls } = fakeLibrary(sessions);
    expect(readMediaSessions(library)).toEqual(sessions);
    expect(calls).toHaveLength(2);
    const small = fakeLibrary([session(0)]);
    expect(readMediaSessions(small.library)).toEqual([session(0)]);
    expect(small.calls).toHaveLength(1);
  });

  test("a request's answer is read whole by its id; a failed one throws", () => {
    const answers = new Map([[7, new TextEncoder().encode(JSON.stringify([session(0), session(1)]))], [8, new TextEncoder().encode("true")]]);
    const asked: string[] = [];
    const symbols = {
      tarve_media_sessions_request: () => -1,
      tarve_media_sessions_answer(id: number, buffer: Uint8Array | null, capacity: number): number {
        asked.push(`${id} ${capacity}`);
        const answer = answers.get(id);
        if (!answer) return -1;
        if (capacity < answer.length) return -answer.length;
        buffer!.set(answer);
        return answer.length;
      },
    };
    const failed = () => new Error("systemMediaSessions: no answer");
    expect(JSON.parse(readAnswer(symbols as never, 7, failed))).toEqual([session(0), session(1)]);
    expect(readAnswer(symbols as never, 8, failed)).toBe("true");
    expect(() => readAnswer(symbols as never, 9, failed)).toThrow("systemMediaSessions: no answer");
    expect(asked).toEqual([`7 ${256 * 1024}`, `8 ${256 * 1024}`, `9 ${256 * 1024}`]);
  });

  test.skipIf(!["win32", "linux"].includes(process.platform) || !hasNative)("listing and controlling are answered from a native thread", async () => {
    const [listed, controlled] = await Promise.all([systemMediaSessions(), controlSystemMediaSession("Tarve.NoSuchApp.MediaSessionTest", "toggle")]);
    expect(Array.isArray(listed)).toBe(true);
    expect(controlled).toBe(false);
  });

  test("an unknown action or empty app id is rejected", async () => {
    await expect(controlSystemMediaSession("x", "stop" as never)).rejects.toThrow(TypeError);
    await expect(controlSystemMediaSession("", "play")).rejects.toThrow(TypeError);
  });

  test.skipIf(!["win32", "linux"].includes(process.platform) || !hasNative)("onSystemMediaSessionsChange delivers the kept list, which systemMediaSessions then reads, until the last listener leaves", async () => {
    const first: ExternalMediaSession[][] = [];
    const second: ExternalMediaSession[][] = [];
    const stopFirst = onSystemMediaSessionsChange(sessions => first.push(sessions));
    const stopSecond = onSystemMediaSessionsChange(sessions => second.push(sessions));
    try {
      for (let tries = 0; tries < 100 && (!first.length || !second.length); tries++) await new Promise(resolve => setTimeout(resolve, 10));
      expect(Array.isArray(first[0])).toBe(true);
      expect(second[0]).toEqual(first.at(-1)!);
      expect(await systemMediaSessions()).toEqual(first.at(-1)!);
    } finally {
      stopFirst();
      stopFirst();
      stopSecond();
    }
    // Listening again starts a new watch.
    const again: ExternalMediaSession[][] = [];
    const stopAgain = onSystemMediaSessionsChange(sessions => again.push(sessions));
    for (let tries = 0; tries < 100 && !again.length; tries++) await new Promise(resolve => setTimeout(resolve, 10));
    stopAgain();
    expect(again.length).toBeGreaterThan(0);
  });

  test.skipIf(["win32", "linux"].includes(process.platform))("macOS and Android have no sessions to read or control", async () => {
    expect(await systemMediaSessions()).toEqual([]);
    expect(await controlSystemMediaSession("App", "play")).toBe(false);
  });
});
