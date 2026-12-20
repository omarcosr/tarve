import { describe, expect, test } from "bun:test";
import type { NativeBridge } from "./bridge";
import { Button, Text, Window } from "./components";
import {
  AlertDialog,
  Avatar,
  Breadcrumb,
  Calendar,
  Collapsible,
  DataTable,
  DatePicker,
  HoverCard,
  Menubar,
  Pagination,
  Sheet,
  Skeleton,
  Spinner,
  Table,
  Toaster,
  type TableColumn,
} from "./extra-controls";
import type { VNode } from "./jsx-runtime";
import { ContextMenu, DropdownMenu } from "./popups";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "./protocol";
import { compileTree } from "./reconciler";
import { createTestRenderer } from "./test-renderer";
import { lightTheme } from "./theme";

/** Native as far as keys go: it sends a focused node's keys to its handlers and records the focus the app asks for. */
class KeyBridge implements NativeBridge {
  document?: SceneDocument;
  focused: string[] = [];
  private onEvent?: (event: NativeEvent) => void;
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    this.onEvent = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void {
    if (command.type === "focus") this.focused.push(command.id);
  }
  key(id: string, key: string): void {
    this.onEvent?.({ type: "key", id, key });
  }
  emit(event: NativeEvent): void {
    this.onEvent?.(event);
  }
  join(): void {}
}

/** The nodes of `root` that take type-ahead. */
function typeAheadHolders(root: NativeNode): string[] {
  return [...(root.reportTypeAhead ? [root.id] : []), ...root.children.flatMap(typeAheadHolders)];
}

