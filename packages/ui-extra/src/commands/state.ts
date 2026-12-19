import type { ElementHandle, Style } from "@tarve/core";

/** A value the owner controls when it passes one, else the instance keeps it. */
export class Controllable<T> {
  constructor(private own: T) {}
  get(controlled: T | undefined): T {
    return controlled === undefined ? this.own : controlled;
  }
  /** Keeps `next` when the owner controls nothing; the owner's callback reports it either way. */
  set(controlled: T | undefined, next: T): void {
    if (controlled === undefined) this.own = next;
  }
}

/**
 * Handles of mounted nodes by key, through callback refs made once per key, so a handler can
 * focus a node it did not render. A node not mounted yet takes focus once it mounts.
 */
export class Handles {
  private readonly mounted = new Map<string, ElementHandle>();
  private readonly refs = new Map<string, (handle: ElementHandle | null) => void>();
  private pending?: string;

  ref(key: string): (handle: ElementHandle | null) => void {
    let ref = this.refs.get(key);
    if (!ref) {
      ref = handle => {
        if (!handle) {
          this.mounted.delete(key);
          return;
        }
        this.mounted.set(key, handle);
        if (this.pending === key) {
          this.pending = undefined;
          handle.focus();
        }
      };
      this.refs.set(key, ref);
    }
    return ref;
  }

  get(key: string): ElementHandle | undefined {
    return this.mounted.get(key);
  }

  /** Focuses the node now when it is mounted, else as soon as it mounts. */
  focus(key: string): void {
    const handle = this.mounted.get(key);
    if (handle) {
      this.pending = undefined;
      handle.focus();
    } else {
      this.pending = key;
    }
  }

  /** Forgets the refs of keys not rendered any more. */
  keep(live: ReadonlySet<string>): void {
    if (this.refs.size <= live.size) return;
    for (const key of this.refs.keys()) if (!live.has(key) && !this.mounted.has(key)) this.refs.delete(key);
  }
}

export type CommandSize = "sm" | "default" | "lg";

const HEIGHTS: Record<CommandSize, number> = { sm: 28, default: 32, lg: 40 };

/** A control's height by size, grown to a finger's 44 px on a coarse pointer (WCAG 2.5.5). */
export function controlHeight(size: CommandSize): Style {
  const height = HEIGHTS[size];
  return { minHeight: height, minWidth: height, pointerCoarse: { minHeight: 44, minWidth: 44 } };
}

export type ShortcutPlatform = "windows" | "mac" | "linux";

/** The host's shortcut conventions: macOS's symbols, else Windows' or Linux's names. */
export function hostPlatform(): ShortcutPlatform {
  const platform = typeof process === "undefined" ? "" : process.platform;
  return platform === "darwin" ? "mac" : platform === "win32" ? "windows" : "linux";
}
