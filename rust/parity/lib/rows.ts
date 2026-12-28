// The event check's rows scenarios (generated/events/rows.tsx, src/events/rows.rs; fixture name
// `rows`): lists whose rows edit their own item, written by hand in both languages as an app would
// write them. Each row holds an Input that renames its item, a Counter (a component with a signal of
// its own: its count must outlive a change of the row's item) and an uncontrolled checkbox; the
// script types into row 2, counts, ticks, types again; then, from outside the rows, renames item 2,
// renames every item and reverses them, each item keeping its key (the rows show the new items and
// keep focus, typed text, count and tick); then deletes row 1 while row 2 has focus, types and
// leaves (lib/events.ts `Action`). `<input type="checkbox">` is the uncontrolled checkbox: TSX's
// `Checkbox` keeps no state of its own (`checked` is required).
import type { Action, Pick } from "./events";

export interface RowsCase {
  name: string;
  ts: { setup: string; markup: string };
  rust: { setup: string[]; markup: string };
  script: Action[];
}

const TS_SETUP = [
  `const todos = signal([{ id: 1, name: "todo 1" }, { id: 2, name: "todo 2" }, { id: 3, name: "todo 3" }]);`,
  `const rename = (id: number, name: string) => { todos.value = todos.value.map(todo => todo.id === id ? { ...todo, name } : todo); };`,
];
const RUST_SETUP = [
  `let todos = signal(vec![Todo { id: 1.0, name: String::from("todo 1") }, Todo { id: 2.0, name: String::from("todo 2") }, Todo { id: 3.0, name: String::from("todo 3") }]);`,
  `let rename = move |id: f64, name: String| todos.update(|todos| { if let Some(todo) = todos.iter_mut().find(|todo| todo.id == id) { todo.name = name; } });`,
];
/** The Rust record the rows hold. */
export const ROWS_RECORD = "tarve::record! {\n    /// A row's item.\n    pub struct Todo { pub id: f64, pub name: String }\n}\n";

const tsCells = (value: string, rename: string) => `<Input value={${value}} onChange={next => ${rename}} onFocus={() => {}} onBlur={() => {}} /><Counter /><input type="checkbox" defaultChecked={false} />`;
const rustCells = (value: string, rename: string) => `<Input value={${value}} onChange={move |next: String| ${rename}} onFocus={move || {}} onBlur={move || {}} /><Counter /><input type="checkbox" defaultChecked={false} />`;
/** A row of item `todo`, in TSX (`key` keyed) and in Rust (`id`: the item's id there). */
const tsRow = (key = "") => `<Row${key}>${tsCells("todo.name", "rename(todo.id, next)")}</Row>`;
const rustRow = (id = "todo.id") => `<Row>${rustCells("todo.name.clone()", `rename(${id}, next)`)}</Row>`;
/** Item `todo`'s row as helpers' `TodoItem`, keyed by the item's id. */
const tsItem = (todo: string) => `<TodoItem key={${todo}.id} name={${todo}.name} onRename={next => rename(${todo}.id, next)} />`;
const rustItem = (todo: string) => `<TodoItem key={${todo}.id as u64} name={${todo}.name.clone()} onRename={move |next: String| rename(${todo}.id, next)} />`;
const DELETE_TS = `<Button onClick={() => { todos.value = todos.value.slice(1); }}>Delete first</Button>`;
const DELETE_RUST = `<Button onClick={move |_| todos.update(|todos| { todos.remove(0); })}>"Delete first"</Button>`;
/** Buttons changing items under the same keys: item 2's name, every name, the order. */
const CHANGE_TS = [
  `<Button onClick={() => { todos.value = todos.value.map(todo => todo.id === 2 ? { ...todo, name: "todo 2 renamed" } : todo); }}>Rename second</Button>`,
  `<Button onClick={() => { todos.value = todos.value.map(todo => ({ ...todo, name: todo.name + " *" })); }}>Rename all</Button>`,
  `<Button onClick={() => { todos.value = [...todos.value].reverse(); }}>Reverse</Button>`,
].join("");
const CHANGE_RUST = [
  `<Button onClick={move |_| rename(2.0, String::from("todo 2 renamed"))}>"Rename second"</Button>`,
  `<Button onClick={move |_| todos.update(|todos| { for todo in todos.iter_mut() { todo.name.push_str(" *"); } })}>"Rename all"</Button>`,
  `<Button onClick={move |_| todos.update(|todos| todos.reverse())}>"Reverse"</Button>`,
].join("");