describe("extra controls", () => {
  test("renders loading, avatar, breadcrumb and pagination primitives with stable handlers", () => {
    const pages: number[] = [];
    let breadcrumbClicks = 0;
    const tree = compileTree(
      <Window>
        <Skeleton id="skeleton" width={120} height={20} />
        <Spinner id="spinner" label="Fetching data" />
        <Avatar id="avatar" fallback="MR" size={48} />
        <Breadcrumb id="crumbs" items={[
          { label: "Home", onClick: () => breadcrumbClicks++ },
          { label: "Projects", onClick: () => breadcrumbClicks++ },
          { label: "Tarve" },
        ]} />
        <Pagination id="pages" page={5} pageCount={10} onPageChange={page => pages.push(page)} />
      </Window>,
    );

    expect(tree.nodes.get("skeleton")?.style).toMatchObject({ width: 120, height: 20 });
    expect(tree.nodes.get("spinner")?.control).toEqual({ role: "progress", label: "Fetching data" });
    expect(tree.nodes.get("avatar-fallback")?.text).toBe("MR");
    expect(tree.nodes.get("crumbs-item-2")?.text).toBe("Tarve");
    tree.handlers.get("crumbs-item-0")?.onClick?.();
    expect(breadcrumbClicks).toBe(1);
    tree.handlers.get("pages-next")?.onClick?.();
    tree.handlers.get("pages-page-1")?.onClick?.();
    expect(pages).toEqual([6, 1]);
    expect(tree.nodes.get("pages-page-5")?.style.background).toBe("#18181b");
    expect(() => compileTree(<Window><Pagination page={0} pageCount={1} /></Window>)).toThrow(RangeError);
  });

  test("Calendar keeps month and date state controlled while enforcing date bounds", () => {
    const events: string[] = [];
    const tree = compileTree(
      <Window>
        <Calendar
          id="calendar"
          month="2026-09"
          value="2026-09-22"
          min="2026-09-10"
          max="2026-10-05"
          weekStartsOn={1}
          isDateDisabled={date => date === "2026-09-25"}
          onValueChange={date => events.push(`date:${date}`)}
          onMonthChange={month => events.push(`month:${month}`)}
        />
      </Window>,
    );

    expect(tree.nodes.get("calendar-label")?.text).toBe("September 2026");
    expect(tree.nodes.get("calendar-grid")?.control).toEqual({ role: "grid", label: "September 2026" });
    expect(tree.nodes.get("calendar-day-2026-09-22")?.style.background).toBe("#18181b");
    expect(tree.nodes.get("calendar-day-2026-09-22")?.control).toEqual({
      role: "gridcell",
      label: "2026-09-22",
      selected: true,
      group: "calendar-grid",
    });
    expect(tree.nodes.get("calendar-day-2026-09-23")?.control).toEqual({
      role: "gridcell",
      label: "2026-09-23",
      selected: false,
      group: "calendar-grid",
    });
    expect(tree.nodes.get("calendar-day-2026-09-09")?.disabled).toBe(true);
    expect(tree.nodes.get("calendar-day-2026-09-25")?.disabled).toBe(true);
    expect(tree.nodes.get("calendar-day-2026-09-25")?.control?.group).toBe("calendar-grid");
    tree.handlers.get("calendar-day-2026-09-23")?.onClick?.();
    tree.handlers.get("calendar-previous")?.onClick?.();
    tree.handlers.get("calendar-next")?.onClick?.();
    expect(events).toEqual(["date:2026-09-23", "month:2026-08", "month:2026-10"]);

    expect(() => compileTree(<Window><Calendar month="2026-13" /></Window>)).toThrow(RangeError);
    expect(() => compileTree(<Window><Calendar month="2026-02" value="2026-02-30" /></Window>)).toThrow(RangeError);
    expect(() => compileTree(<Window><Calendar month="2026-09" min="2026-10-01" max="2026-09-01" /></Window>)).toThrow(RangeError);
    expect(() => compileTree(<Window><Calendar month="2026-09" weekStartsOn={7 as any} /></Window>)).toThrow(RangeError);
  });

  test("Calendar shows a date range selected, its ends filled, and autoFocus focuses a day of it", () => {
    const tree = compileTree(<Window>
      <Calendar id="span" month="2024-04" rangeStart="2024-03-28" rangeEnd="2024-04-03" min="2024-04-02" autoFocus />
    </Window>);
    const day = (date: string) => tree.nodes.get(`span-day-${date}`)!;
    expect(["2024-04-01", "2024-04-02", "2024-04-03", "2024-04-04"].map(date => day(date).control?.selected)).toEqual([true, true, true, false]);
    expect(day("2024-04-03").style.background).toBe(lightTheme.colors.primary);
    expect(day("2024-04-02").style.background).toBe(lightTheme.colors.secondary);
    expect(day("2024-04-04").style.background).not.toBe(lightTheme.colors.secondary);
    // The range's start is in March and April 1 is before min: the first of its days that can be picked.
    expect(tree.autoFocus).toEqual(["span-day-2024-04-03"]);
    // Several days selected: the grid reads as multiselectable; one date alone does not.
    expect(tree.nodes.get("span-grid")!.aria?.multiselectable).toBe(true);
    const first = compileTree(<Window><Calendar id="c" month="2024-04" min="2024-04-02" autoFocus /></Window>);
    expect(first.autoFocus).toEqual(["c-day-2024-04-02"]);
    expect(first.nodes.get("c-grid")!.aria?.multiselectable).toBeUndefined();
    expect(compileTree(<Window><Calendar id="c" month="2024-04" rangeStart="2024-04-02" /></Window>).autoFocus ?? []).toEqual([]);
    expect(() => compileTree(<Window><Calendar month="2024-04" rangeStart="2024-04-05" rangeEnd="2024-04-04" /></Window>)).toThrow(RangeError);
  });

  test("Calendar reads as a date grid: weekday column headers, then a row of seven gridcells per week", () => {
    const tree = compileTree(<Window><Calendar id="cal" month="2026-03" value="2026-03-05" weekStartsOn={1} /></Window>);
    // What assistive technology gets: the nodes with a role, layout boxes left out.
    const semantics = (node: NativeNode): object[] => {
      const children = node.children.flatMap(semantics);
      if (!node.control) return children;
      const { role, label, selected } = node.control;
      return [{ role, ...(label ? { label } : {}), ...(selected === undefined ? {} : { selected }), ...(children.length ? { children } : {}) }];
    };
    // March 2026 starts on a Sunday: a Monday-first week leaves six cells before it.
    const cells = [
      ...Array.from({ length: 6 }, () => ({ role: "gridcell" })),
      ...Array.from({ length: 31 }, (_, index) => {
        const date = `2026-03-${String(index + 1).padStart(2, "0")}`;
        return { role: "gridcell", label: date, selected: date === "2026-03-05" };
      }),
      ...Array.from({ length: 5 }, () => ({ role: "gridcell" })),
    ];
    expect(semantics(tree.nodes.get("cal-grid")!)).toEqual([{
      role: "grid",
      label: "March 2026",
      children: [
        { role: "row", children: ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].map(label => ({ role: "columnheader", label })) },
        ...Array.from({ length: 6 }, (_, week) => ({ role: "row", children: cells.slice(week * 7, week * 7 + 7) })),
      ],
    }]);
  });

  test("Calendar keys follow the date grid: a day, a week, the week's ends, a month; across months, within bounds", async () => {
    let month = "2026-03";
    const events: string[] = [];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window>
      <Calendar
        id="cal"
        month={month}
        value="2026-03-05"
        min="2026-03-03"
        max="2026-04-30"
        weekStartsOn={1}
        isDateDisabled={date => date === "2026-03-13"}
        onValueChange={date => events.push(`date:${date}`)}
        onMonthChange={next => { events.push(`month:${next}`); month = next; }}
      />
    </Window>, { bridge });
    try {
      // The focus each key asks for, or undefined when it asks for none.
      const press = (date: string, key: string) => {
        const before = bridge.focused.length;
        bridge.key(`cal-day-${date}`, key);
        renderer.app.flush();
        return bridge.focused.length > before ? bridge.focused.at(-1) : undefined;
      };
      expect(press("2026-03-05", "ArrowDown")).toBe("cal-day-2026-03-12");
      expect(press("2026-03-12", "ArrowUp")).toBe("cal-day-2026-03-05");
      expect(press("2026-03-12", "ArrowRight")).toBe("cal-day-2026-03-14");
      expect(press("2026-03-06", "ArrowDown")).toBe("cal-day-2026-03-20");
      expect(press("2026-03-12", "Home")).toBe("cal-day-2026-03-09");
      expect(press("2026-03-12", "End")).toBe("cal-day-2026-03-15");
      expect(press("2026-03-04", "Home")).toBe("cal-day-2026-03-03");
      expect(press("2026-03-03", "ArrowLeft")).toBeUndefined();
      expect(press("2026-03-31", "ArrowRight")).toBe("cal-day-2026-04-01");
      expect(press("2026-04-01", "ArrowLeft")).toBe("cal-day-2026-03-31");
      expect(press("2026-03-31", "PageDown")).toBe("cal-day-2026-04-30");
      expect(press("2026-04-30", "PageUp")).toBe("cal-day-2026-03-30");
      expect(press("2026-03-30", "PageDown")).toBe("cal-day-2026-04-30");
      expect(press("2026-04-27", "ArrowDown")).toBe("cal-day-2026-04-30");
      expect(press("2026-04-30", "ArrowRight")).toBeUndefined();
      expect(events).toEqual(["month:2026-04", "month:2026-03", "month:2026-04", "month:2026-03", "month:2026-04"]);
    } finally {
      renderer.close();
    }
  });

  test("DatePicker uses a controlled popup Calendar and closes after selection", () => {
    const events: string[] = [];
    const closed = compileTree(
      <Window>
        <DatePicker
          id="date"
          open={false}
          month="2026-09"
          value="2026-09-22"
          onOpenChange={open => events.push(`open:${open}`)}
        />
      </Window>,
    );
    expect(closed.nodes.get("date-trigger")?.text).toBe("September 22, 2026");
    expect(closed.nodes.has("date-calendar")).toBe(false);
    closed.handlers.get("date-trigger")?.onClick?.();
    expect(events).toEqual(["open:true"]);

    const open = compileTree(
      <Window>
        <DatePicker
          id="date"
          open
          month="2026-09"
          value="2026-09-22"
          onOpenChange={next => events.push(`open:${next}`)}
          onValueChange={date => events.push(`date:${date}`)}
          onMonthChange={month => events.push(`month:${month}`)}
        />
      </Window>,
    );
    expect(open.nodes.has("date-calendar")).toBe(true);
    open.handlers.get("date-calendar-day-2026-09-24")?.onClick?.();
    open.handlers.get("date-calendar-next")?.onClick?.();
    expect(events).toEqual(["open:true", "date:2026-09-24", "open:false", "month:2026-10"]);

    expect(() => compileTree(
      <Window><DatePicker id="bad-date" open={false} month="2026-09" value="2026-09-31" /></Window>,
    )).toThrow(RangeError);
    expect(() => compileTree(
      <Window><DatePicker id="bad-range" open={false} month="2026-09" min="2026-10-01" max="2026-09-30" /></Window>,
    )).toThrow(RangeError);
  });

  test("Collapsible is controlled and only renders content while open", () => {
    const changes: boolean[] = [];
    const render = (open: boolean) => compileTree(
      <Window>
        <Collapsible id="details" open={open} trigger={<Text>Details</Text>} onOpenChange={value => changes.push(value)}>
          <Text id="details-body">Body</Text>
        </Collapsible>
      </Window>,
    );
    const closed = render(false);
    expect(closed.nodes.has("details-content")).toBe(false);
    expect(closed.nodes.get("details-trigger")?.control?.expanded).toBe(false);
    closed.handlers.get("details-trigger")?.onClick?.();
    expect(changes).toEqual([true]);
    const open = render(true);
    expect(open.nodes.has("details-body")).toBe(true);
    expect(open.nodes.get("details-trigger")?.control?.expanded).toBe(true);
  });

  test("Table and DataTable render typed columns, keyed rows and row actions", () => {
    type Person = { id: string; name: string; age: number };
    const columns: TableColumn<Person>[] = [
      { key: "name", header: "Name", accessor: "name" },
      { key: "age", header: "Age", accessor: "age", width: 80 },
    ];
    const selected: string[] = [];
    const data = [{ id: "ada", name: "Ada", age: 36 }, { id: "grace", name: "Grace", age: 40 }];
    const tree = compileTree(
      <Window>
        <Table id="people" columns={columns} data={data} rowKey={row => row.id} onRowClick={row => selected.push(row.id)} />
      </Window>,
    );
    expect(tree.nodes.has("people-header")).toBe(true);
    expect(tree.nodes.has("people-row-ada")).toBe(true);
    expect(tree.nodes.get("people-row-ada")?.control?.role).toBe("button");
    tree.handlers.get("people-row-grace")?.onClick?.();
    expect(selected).toEqual(["grace"]);

    const empty = compileTree(<Window><DataTable id="empty" columns={columns} data={[]} empty="Nothing here" /></Window>);
    expect(empty.nodes.has("empty-empty")).toBe(true);
    expect([...empty.nodes.values()].some(node => node.text === "Nothing here")).toBe(true);
    expect(() => compileTree(<Window><Table columns={[columns[0], columns[0]]} data={data} /></Window>)).toThrow(TypeError);
  });

  test("AlertDialog, Sheet and Toaster expose render-driven close/action handlers", () => {
    const events: string[] = [];
    const tree = compileTree(
      <Window>
        <AlertDialog
          id="confirm"
          open
          title="Delete project?"
          actionLabel="Delete"
          actionVariant="destructive"
          onAction={() => events.push("action")}
          onOpenChange={open => events.push(`dialog:${open}`)}
        />
        <Sheet id="sheet" open title="Settings" onOpenChange={open => events.push(`sheet:${open}`)}>
          <Text>Sheet body</Text>
        </Sheet>
        <Toaster
          id="toaster"
          toasts={[{ id: "saved", title: "Saved", description: "Changes persisted", variant: "success" }]}
          onDismiss={id => events.push(`dismiss:${id}`)}
        />
      </Window>,
    );

    expect(tree.nodes.get("confirm-content")?.modal).toBe(true);
    expect(tree.nodes.get("sheet-content")?.modal).toBe(true);
    expect(tree.nodes.get("toaster")?.style.position).toBe("absolute");
    tree.handlers.get("confirm-action")?.onClick?.();
    tree.handlers.get("sheet-close")?.onClick?.();
    tree.handlers.get("saved-dismiss")?.onClick?.();
    expect(events).toEqual(["action", "dialog:false", "sheet:false", "dismiss:saved"]);
  });

  test("Menubar and HoverCard keep visibility controlled while wiring selection and hover", () => {
    const events: string[] = [];
    const tree = compileTree(
      <Window>
        <Menubar
          id="menu"
          openMenu="file"
          menus={[{
            value: "file",
            label: "File",
            items: [{ value: "new", label: "New", shortcut: "Ctrl+N" }],
          }]}
          onOpenMenuChange={value => events.push(`menu:${value ?? "closed"}`)}
          onSelect={(menu, item) => events.push(`${menu}:${item}`)}
        />
        <HoverCard
          id="hover"
          open
          trigger={<Button>Account</Button>}
          onOpenChange={open => events.push(`hover:${open}`)}
        >
          <Text id="hover-body">Profile details</Text>
        </HoverCard>
      </Window>,
    );

    expect(tree.nodes.has("menu-content-file")).toBe(true);
    expect(tree.nodes.has("hover-content")).toBe(true);
    tree.handlers.get("menu-item-file-new")?.onClick?.();
    tree.handlers.get("hover-trigger")?.onHover?.(false);
    expect(events).toEqual(["file:new", "menu:closed", "hover:false"]);
  });

  test("typing in an open menu focuses the next enabled item it names; a closed menu takes no typing", async () => {
    const items = [{ value: "copy", label: "Copy" }, { value: "cut", label: "Cut", disabled: true }, { value: "close", label: "Close" }];
    const menus: [(open: boolean) => VNode, (value: string) => string][] = [
      [open => <DropdownMenu id="m" open={open} trigger={<Button>Edit</Button>} items={items} />, value => `m-item-${value}`],
      [open => <ContextMenu id="m" open={open} trigger={<Text>Target</Text>} items={items} />, value => `m-item-${value}`],
      [open => <Menubar id="m" openMenu={open ? "edit" : undefined} menus={[{ value: "edit", label: "Edit", items }]} />, value => `m-item-edit-${value}`],
    ];
    for (const [menu, itemId] of menus) {
      const bridge = new KeyBridge();
      const renderer = await createTestRenderer(() => <Window>{menu(true)}</Window>, { bridge });
      try {
        const [holder] = typeAheadHolders(bridge.document!.root);
        const type = (query: string, target: string) => {
          bridge.emit({ type: "typeAhead", id: holder!, query, target: itemId(target) });
          renderer.app.flush();
        };
        type("c", "copy");
        type("c", "close");
        type("cl", "close");
        expect(bridge.focused).toEqual([itemId("close"), itemId("copy"), itemId("close")]);
      } finally {
        renderer.close();
      }
      expect(typeAheadHolders(compileTree(<Window>{menu(false)}</Window>).document.root)).toEqual([]);
    }
  });
});
