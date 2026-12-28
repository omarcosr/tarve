// Components fixtures render that are not part of @tarve/core. rust/parity/src/helpers.rs defines
// the same ones in Rust; fixture markup names them the same on both sides.
import { Button, Input, Row, Text, component, signal } from "@tarve/core";

/** A component with an instance and a prop (each render's, as the Rust one builds again with its new props). */
export const Labeled = component((_: { label: string }) => props => <Text>{props.label}</Text>);

/** A button counting its presses in a signal of its own instance (the event check's rows). */
export const Counter = component(() => {
  const count = signal(0);
  return () => <Button onClick={() => { count.value += 1; }}>{`count ${count.value}`}</Button>;
});

/** An item's row as an app's component with props (the event check's keyed rows): an input renaming it, a Counter and an uncontrolled checkbox. */
export const TodoItem = component((_: { name: string; onRename: (name: string) => void }) => props => (
  <Row><Input value={props.name} onChange={next => props.onRename(next)} onFocus={() => {}} onBlur={() => {}} /><Counter /><input type="checkbox" defaultChecked={false} /></Row>
));

/** A JSX element made in a fixture file: generate.ts stops unless tarve's `jsx()` made it (lib/jsx-check.ts). */
export const jsxProbe = () => <div class="p-2">probe</div>;

/** Fails while rendering ("boom"): what an ErrorBoundary catches. */
export function Thrower(): never {
  throw new Error("boom");
}
