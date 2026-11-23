import type { NativeNodeSet } from "../protocol";
import { OP, WIRE, type WireWriter } from "../bridge/wire";

/**
 * The `setNodes` command a signal flush sends: per set the node's id and its new style
 * values or text, kept in flat lists. The FFI bridge writes it straight into a wire frame
 * (`WIRE`): no object, string or JSON per node is made for it. A node set twice in one flush is
 * in it twice; the later value of a key wins, as native applies the sets in order. `nodes`
 * (tests, bridges that serialize JSON) is built from the same lists when read.
 */
export class NodeSetsCommand {
  readonly type = "setNodes" as const;
  readonly #ids: string[] = [];
  readonly #styles: (Record<string, unknown> | undefined)[] = [];
  /** `addValue`'s key and value, kept apart until `nodes` is read. */
  readonly #keys: (string | undefined)[] = [];
  readonly #values: unknown[] = [];
  readonly #texts: (string | undefined)[] = [];

  get length(): number {
    return this.#ids.length;
  }

  /** One node's style values and text. */
  add(id: string, style: Record<string, unknown> | undefined, text: string | undefined): void {
    this.#ids.push(id);
    this.#styles.push(style);
    this.#keys.push(undefined);
    this.#values.push(undefined);
    this.#texts.push(text);
  }

  /** One style value of a node, the common signal update, without a style object. */
  addValue(id: string, key: string, value: unknown): void {
    this.#ids.push(id);
    this.#styles.push(undefined);
    this.#keys.push(key);
    this.#values.push(value);
    this.#texts.push(undefined);
  }

  /** Own and enumerable (read like a plain command's), built when read. */
  declare readonly nodes: NativeNodeSet[];

  constructor() {
    Object.defineProperty(this, "nodes", { enumerable: true, get: () => this.#buildNodes() });
  }

  #buildNodes(): NativeNodeSet[] {
    return this.#ids.map((id, index) => {
      const set: NativeNodeSet = { id };
      const key = this.#keys[index];
      const style = this.#styles[index] ?? (key === undefined ? undefined : { [key]: this.#values[index] });
      const text = this.#texts[index];
      if (style) set.style = style as NativeNodeSet["style"];
      if (text !== undefined) set.text = text;
      return set;
    });
  }

  /**
   * Writes the command as a `setNodes` op: one record per run of sets of one node (a signal
   * that moves several style keys of a node is one record), its keys in order (a repeated key's
   * later value wins) and its last text.
   */
  [WIRE](out: WireWriter): void {
    const ids = this.#ids, keys = this.#keys, values = this.#values, styles = this.#styles, texts = this.#texts;
    const start = out.beginOp(OP.SET_NODES);
    let records = 0;
    for (let index = 0; index < ids.length; index++) if (index === 0 || ids[index] !== ids[index - 1]) records++;
    out.varint(records);
    for (let first = 0; first < ids.length;) {
      const id = ids[first]!;
      let end = first + 1;
      while (end < ids.length && ids[end] === id) end++;
      let entries = 0;
      let text: string | undefined;
      for (let index = first; index < end; index++) {
        if (keys[index] !== undefined) entries++;
        else if (styles[index]) for (const _ in styles[index]) entries++;
        if (texts[index] !== undefined) text = texts[index];
      }
      const styled = entries > 0 || styles.slice(first, end).some(Boolean);
      out.str(id, false);
      out.u8((styled ? 1 : 0) | (text !== undefined ? 2 : 0));
      if (styled) {
        out.varint(entries);
        for (let index = first; index < end; index++) {
          const key = keys[index];
          if (key !== undefined) {
            out.styleEntry(key, values[index]);
            continue;
          }
          const style = styles[index];
          if (style) for (const name in style) out.styleEntry(name, style[name]);
        }
      }
      if (text !== undefined) out.str(text, false);
      first = end;
    }
    out.endOp(start);
  }

  toJSON(): { type: "setNodes"; nodes: NativeNodeSet[] } {
    return { type: this.type, nodes: this.#buildNodes() };
  }
}
