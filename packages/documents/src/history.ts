/** One state of a document: `revision` names it; `snapshot` restores it, absent for a state an outside undo manager made. */
interface Entry<T> { revision: number; snapshot?: { content: T } }

/** Where an outside undo manager took the content (`Document.track`). */
export type ChangeKind = "edit" | "undo" | "redo";

/**
 * A document's states, oldest first, and the one it is in. Every edit is a new revision; undo and
 * redo move between them, so the document is dirty exactly when its revision is not the saved one:
 * undoing back to the saved state makes it clean again.
 */
export class RevisionHistory<T> {
  #entries: Entry<T>[];
  #index = 0;
  #next = 1;
  #saved: number | undefined;
  /** The last change was an edit that a merging edit may join. */
  #mergeable = false;

  constructor(content: T, readonly limit: number, saved: boolean) {
    this.#entries = [{ revision: 0, snapshot: { content } }];
    this.#saved = saved ? 0 : undefined;
  }

  get revision(): number { return this.#entries[this.#index]!.revision; }
  get dirty(): boolean { return this.revision !== this.#saved; }
  get canUndo(): boolean { return this.#index > 0 && this.#entries[this.#index - 1]!.snapshot !== undefined; }
  get canRedo(): boolean { return this.#entries[this.#index + 1]?.snapshot !== undefined; }

  /** A new state after this one (the states undo left are dropped); `merge` joins the last edit unless it is saved. */
  edit(content: T | undefined, merge = false): void {
    this.#entries.length = this.#index + 1;
    const snapshot = content === undefined ? undefined : { content };
    if (merge && this.#mergeable && this.#index > 0 && this.revision !== this.#saved) {
      // Still one undo step, but a revision of its own: a save under way holds the one before.
      this.#entries[this.#index] = { revision: this.#next++, snapshot };
    } else {
      this.#entries.push({ revision: this.#next++, snapshot });
      this.#index++;
      if (this.#entries.length > this.limit + 1) {
        this.#entries.shift();
        this.#index--;
      }
    }
    this.#mergeable = true;
  }

  /** The previous state's content, now current; undefined when there is none to restore. */
  undo(): { content: T } | undefined {
    if (!this.canUndo) return undefined;
    this.#index--;
    this.#mergeable = false;
    return this.#entries[this.#index]!.snapshot;
  }

  redo(): { content: T } | undefined {
    if (!this.canRedo) return undefined;
    this.#index++;
    this.#mergeable = false;
    return this.#entries[this.#index]!.snapshot;
  }

  /**
   * An outside undo manager moved one state back or forward. Past the states known here (its
   * history reaches further than `limit`) the document is in a state of its own, saved or not.
   */
  step(direction: -1 | 1): void {
    const target = this.#index + direction;
    if (target >= 0 && target < this.#entries.length) {
      this.#index = target;
    } else {
      this.#entries = [{ revision: this.#next++ }];
      this.#index = 0;
    }
    this.#mergeable = false;
  }

  /** The content `revision` had was saved. */
  markSaved(revision: number): void {
    this.#saved = revision;
    this.#mergeable = false;
  }

  /** One state, saved: what a revert or a fresh load leaves. */
  reset(content: T): void {
    this.#entries = [{ revision: this.#next++, snapshot: { content } }];
    this.#index = 0;
    this.#saved = this.#entries[0]!.revision;
    this.#mergeable = false;
  }
}
