// What smoke.ts (desktop) and android.ts drive a virtual controller through, against
// smoke/app.tsx's printed lines.

/** How long one step may take before the run fails. */
export const STEP_MS = 20_000;

/**
 * A child's output as records (lines, by default), taken by what they match, in any order after
 * the last fence (`next`'s `fence`): what came before it no later step can take.
 */
export class Lines {
  private buffered: { line: string; at: number }[] = [];
  private from = 0;
  private readonly waiting = new Set<() => void>();
  private ended = false;
  readonly all: string[] = [];

  constructor(private readonly name: string, stream: ReadableStream<Uint8Array>, end = "\n") {
    void (async () => {
      const decoder = new TextDecoder();
      let rest = "";
      for await (const chunk of stream) {
        rest += decoder.decode(chunk, { stream: true });
        for (let at = rest.indexOf(end); at >= 0; at = rest.indexOf(end)) {
          const line = rest.slice(0, at).replace(/\r$/, "").trim();
          rest = rest.slice(at + end.length);
          this.buffered.push({ line, at: this.all.length });
          this.all.push(line);
        }
        this.wakeAll();
      }
      this.ended = true;
      this.wakeAll();
    })();
  }

  private wakeAll(): void {
    for (const wake of this.waiting) wake();
  }

  async next(what: string, matches: (line: string) => boolean, fence = false): Promise<string> {
    const deadline = Date.now() + STEP_MS;
    for (;;) {
      const index = this.buffered.findIndex(entry => entry.at >= this.from && matches(entry.line));
      if (index >= 0) {
        const [taken] = this.buffered.splice(index, 1);
        if (fence) this.from = taken!.at + 1;
        return taken!.line;
      }
      const left = deadline - Date.now();
      if (this.ended || left <= 0) throw new Error(`${this.name}: ${what}: ${this.ended ? "it ended" : `not within ${STEP_MS} ms`}; it printed ${JSON.stringify(this.all)}`);
      let timer: ReturnType<typeof setTimeout> | undefined;
      let wake: (() => void) | undefined;
      await new Promise<void>(resolve => {
        wake = resolve;
        this.waiting.add(resolve);
        timer = setTimeout(resolve, left);
      });
      clearTimeout(timer);
      this.waiting.delete(wake!);
    }
  }

  /** Records no step took. */
  unexpected(): string[] {
    return this.buffered.map(entry => entry.line);
  }
}

export const is = (expected: string) => (line: string) => line === expected;

/** The child's exit code, or a failure once it has not exited within a step. */
export async function exited(child: { exited: Promise<number> }, name: string): Promise<number> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error(`${name} did not exit within ${STEP_MS} ms`)), STEP_MS); });
  try {
    return await Promise.race([child.exited, timeout]);
  } finally {
    clearTimeout(timer);
  }
}

/** The controller's state: these buttons held, the left stick's x (-1 to 1). */
export interface PadState {
  a?: boolean;
  y?: boolean;
  dpadRight?: boolean;
  stickX?: number;
}

export interface VirtualController {
  /** Sends the state and resolves once the controller took it. */
  set(state: PadState): Promise<void>;
  /** Resolves with the controller's report of the next rumble it plays. */
  played(): Promise<string>;
  /** Unplugs the controller and resolves once it is gone. */
  unplug(): Promise<void>;
  /** Brings the app's window (its native handle) to the foreground, where the system gives controller input only to that window's app. */
  front?(window: string): Promise<void>;
  /** The native handle of the window in the foreground now. */
  foreground?(): Promise<string>;
}

/** The app's lines, step by step: it must already run with `pad` plugged in. */
export async function steps(app: Lines, pad: VirtualController): Promise<string[]> {
  const window = (await app.next("the window", line => line.startsWith("window "))).slice("window ".length);
  let held: PadState = {};
  const next = async (what: string, matches: (line: string) => boolean, fence = false) => {
    try {
      return await app.next(what, matches, fence);
    } catch (error) {
      const front = pad.foreground ? `; window ${await pad.foreground().catch((cause: Error) => `unknown (${cause.message})`)} in front, the app's ${window}` : "";
      throw new Error(`${(error as Error).message}; the controller held ${JSON.stringify(held)}${front}`);
    }
  };
  // Again before each change: the system may have moved the app's window back since.
  const hold = async (state: PadState) => {
    await pad.front?.(window);
    await pad.set(state);
    held = state;
  };
  // The app has seen the release before the next press, however late a held direction repeats,
  // and what a repeat printed before it can't stand for a later step's line.
  const release = async (after: string) => {
    await hold({});
    await next(`the controller at rest after ${after}`, is("rest"), true);
  };
  const printed = [
    await next("the backend", line => line.startsWith("watching ")),
    await next("the controller", line => line.startsWith("connected ")),
  ];
  await hold({ dpadRight: true });
  printed.push(await next("D-pad right focuses the first button", is("focus left")));
  await release("D-pad right");
  await hold({ dpadRight: true });
  printed.push(await next("D-pad right moves to the second", is("focus right")));
  await release("D-pad right");
  await hold({ a: true });
  printed.push(await next("A presses it", is("click right")));
  await release("A");
  await hold({ stickX: -1 });
  printed.push(await next("the left stick moves focus left", is("focus left")));
  await release("the stick");
  const played = pad.played();
  await hold({ y: true });
  printed.push(await next("Y asks for a rumble", line => line.startsWith("rumble ")));
  printed.push(await played);
  await release("Y");
  await pad.unplug();
  printed.push(await next("the controller goes", is("disconnected 0")));
  return printed;
}
