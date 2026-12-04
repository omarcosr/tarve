import type { NativeNodeSet } from "../protocol";
import { WIRE, type NodeSetPart, type WireWriter } from "../bridge/wire";

/**
 * The `setNodes` command a signal flush sends: per set the node's id and its new style
 * values or text, kept in flat lists. The FFI bridge writes it straight into a wire frame
 * (`WIRE`): no object, string or JSON per node is made for it. A node set twice in one flush is
 * in it twice; the later value of a key wins, as native applies the sets in order. `nodes`
 * (tests, bridges that serialize JSON) is built from the same lists when read.
 */
export class NodeSetsCommand {
  readonly type = "setNodes" as const;
  /**
   * Per set the node's id, `addValue`'s key (undefined for an `add`, whose style and text are
   * its value) and the value. A signal flush appends to them in place: a call per set is a fifth
   * of the flush in QuickJS. Not enumerable, so the command reads as a plain one.
   */
  declare readonly ids: string[];
  declare readonly keys: (string | undefined)[];
  declare readonly values: unknown[];
  /** Runs of sets of one node (the wire's records), counted as sets are added. */
  declare records: number;

  get length(): number {
    return this.ids.length;
  }

  /** One node's style values and text. */
  add(id: string, style: Record<string, unknown> | undefined, text: string | undefined): void {
    this.#append(id, undefined, { style, text } satisfies NodeSetPart);
  }

  /** One style value of a node, the common signal update, without a style object. */
  addValue(id: string, key: string, value: unknown): void {
    this.#append(id, key, value);
  }

  #append(id: string, key: string | undefined, value: unknown): void {
    const ids = this.ids, at = ids.length;
    if (at === 0 || ids[at - 1] !== id) this.records++;
    ids[at] = id;
    this.keys[at] = key;
    this.values[at] = value;
  }

  /** Own and enumerable (read like a plain command's), built when read. */
  declare readonly nodes: NativeNodeSet[];

  /** One getter for every command: a closure over each one would form a cycle reference counting
   * cannot free, and QuickJS would keep every frame's lists until a full collection. */
  static readonly #nodes: PropertyDescriptor = {
    enumerable: true,
    get(this: NodeSetsCommand) {
      return this.#buildNodes();
    },
  };

  constructor() {
    Object.defineProperty(this, "nodes", NodeSetsCommand.#nodes);
    Object.defineProperties(this, {
      ids: { value: [] },
      keys: { value: [] },
      values: { value: [] },
      records: { value: 0, writable: true },
    });
  }

  #buildNodes(): NativeNodeSet[] {
    return this.ids.map((id, index) => {
      const set: NativeNodeSet = { id };
      const key = this.keys[index];
      const part = key === undefined ? this.values[index] as NodeSetPart : undefined;
      const style = part ? part.style : { [key!]: this.values[index] };
      const text = part?.text;
      if (style) set.style = style as NativeNodeSet["style"];
      if (text !== undefined) set.text = text;
      return set;
    });
  }

  /** Writes the command as a `setNodes` op (`WireWriter.setNodes`). */
  [WIRE](out: WireWriter): void {
    out.setNodes(this.ids, this.keys, this.values, this.records);
  }

  toJSON(): { type: "setNodes"; nodes: NativeNodeSet[] } {
    return { type: this.type, nodes: this.#buildNodes() };
  }
}
