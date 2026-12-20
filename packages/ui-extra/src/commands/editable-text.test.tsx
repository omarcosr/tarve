import { afterEach, describe, expect, test } from "bun:test";
import { Button, Column } from "@tarve/core";
import { cleanup, render, type RenderResult } from "@tarve/test";
import { EditableText } from "../index";

afterEach(cleanup);

const focused = async (view: RenderResult) => (await view.app.inspect()).focused;

describe("EditableText", () => {
  test("a press edits it with its text selected; Enter commits and gives focus back", async () => {
    const changes: string[] = [];
    const editing: boolean[] = [];
    const view = await render(
      <EditableText id="name" label="Project name" defaultValue="Atlas" onValueChange={value => changes.push(value)} onEditingChange={value => editing.push(value)} />,
    );
    const text = view.getByRole("button", { name: "Project name: Atlas" });
    expect(text.node.aria?.description).toBe("Press Enter to edit");
    await view.fireEvent.click(text);
    const field = view.getByRole("textbox", { name: "Project name" });
    expect(field.value).toBe("Atlas");
    expect(await focused(view)).toBe("name-input");
    // The text is selected: typing replaces it.
    await view.fireEvent.type(field, "Borealis");
    expect(field.value).toBe("Borealis");
    await view.fireEvent.key("Enter");
    expect(changes).toEqual(["Borealis"]);
    expect(editing).toEqual([true, false]);
    expect(view.queryByRole("textbox")).toBeNull();
    expect(view.getByRole("button", { name: "Project name: Borealis" })).toBeDefined();
    expect(await focused(view)).toBe("name");
  });

  test("Escape cancels the draft; Enter and Space on the text start editing", async () => {
    const changes: string[] = [];
    const view = await render(<EditableText id="name" label="Name" defaultValue="Atlas" onValueChange={value => changes.push(value)} />);
    await view.fireEvent.key("Enter", "name");
    await view.fireEvent.type("name-input", "Other", { clear: true });
    await view.fireEvent.key("Escape");
    expect(changes).toEqual([]);
    expect(view.getByRole("button", { name: "Name: Atlas" })).toBeDefined();
    expect(await focused(view)).toBe("name");
    await view.fireEvent.key("Space", "name");
    expect(view.getByRole("textbox", { name: "Name" }).value).toBe("Atlas");
  });

  test("a draft validate rejects stays in the field, marked invalid with its error announced", async () => {
    const changes: string[] = [];
    const view = await render(
      <EditableText id="name" label="Name" defaultValue="Atlas" defaultEditing validate={draft => draft.trim() ? undefined : "A name is required"} onValueChange={value => changes.push(value)} />,
    );
    const field = view.getByRole("textbox", { name: "Name" });
    await view.fireEvent.clear(field);
    await view.fireEvent.key("Enter");
    expect(changes).toEqual([]);
    expect(field.isConnected).toBe(true);
    const error = view.getByRole("alert");
    expect(error.name).toBe("A name is required");
    expect(field.node.aria?.invalid).toBe(true);
    expect(field.node.aria?.errorMessage).toBe("name-error");
    // Fixing the draft clears the error as it is typed.
    await view.fireEvent.type(field, "Nova");
    expect(view.queryByRole("alert")).toBeNull();
    expect(field.node.aria?.invalid).toBe(false);
    await view.fireEvent.key("Enter");
    expect(changes).toEqual(["Nova"]);
  });

  test("leaving the field commits, or cancels with commitOnBlur false", async () => {
    const changes: string[] = [];
    const view = await render(
      <Column gap={8}>
        <EditableText id="a" label="A" defaultValue="one" onValueChange={value => changes.push(`a:${value}`)} />
        <EditableText id="b" label="B" defaultValue="two" commitOnBlur={false} onValueChange={value => changes.push(`b:${value}`)} />
        <Button id="elsewhere">Elsewhere</Button>
      </Column>,
    );
    await view.fireEvent.click("a");
    await view.fireEvent.type("a-input", "uno", { clear: true });
    await view.fireEvent.click("elsewhere");
    await view.fireEvent.click("b");
    await view.fireEvent.type("b-input", "dos", { clear: true });
    await view.fireEvent.click("elsewhere");
    expect(changes).toEqual(["a:uno"]);
    expect(view.getByRole("button", { name: "A: uno" })).toBeDefined();
    expect(view.getByRole("button", { name: "B: two" })).toBeDefined();
    expect(await focused(view)).toBe("elsewhere");
  });

  test("controlled: shows the owner's value and editing state", async () => {
    let value = "Atlas";
    let editing = false;
    const changes: string[] = [];
    const view = await render(() => (
      <EditableText id="name" label="Name" value={value} editing={editing}
        onEditingChange={next => { editing = next; }} onValueChange={next => changes.push(next)} />
    ));
    await view.fireEvent.click("name");
    await view.fireEvent.type("name-input", "Nova", { clear: true });
    await view.fireEvent.key("Enter");
    // The owner kept its value: the text still shows it.
    expect(changes).toEqual(["Nova"]);
    expect(view.getByRole("button", { name: "Name: Atlas" })).toBeDefined();
    value = "Vega";
    await view.rerender();
    expect(view.getByRole("button", { name: "Name: Vega" })).toBeDefined();
  });

  test("an empty value shows the placeholder; disabled cannot be edited", async () => {
    const view = await render(<Column><EditableText id="a" label="Title" placeholder="Untitled" /><EditableText id="b" label="Fixed" defaultValue="x" disabled /></Column>);
    expect(view.getByRole("button", { name: "Title: Untitled" })).toBeDefined();
    await view.fireEvent.click("b");
    expect(view.queryByRole("textbox")).toBeNull();
    expect(view.getByRole("button", { name: "Fixed: x" }).disabled).toBe(true);
  });
});
