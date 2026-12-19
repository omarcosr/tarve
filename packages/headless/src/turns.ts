/**
 * Real turns of the event loop, each resolving once every microtask (promise reactions,
 * `queueMicrotask`) queued before it has run: a message to itself on a channel of its own. Not a
 * timer, which Node.js holds a millisecond (on Windows ~15), nor `setImmediate`: txiki.js has none,
 * and the one Tarve's executables give it calls `setTimeout`, which a test's fake clock replaces.
 * The open channel keeps the process alive until `close`.
 */
export class RealTurns {
  private readonly channel = new MessageChannel();
  private done?: () => void;

  constructor() {
    this.channel.port1.onmessage = () => this.done?.();
  }

  next(): Promise<void> {
    return new Promise((resolve) => {
      this.done = resolve;
      this.channel.port2.postMessage(undefined);
    });
  }

  close(): void {
    this.channel.port1.close();
  }
}