const input = (nth: number): Pick => ({ has: "onChange", kind: "input", nth });
const counter = (nth: number): Pick => ({ has: "onClick", text: "count", nth });
const checkbox = (nth: number): Pick => ({ has: "onClick", role: "checkbox", nth });
const DELETE: Action = { pick: { has: "onClick", text: "Delete first", nth: 0 }, handler: "onClick" };
const button = (text: string): Action => ({ pick: { has: "onClick", text, nth: 0 }, handler: "onClick" });
/** One item changed, several changed, the order changed: each under its key. */
const CHANGES: Action[] = [button("Rename second"), button("Rename all"), button("Reverse")];
/** Row 2 of three: focus, type, count, tick, type; items changed from outside; row 1 deleted; type into it (now first), leave. */
const LIST_SCRIPT: Action[] = [
  { pick: input(1), handler: "onFocus" },
  { pick: input(1), handler: "onChange", args: ["todo 2!"] },
  { pick: counter(1), handler: "onClick" },
  { pick: checkbox(1), handler: "onClick" },
  { pick: input(1), handler: "onChange", args: ["todo 2!!"] },
  ...CHANGES,
  { pick: input(1), handler: "onChange", args: ["todo 2!!!"] },
  DELETE,
  { pick: input(0), handler: "onChange", args: ["todo 2!!!!"] },
  { pick: input(0), handler: "onBlur" },
];

/** A list case: the list, then the buttons deleting row 1 and changing items, in a Column. */
const list = (name: string, ts: string, rust: string): RowsCase => ({
  name: `rows/${name}`,
  ts: { setup: TS_SETUP.join("\n    "), markup: `<Column>${ts}${DELETE_TS}${CHANGE_TS}</Column>` },
  rust: { setup: RUST_SETUP, markup: `<Column>${rust}${DELETE_RUST}${CHANGE_RUST}</Column>` },
  script: LIST_SCRIPT,
});

