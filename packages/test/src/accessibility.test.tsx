import { afterEach, describe, expect, test } from "bun:test";
import { Button, Checkbox, Column, Field, Input, Modal, Pressable, Row, Text, View, Window } from "@tarve/core";
import { cleanup, fireEvent, render } from "./index";

afterEach(cleanup);

describe("the accessibility tree", () => {
  test("roles, names and states as screen readers read them; plain boxes and hidden content left out", async () => {
    const view = await render(
      <Window title="Settings" width={400} height={300}>
        <Column>
          <Text role="heading" aria-level={2}>Profile</Text>
          <Row>
            <Field label="Name"><Input id="name" value="Ada" /></Field>
          </Row>
          <Checkbox label="Newsletter" checked />
          <Button disabled>Delete</Button>
          <Pressable id="more" aria-expanded={false}><Text>More</Text></Pressable>
          <View aria-hidden><Text>Decoration</Text></View>
          <View style={{ display: "none" }}><Button>Hidden</Button></View>
        </Column>
      </Window>,
    );
    const outline = await view.accessibility.print();
    expect(outline.split("\n")[0]).toBe('window "Settings"');
    expect(outline).toContain('heading "Profile" [level 2]');
    expect(outline).toContain('textbox "Name" = "Ada"');
    expect(outline).toContain('checkbox "Newsletter" [checked]');
    expect(outline).toContain('button "Delete" [disabled]');
    expect(outline).toContain('button "More" [collapsed]');
    expect(outline).not.toContain("Decoration");
    expect(outline).not.toContain("Hidden");
    // The Column and Row hold nothing of their own: their content stands in their place.
    const root = (await view.accessibility.tree())!;
    expect(root.children.map((node) => node.role)).toEqual(["heading", "group", "checkbox", "button", "button"]);
  });

  test("queries by the role native gives, its name and states", async () => {
    const view = await render(
      <Column>
        <Pressable id="tile" onClick={() => {}}><Text>Open file</Text></Pressable>
        <Checkbox label="Remember me" checked={false} />
        <Input id="search" type="search" placeholder="Search" />
        <Input id="age" type="number" aria-required />
      </Column>,
    );
    expect(view.accessibility.getByRole("button", { name: "Open file" }).id).toBe("tile");
    expect(view.queryByRole("button", { name: "Open file" })).toBeNull();
    expect(view.accessibility.getByRole("checkbox", { name: "Remember me", checked: false }).role).toBe("checkbox");
    expect(view.accessibility.getByRole("searchbox", { name: "Search" }).id).toBe("search");
    expect(view.accessibility.getByRole("spinbutton", { required: true }).id).toBe("age");
    expect(() => view.accessibility.getByRole("button", { name: "Missing" })).toThrow(/accessible role "button" named "Missing"[\s\S]*button "Open file"/);
  });

  test("a disabled Pressable is still a button, read as disabled; one that is not focusable is not a button", async () => {
    const view = await render(
      <Column>
        <Pressable id="locked" disabled onClick={() => {}}><Text>Locked</Text></Pressable>
        <Pressable id="plain" focusable={false} onClick={() => {}}><Text>Plain</Text></Pressable>
      </Column>,
    );
    expect(view.accessibility.queryByRole("button", { disabled: true })?.id).toBe("locked");
    expect(view.accessibility.node("locked")).toMatchObject({ role: "button", name: "Locked", disabled: true, focusable: false });
    expect(view.accessibility.queryByRole("button", { name: "Plain" })).toBeNull();
  });

  test("an open modal hides the rest of the window, and focus shows in the tree", async () => {
    const view = await render(
      <Column>
        <Button id="behind">Behind</Button>
        <Modal id="confirm" open title="Delete file?">
          <Button id="ok">OK</Button>
        </Modal>
      </Column>,
    );
    expect(view.accessibility.queryByRole("button", { name: "Behind" })).toBeNull();
    expect(view.getByRole("button", { name: "Behind" }).id).toBe("behind");
    expect(view.accessibility.getByRole("dialog", { name: "Delete file?" }).id).toBe("confirm-content");
    await fireEvent.press("Tab");
    const root = (await view.accessibility.tree())!;
    const focused = (node: typeof root): typeof root | undefined => (node.focused ? node : node.children.map(focused).find(Boolean));
    expect(focused(root)?.element.id).toBe((await view.focused())?.id);
    expect(focused(root)?.role).toBe("button");
  });

  test("live regions: what changes in them is announced, with app.announce, in order", async () => {
    let status = "Idle";
    let error = false;
    const view = await render(() => (
      <Column>
        <View id="status" aria-live="polite"><Text>{status}</Text></View>
        {error ? <Text id="alert" role="alert">Upload failed</Text> : null}
      </Column>
    ));
    expect(view.announcements()).toEqual([]);
    status = "Saving…";
    await view.rerender();
    view.app.announce("Halfway", { politeness: "polite" });
    error = true;
    await view.rerender();
    expect(view.announcements()).toEqual([
      { text: "Saving…", politeness: "polite", id: "status" },
      { text: "Halfway", politeness: "polite" },
      { text: "Upload failed", politeness: "assertive", id: "alert" },
    ]);
  });
});