export const ROWS: RowsCase[] = [
  list("List", `<List items={todos.value} keyForItem={todo => todo.id} renderItem={todo => ${tsRow()}} />`,
    `<List<Todo> items={move || todos.get()} keyForItem={|todo: &Todo, _| todo.id} renderItem={move |todo: Todo, _| view! { ${rustRow()} }} />`),
  list("List renderItem |todo|", `<List items={todos.value} keyForItem={todo => todo.id} renderItem={todo => ${tsRow()}} />`,
    `<List<Todo> items={move || todos.get()} keyForItem={|todo: &Todo, _| todo.id} renderItem={move |todo: Todo| view! { ${rustRow()} }} />`),
  list("VirtualList", `<VirtualList items={todos.value} itemHeight={40} height={200} offset={0} onScroll={() => {}} keyForItem={todo => todo.id} renderItem={todo => ${tsRow()}} />`,
    `<VirtualList<Todo> items={move || todos.get()} itemHeight={40} height={200} offset={0} onScroll={move |_, _, _| {}} keyForItem={|todo: &Todo, _| todo.id} renderItem={move |todo: Todo, _| view! { ${rustRow()} }} />`),
  list("Overflow", `<Overflow items={todos.value} itemKey={todo => todo.id} renderItem={todo => ${tsRow()}} />`,
    `<Overflow<Todo> items={move || todos.get()} itemKey={|todo: &Todo, _| todo.id} renderItem={move |todo: Todo, _| view! { ${rustRow()} }} />`),
  ...(["Table", "DataTable"] as const).map(table => list(table, `<${table} columns={[{ key: "name", header: "Name", render: todo => ${tsRow()} }]} data={todos.value} rowKey={todo => todo.id} />`,
    `<${table}<Todo> columns={vec![TableColumn::new("name", "Name").render(move |todo: &Todo, _| { let id = todo.id; view! { ${rustRow("id")} } })]} data={move || todos.get()} rowKey={|todo: &Todo, _| todo.id} />`)),
  list("DataGrid", `<DataGrid columns={[{ key: "name", header: "Name", render: todo => ${tsRow()} }]} rows={todos.value} rowKey={todo => todo.id} />`,
    `<DataGrid<Todo> columns={vec![DataGridColumn::new("name", "Name").render(move |todo: &Todo, _| { let id = todo.id; view! { ${rustRow("id")} } })]} rows={move || std::rc::Rc::new(todos.get())} rowKey={|todo: &Todo, _| todo.id} />`),
  list("ul li", `<ul>{todos.value.map(todo => <li key={todo.id}>${tsRow()}</li>)}</ul>`,
    `<ul>{move || todos.get().into_iter().map(|todo| view! { <li key={todo.id as u64}>${rustRow()}</li> }).collect::<Vec<_>>()}</ul>`),
  list("For in a Column", `{todos.value.map(todo => ${tsRow(" key={todo.id}")})}`,
    `<For each={move || todos.get()} key={|todo: &Todo| todo.id as u64}>{move |todo: Todo| view! { ${rustRow()} }}</For>`),
  // The rows as an app's component with props, keyed by the item (helpers' TodoItem).
  list("keyed component", `{todos.value.map(todo => ${tsItem("todo")})}`,
    `{move || todos.get().into_iter().map(|todo| view! { ${rustItem("todo")} }).collect::<Vec<_>>()}`),
  list("keyed component in For rows", `{todos.value.map(todo => ${tsItem("todo")})}`,
    `<For each={move || todos.get()} key={|todo: &Todo| todo.id as u64}>{move |todo: Todo| view! { ${rustItem("todo")} }}</For>`),
  {
    // One keyed component under a condition, keyed by the first item: renamed under its key it
    // keeps its state; reversed, the first item's key changes and it starts anew; with fewer than
    // three items it goes.
    name: "rows/keyed component in a conditional",
    ts: { setup: TS_SETUP.join("\n    "), markup: `<Column>{todos.value.length === 3 && ${tsItem("todos.value[0]!")}}${DELETE_TS}${CHANGE_TS}</Column>` },
    rust: { setup: RUST_SETUP, markup: `<Column>{move || (todos.with(|todos| todos.len()) == 3).then(|| { let todo = todos.with(|todos| todos[0].clone()); view! { ${rustItem("todo")} } })}${DELETE_RUST}${CHANGE_RUST}</Column>` },
    script: [
      { pick: input(0), handler: "onFocus" },
      { pick: input(0), handler: "onChange", args: ["todo 1!"] },
      { pick: counter(0), handler: "onClick" },
      { pick: checkbox(0), handler: "onClick" },
      button("Rename all"),
      { pick: input(0), handler: "onChange", args: ["todo 1!!"] },
      button("Reverse"),
      { pick: counter(0), handler: "onClick" },
      DELETE,
    ],
  },
  {
    // TreeView rows show labels only, and hold no onFocus: an Input beside it renames item 2 while
    // row 2 is selected; its nodes are followed, no focus.
    name: "rows/TreeView",
    ts: { setup: TS_SETUP.join("\n    "), markup: `<Column><Input value={todos.value[1]!.name} onChange={next => rename(todos.value[1]!.id, next)} onFocus={() => {}} onBlur={() => {}} /><TreeView nodes={todos.value.map(todo => ({ id: String(todo.id), label: todo.name }))} />${DELETE_TS}${CHANGE_TS}</Column>` },
    rust: { setup: RUST_SETUP, markup: `<Column><Input value={move || todos.with(|todos| todos[1].name.clone())} onChange={move |next: String| rename(todos.with(|todos| todos[1].id), next)} onFocus={move || {}} onBlur={move || {}} /><TreeView<()> nodes={move || std::rc::Rc::new(todos.get().iter().map(|todo| TreeNode::new(todo.id.to_string(), todo.name.clone())).collect::<Vec<TreeNode>>())} />${DELETE_RUST}${CHANGE_RUST}</Column>` },
    script: [
      { pick: { has: "onKeyDown", nth: 1 }, handler: "onClick" },
      { pick: { has: "onKeyDown", nth: 1 }, handler: "onKeyDown", args: ["ArrowDown"] },
      { pick: { has: "onKeyDown", nth: 2 }, handler: "onKeyDown", args: ["ArrowUp"] },
      { pick: input(0), handler: "onChange", args: ["todo 2!"] },
      ...CHANGES,
      DELETE,
      { pick: input(0), handler: "onChange", args: ["todo 3!"] },
    ],
  },
  {
    // One item in a region its view reads: the region builds the row again on each change.
    name: "rows/region",
    ts: { setup: TS_SETUP.join("\n    "), markup: `<Column><Row>${tsCells("todos.value[0]!.name", "rename(todos.value[0]!.id, next)")}</Row>${DELETE_TS}</Column>` },
    rust: { setup: RUST_SETUP, markup: `<Column>{move || { let todo = todos.with(|todos| todos[0].clone()); view! { ${rustRow()} } }}${DELETE_RUST}</Column>` },
    script: [
      { pick: input(0), handler: "onFocus" },
      { pick: input(0), handler: "onChange", args: ["todo 1!"] },
      { pick: counter(0), handler: "onClick" },
      { pick: checkbox(0), handler: "onClick" },
      { pick: input(0), handler: "onChange", args: ["todo 1!!"] },
      DELETE,
      { pick: input(0), handler: "onChange", args: ["todo 2!"] },
      { pick: input(0), handler: "onBlur" },
    ],
  },
  {
    // A tab panel holding an Input bound to a signal (NavigationMenu's panels hold links only).
    name: "rows/Tabs panel",
    ts: { setup: `const text = signal("");`, markup: `<Tabs value="one" items={[{ value: "one", label: "One", content: <Row>${tsCells("text.value", "{ text.value = next; }")}</Row> }, { value: "two", label: "Two", content: <Text>two</Text> }]} />` },
    rust: { setup: [`let text = signal(String::from(""));`], markup: `<Tabs value="one" items={[{ value: "one", label: "One", content: <Row>${rustCells("move || text.get()", "{ text.set(next); }")}</Row> }, { value: "two", label: "Two", content: <Text>"two"</Text> }]} />` },
    script: [
      { pick: input(0), handler: "onFocus" },
      { pick: input(0), handler: "onChange", args: ["a"] },
      { pick: counter(0), handler: "onClick" },
      { pick: checkbox(-1), handler: "onClick" },
      { pick: input(0), handler: "onChange", args: ["ab"] },
      { pick: input(0), handler: "onBlur" },
    ],
  },
];

/** The @tarve/core names the rows' TSX uses. */
export const ROWS_IMPORTS = ["Button", "Column", "DataGrid", "DataTable", "Input", "List", "Overflow", "Row", "Table", "Tabs", "Text", "TreeView", "VirtualList", "Window", "signal"];
