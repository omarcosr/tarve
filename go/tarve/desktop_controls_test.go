package tarve

import (
	"fmt"
	"math"
	"reflect"
	"slices"
	"strconv"
	"testing"
)

// click runs node id's onClick as a press with modifiers would.
func click(t *testing.T, tree *CompiledTree, id string, e PointerEvent) {
	t.Helper()
	switch h := tree.Handlers[id]["onClick"].(type) {
	case func():
		h()
	case func(PointerEvent):
		h(e)
	default:
		t.Fatalf("%s has no onClick (%T)", id, h)
	}
}

func control(tree *CompiledTree, id string) map[string]any {
	n := tree.Nodes[id]
	if n == nil {
		return nil
	}
	c, _ := n.F["control"].(S)
	if c == nil {
		c, _ = n.F["control"].(map[string]any)
	}
	return c
}

// TreeView, DataGrid and Calendar without an id name their nodes after their own place in the
// tree: two of each do not collide, and a component rendered after them does not rename them on
// the next render.
func TestControlsWithoutIDsKeepTheirPlace(t *testing.T) {
	nodes := []TreeNode{{ID: "a", Label: "A"}}
	grid := func() *VNode {
		return DataGrid(Props{"columns": []DataGridColumn{{Key: "x", Header: "X"}}, "rows": []any{"r"}, "rowKey": func(_ any, index int) any { return index }})
	}
	inner := Component(func(Props) Child { return Text(nil, "x") })
	view := func() Child {
		return Window(Props{"title": "t"},
			TreeView(Props{"nodes": nodes}), TreeView(Props{"nodes": nodes}),
			grid(), grid(),
			Calendar(Props{"month": "2024-02"}), Calendar(Props{"month": "2024-02"}),
			E(inner, Props{}))
	}
	ids := func(tree *CompiledTree) []string {
		out := make([]string, 0, len(tree.Nodes))
		for id := range tree.Nodes {
			out = append(out, id)
		}
		slices.Sort(out)
		return out
	}
	var first, second *CompiledTree
	if r, panicked := capture(func() {
		scope := newRenderScope()
		first = compileTree(view, false, "cpu", scope, true, nil, nil)
		second = compileTree(view, false, "cpu", scope, true, nil, first)
	}); panicked {
		t.Fatalf("two controls without an id: %v", r)
	}
	if !reflect.DeepEqual(ids(first), ids(second)) {
		t.Fatalf("node ids changed between two renders of the same view:\n%v\n%v", ids(first), ids(second))
	}
}

// desktop-controls.test.tsx "TreeView flattens expanded nodes, validates ids and wires
// selection/expansion".
func TestTreeViewWiresSelectionAndExpansion(t *testing.T) {
	var expanded [][]string
	var selected []string
	tree := compileDirection(t, func() Child {
		return Window(Props{"title": "t"}, TreeView(Props{"id": "tree", "expandedIds": []string{"src"}, "selectedId": "a",
			"nodes":            []TreeNode{{ID: "src", Label: "src", Children: []TreeNode{{ID: "a", Label: "a.ts"}, {ID: "b", Label: "b.ts"}}}, {ID: "readme", Label: "README"}},
			"onExpandedChange": func(ids []string) { expanded = append(expanded, ids) },
			"onSelectedChange": func(id string, _ TreeNode) { selected = append(selected, id) }}))
	})
	if tree.Nodes["tree-node-a"] == nil || control(tree, "tree-node-a")["selected"] != true || control(tree, "tree-node-src")["expanded"] != true {
		t.Fatalf("tree rows: a %v, src %v", control(tree, "tree-node-a"), control(tree, "tree-node-src"))
	}
	if control(tree, "tree")["role"] != "tree" || control(tree, "tree-node-a")["group"] != "tree" {
		t.Fatalf("tree roles: %v %v", control(tree, "tree"), control(tree, "tree-node-a"))
	}
	click(t, tree, "tree-node-src-toggle", PointerEvent{})
	if !reflect.DeepEqual(expanded, [][]string{{}}) {
		t.Fatalf("expanded %v", expanded)
	}
	click(t, tree, "tree-node-b", PointerEvent{})
	if !reflect.DeepEqual(selected, []string{"b"}) {
		t.Fatalf("selected %v", selected)
	}
	if !panics(func() {
		compileDirection(t, func() Child {
			return Window(Props{"title": "t"}, TreeView(Props{"nodes": []TreeNode{{ID: "x", Label: "x"}, {ID: "x", Label: "x2"}}}))
		})
	}) {
		t.Fatal("duplicate tree ids did not panic")
	}
}

// desktop-controls.test.tsx "DataGrid filters/sorts locally, virtualizes and keeps selection
// controlled".
func TestDataGridFiltersSortsAndKeepsSelectionControlled(t *testing.T) {
	var selections [][]any
	var sorts []DataGridSort
	rows := []map[string]any{{"id": 1, "name": "Zulu", "score": 2}, {"id": 2, "name": "Alpha", "score": 3}, {"id": 3, "name": "Beta", "score": 1}}
	rowKey := func(r any, _ int) any { return r.(map[string]any)["id"] }
	tree := compileDirection(t, func() Child {
		return Window(Props{"title": "t"}, DataGrid(Props{"id": "grid", "rows": rows, "rowKey": rowKey, "height": 158, "rowHeight": 40,
			"filter": "a", "sort": &DataGridSort{Column: "name", Direction: "asc"}, "selectionMode": "multiple", "selectedKeys": []any{3},
			"onSelectionChange": func(keys []any) { selections = append(selections, keys) },
			"onSortChange":      func(sort *DataGridSort) { sorts = append(sorts, *sort) },
			"columns":           []DataGridColumn{{Key: "name", Header: "Name", Sortable: true}, {Key: "score", Header: "Score", Sortable: true}}}))
	})
	if control(tree, "grid")["role"] != "grid" || tree.Nodes["grid-header"].Style["background"] != "#00000000" {
		t.Fatalf("grid %v header %v", control(tree, "grid"), tree.Nodes["grid-header"].Style)
	}
	if tree.Nodes["grid-row-2"] == nil || tree.Nodes["grid-row-3"] == nil || tree.Nodes["grid-row-1"] != nil {
		t.Fatal("the filter did not keep Alpha and Beta alone")
	}
	if c := control(tree, "grid-row-3"); c["role"] != "option" || c["group"] != "grid" || c["selected"] != true {
		t.Fatalf("row 3 control %v", c)
	}
	if control(tree, "grid-sort-name")["sortDirection"] != "ascending" {
		t.Fatalf("sort header %v", control(tree, "grid-sort-name"))
	}
	click(t, tree, "grid-row-3", PointerEvent{CtrlKey: true})
	if len(selections) != 1 || len(selections[0]) != 0 {
		t.Fatalf("selections %v", selections)
	}
	click(t, tree, "grid-sort-name", PointerEvent{})
	if !reflect.DeepEqual(sorts, []DataGridSort{{Column: "name", Direction: "desc"}}) {
		t.Fatalf("sorts %v", sorts)
	}
	if !panics(func() {
		compileDirection(t, func() Child {
			return Window(Props{"title": "t"}, DataGrid(Props{"rows": rows, "rowKey": rowKey, "sort": &DataGridSort{Column: "score", Direction: "asc"},
				"columns": []DataGridColumn{{Key: "score", Header: "Score"}}}))
		})
	}) {
		t.Fatal("sorting by a column that is not sortable did not panic")
	}
	inert := compileDirection(t, func() Child {
		return Window(Props{"title": "t"}, DataGrid(Props{"id": "inert-grid", "rows": rows, "rowKey": rowKey, "columns": []DataGridColumn{{Key: "name", Header: "Name"}}}))
	})
	if c := control(inert, "inert-grid-row-1"); !reflect.DeepEqual(c, map[string]any{"role": "row", "label": "Row 1", "group": "inert-grid"}) && !reflect.DeepEqual(c, S{"role": "row", "label": "Row 1", "group": "inert-grid"}) {
		t.Fatalf("inert row control %v", c)
	}
}

// gridApp runs a DataGrid view on a live app: events go in as native sends them, and each one
// waits for what it made the app send (a focus, an announcement) or run (a callback).
type gridApp struct {
	t      *testing.T
	app    *App
	bridge *answeringBridge
	sent   chan map[string]any
}

func runGrid(t *testing.T, view func() Child) *gridApp {
	t.Helper()
	sent := make(chan map[string]any, 256)
	app, bridge := liveApp(t, view, Options{}, func(c map[string]any) string {
		if c["type"] == "focus" || c["type"] == "announce" {
			sent <- c
		}
		return ""
	})
	return &gridApp{t, app, bridge, sent}
}

func (g *gridApp) send(event string) { g.bridge.events <- event }

// shows is the offset list shows in the tree the app last committed (what native lays out), and
// whether node id is in it in place: not parked out of the flow, out of sight.
func (g *gridApp) shows(list, id string) (float64, bool) {
	var inPlace func(n *NNode) (found, placed bool)
	inPlace = func(n *NNode) (bool, bool) {
		if n.ID == id {
			return true, true
		}
		for _, child := range n.Children {
			if found, placed := inPlace(child); found {
				return true, placed && child.Style["position"] != "absolute"
			}
		}
		return false, false
	}
	body := g.app.committed.Nodes[list]
	if body == nil {
		return -1, false
	}
	control, _ := body.F["control"].(S)
	value, _ := num(control["value"])
	_, placed := inPlace(body)
	return value, placed
}

// expect waits for the focus and announcements an event sent, in order: "focus <id>" and "say <text>".
func (g *gridApp) expect(want ...string) {
	g.t.Helper()
	for _, w := range want {
		c := receive(g.t, g.sent, w)
		got := "focus " + fmt.Sprint(c["id"])
		if c["type"] == "announce" {
			got = "say " + fmt.Sprint(c["text"])
		}
		if got != w {
			g.t.Fatalf("got %q, want %q", got, w)
		}
	}
}

type gridPerson struct {
	ID   int
	Name string
	Age  int
}

func gridPeople() []any {
	return []any{&gridPerson{1, "Ann", 30}, &gridPerson{2, "Bob", 40}, &gridPerson{3, "Cy", 50}}
}

func gridPersonKey(row any, _ int) any { return row.(*gridPerson).ID }

// desktop-controls.test.tsx "a resizable column's header resizes it 10 px at a time with
// Ctrl+Left/Right, within its min and max, mirrored right to left".
func TestDataGridHeaderResizesItsColumnWithTheWordModifier(t *testing.T) {
	for _, c := range []struct{ direction, wider, narrower string }{{"ltr", "WordRight", "WordLeft"}, {"rtl", "WordLeft", "WordRight"}} {
		width := 100.0
		resizes := make(chan float64, 16)
		g := runGrid(t, func() Child {
			return Window(Props{"title": "t"}, DataGrid(Props{"id": "g", "rows": gridPeople(), "rowKey": gridPersonKey, "style": S{"textDirection": c.direction},
				"onColumnResize": func(column string, next float64) { resizes <- next; width = next },
				"columns":        []DataGridColumn{{Key: "Name", Header: "Name", Width: width, Resizable: true, MinWidth: 85, MaxWidth: 115}, {Key: "Age", Header: "Age"}}}))
		})
		for _, key := range []string{c.wider, c.wider, c.wider, c.narrower, c.narrower, c.narrower, c.narrower} {
			g.send(`{"type":"key","id":"g-head-Name","key":"` + key + `"}`)
		}
		for _, px := range []string{"110", "115", "115", "105", "95", "85", "85"} {
			g.expect("say Name column, " + px + " pixels wide")
		}
		var got []float64
		for range 5 {
			got = append(got, receive(t, resizes, "resize"))
		}
		if want := []float64{110, 115, 105, 95, 85}; !reflect.DeepEqual(got, want) {
			t.Fatalf("%s resizes %v, want %v", c.direction, got, want)
		}
	}
}

// desktop-controls.test.tsx "dragging a resizable column's edge resizes it from where the drag
// began; Escape puts it back and a drop says its width".
func TestDataGridEdgeDragResizesItsColumn(t *testing.T) {
	for _, c := range []struct {
		direction string
		widths    []float64
	}{{"ltr", []float64{130, 48, 100, 120}}, {"rtl", []float64{70, 200, 100, 80}}} {
		width := 100.0
		resizes := make(chan float64, 16)
		g := runGrid(t, func() Child {
			return Window(Props{"title": "t"}, DataGrid(Props{"id": "g", "rows": gridPeople(), "rowKey": gridPersonKey, "style": S{"textDirection": c.direction},
				"onColumnResize": func(_ string, next float64) { resizes <- next; width = next },
				"columns":        []DataGridColumn{{Key: "Name", Header: "Name", Width: width, Resizable: true}, {Key: "Age", Header: "Age"}}}))
		})
		for _, event := range []string{
			`{"type":"dragStart","id":"g-resize-Name","x":300,"y":10}`,
			`{"type":"dragMove","id":"g-resize-Name","x":330,"y":10,"over":null}`,
			`{"type":"dragMove","id":"g-resize-Name","x":200,"y":10,"over":null}`,
			`{"type":"dragCancel","id":"g-resize-Name"}`,
			`{"type":"dragStart","id":"g-resize-Name","x":300,"y":10}`,
			`{"type":"dragMove","id":"g-resize-Name","x":320,"y":10,"over":null}`,
			`{"type":"drop","id":"g-resize-Name","target":null,"x":320,"y":10}`,
		} {
			g.send(event)
		}
		g.expect("say Name column, 100 pixels wide", "say Name column, "+formatNumber(c.widths[3])+" pixels wide")
		var got []float64
		for range 4 {
			got = append(got, receive(t, resizes, "resize"))
		}
		if !reflect.DeepEqual(got, c.widths) {
			t.Fatalf("%s resizes %v, want %v", c.direction, got, c.widths)
		}
	}
}

// desktop-controls.test.tsx "reorderable columns move with Shift+Left/Right on their header,
// mirrored right to left, or a drag onto another header, among the columns frozen as they are".
func TestDataGridColumnsReorderByKeyAndDrag(t *testing.T) {
	for _, c := range []struct{ direction, right, left string }{{"ltr", "ShiftArrowRight", "ShiftArrowLeft"}, {"rtl", "ShiftArrowLeft", "ShiftArrowRight"}} {
		all := map[string]DataGridColumn{
			"start": {Key: "start", Header: "Start", Width: 60, Frozen: "start"},
			"end":   {Key: "end", Header: "End", Width: 60, Frozen: "end"},
			"b":     {Key: "b", Header: "B", Reorderable: true},
			"c":     {Key: "c", Header: "C", Reorderable: true},
			"d":     {Key: "d", Header: "D", Reorderable: true},
		}
		// Frozen columns show first and last, whatever their place in columns.
		order := []string{"end", "b", "start", "c", "d"}
		changes := make(chan []string, 16)
		g := runGrid(t, func() Child {
			columns := make([]DataGridColumn, len(order))
			for i, key := range order {
				columns[i] = all[key]
			}
			return Window(Props{"title": "t"}, DataGrid(Props{"id": "g", "rows": gridPeople(), "rowKey": gridPersonKey, "style": S{"textDirection": c.direction},
				"onColumnReorder": func(next []string) { changes <- next; order = next }, "columns": columns}))
		})
		for _, event := range []string{
			`{"type":"key","id":"g-head-b","key":"` + c.right + `"}`,
			`{"type":"key","id":"g-head-b","key":"` + c.right + `"}`,
			`{"type":"key","id":"g-head-b","key":"` + c.right + `"}`,
			`{"type":"key","id":"g-head-c","key":"` + c.left + `"}`,
			`{"type":"dragStart","id":"g-head-d","x":10,"y":10}`,
			`{"type":"dragMove","id":"g-head-d","x":5,"y":10,"over":"g-head-c"}`,
			`{"type":"drop","id":"g-head-d","target":"g-head-c","x":5,"y":10}`,
			`{"type":"dragStart","id":"g-head-d","x":10,"y":10}`,
			`{"type":"drop","id":"g-head-d","target":"g-head-end","x":5,"y":10}`,
			`{"type":"dragStart","id":"g-head-b","x":10,"y":10}`,
			`{"type":"dragMove","id":"g-head-b","x":5,"y":10,"over":"g-head-d"}`,
			`{"type":"dragCancel","id":"g-head-b"}`,
		} {
			g.send(event)
		}
		g.expect("say B column moved to position 3 of 5", "say B column moved to position 4 of 5", "say D column moved to position 2 of 5")
		var got [][]string
		for range 3 {
			got = append(got, receive(t, changes, "reorder"))
		}
		want := [][]string{{"start", "c", "b", "d", "end"}, {"start", "c", "d", "b", "end"}, {"start", "d", "c", "b", "end"}}
		if !reflect.DeepEqual(got, want) {
			t.Fatalf("%s reorders %v, want %v", c.direction, got, want)
		}
	}
}

// desktop-controls.test.tsx "an editable cell edits from F2, Enter, a double click or typing;
// Enter and Tab commit what validate takes and move on, Escape cancels".
func TestDataGridCellsEditCommitAndCancel(t *testing.T) {
	rows := gridPeople()
	commits := make(chan string, 16)
	g := runGrid(t, func() Child {
		return Window(Props{"title": "t"}, DataGrid(Props{"id": "g", "rows": rows, "rowKey": gridPersonKey,
			"onCommit": func(c DataGridCommit) {
				commits <- fmt.Sprint(c.Key, " ", c.Column, " ", c.Value)
				if c.Column == "Name" {
					c.Row.(*gridPerson).Name = c.Value.(string)
				}
			},
			"columns": []DataGridColumn{
				{Key: "Name", Header: "Name", Editable: true},
				{Key: "Age", Header: "Age", Editable: true, EditValue: func(row any, _ int) any { return strconv.Itoa(row.(*gridPerson).Age) },
					Validate: func(value, _ any, _ int) string {
						if _, err := strconv.Atoi(fmt.Sprint(value)); err != nil {
							return "Age must be a whole number"
						}
						return ""
					}},
				{Key: "ID", Header: "Id"},
			}}))
	})
	g.send(`{"type":"key","id":"g-cell-1-Name","key":"F2"}`)
	g.expect("focus g-editor")
	g.send(`{"type":"change","id":"g-editor","value":"Annie"}`)
	g.send(`{"type":"key","id":"g-editor","key":"Enter"}`)
	g.expect("say Name changed to Annie", "focus g-cell-2-Name")
	// Enter on a cell is a click from the keyboard (no click count).
	g.send(`{"type":"click","id":"g-cell-2-Name"}`)
	g.expect("focus g-editor")
	g.send(`{"type":"change","id":"g-editor","value":"Robert"}`)
	g.send(`{"type":"escape","target":"g-editor"}`)
	g.expect("say Edit cancelled", "focus g-cell-2-Name")
	g.send(`{"type":"typeAhead","id":"g-body","query":"x","target":"g-cell-3-Age"}`)
	g.expect("focus g-editor")
	g.send(`{"type":"key","id":"g-editor","key":"Enter"}`)
	g.expect("say Age must be a whole number", "focus g-editor")
	g.send(`{"type":"change","id":"g-editor","value":"51"}`)
	g.send(`{"type":"key","id":"g-editor","key":"Tab"}`)
	g.expect("say Age changed to 51", "focus g-cell-3-ID")
	g.send(`{"type":"doubleClick","id":"g-cell-2-Age","clickCount":2}`)
	g.expect("focus g-editor")
	g.send(`{"type":"key","id":"g-editor","key":"ShiftTab"}`)
	g.expect("say Age changed to 40", "focus g-cell-2-Name")
	var got []string
	for range 3 {
		got = append(got, receive(t, commits, "commit"))
	}
	if want := []string{"1 Name Annie", "3 Age 51", "2 Age 40"}; !reflect.DeepEqual(got, want) {
		t.Fatalf("commits %v, want %v", got, want)
	}
}

// desktop-controls.test.tsx "a column's editor renders the edit, and its commit and cancel end it
// as the default field's do".
func TestDataGridColumnEditorEndsTheEdit(t *testing.T) {
	commits := make(chan any, 4)
	g := runGrid(t, func() Child {
		return Window(Props{"title": "t"}, DataGrid(Props{"id": "g", "rows": gridPeople(), "rowKey": gridPersonKey,
			"onCommit": func(c DataGridCommit) { commits <- c.Value },
			"columns": []DataGridColumn{{Key: "Age", Header: "Age", Editable: func(row any, _ int) bool { return row.(*gridPerson).ID != 2 },
				Editor: func(e DataGridEditor) Child {
					return Input(Props{"id": e.ID, "aria-label": e.Label, "value": fmt.Sprint(e.Value),
						"onChange": func(v string) { n, _ := strconv.Atoi(v); e.OnChange(n) },
						"onKeyDown": func(key string) {
							switch key {
							case "Enter":
								e.Commit("down")
							case "Delete":
								e.Cancel()
							}
						}})
				}}}}))
	})
	g.send(`{"type":"key","id":"g-cell-1-Age","key":"F2"}`)
	g.expect("focus g-editor")
	g.send(`{"type":"change","id":"g-editor","value":"31"}`)
	g.send(`{"type":"key","id":"g-editor","key":"Enter"}`)
	g.expect("say Age changed to 31", "focus g-cell-2-Age")
	// Not editable for this row.
	g.send(`{"type":"key","id":"g-cell-2-Age","key":"F2"}`)
	g.send(`{"type":"key","id":"g-cell-3-Age","key":"F2"}`)
	g.expect("focus g-editor")
	g.send(`{"type":"key","id":"g-editor","key":"Delete"}`)
	g.expect("say Edit cancelled", "focus g-cell-3-Age")
	if got := receive(t, commits, "commit"); got != 31 {
		t.Fatalf("commit %v, want 31", got)
	}
}

// desktop-controls.test.tsx "an editable grid's cells move focus with the arrows, Home/End and the
// page keys, mirrored right to left, and Shift extends the selection".
func TestDataGridCellsMoveFocusAndExtendTheSelection(t *testing.T) {
	for _, c := range []struct{ direction, forward string }{{"ltr", "ArrowRight"}, {"rtl", "ArrowLeft"}} {
		var rows []any
		for i := range 10 {
			rows = append(rows, &gridPerson{i + 1, fmt.Sprint("P", i+1), i})
		}
		selected := []any{}
		changes := make(chan []any, 8)
		g := runGrid(t, func() Child {
			return Window(Props{"title": "t"}, DataGrid(Props{"id": "g", "rows": rows, "rowKey": gridPersonKey, "height": 200, "rowHeight": 40,
				"style": S{"textDirection": c.direction}, "selectionMode": "multiple", "selectedKeys": selected,
				"onSelectionChange": func(keys []any) { changes <- keys; selected = keys },
				"columns":           []DataGridColumn{{Key: "Name", Header: "Name", Editable: true}, {Key: "Age", Header: "Age"}, {Key: "ID", Header: "Id"}}}))
		})
		for _, step := range []struct{ id, key, focus string }{
			{"g-cell-1-Age", c.forward, "g-cell-1-ID"},
			{"g-cell-1-Age", "ArrowDown", "g-cell-2-Age"},
			{"g-cell-1-Age", "ArrowUp", "g-head-Age"},
			{"g-head-Age", "ArrowDown", "g-cell-1-Age"},
			{"g-cell-1-Age", "End", "g-cell-1-ID"},
			{"g-cell-1-Age", "Home", "g-cell-1-Name"},
			// The 162 px of rows under the header hold four whole ones: a page.
			{"g-cell-1-Name", "PageDown", "g-cell-5-Name"},
		} {
			g.send(`{"type":"key","id":"` + step.id + `","key":"` + step.key + `"}`)
			g.expect("focus " + step.focus)
		}
		g.send(`{"type":"click","id":"g-cell-2-Name","clickCount":1}`)
		g.send(`{"type":"key","id":"g-cell-2-Name","key":"ShiftArrowDown"}`)
		g.expect("focus g-cell-3-Name")
		g.send(`{"type":"key","id":"g-cell-3-Name","key":"ModSpace"}`)
		var got [][]any
		for range 3 {
			got = append(got, receive(t, changes, "selection"))
		}
		if want := [][]any{{2}, {2, 3}, {2}}; !reflect.DeepEqual(got, want) {
			t.Fatalf("%s selections %v, want %v", c.direction, got, want)
		}
	}
}

// desktop-controls.test.tsx "an edit started by typing takes what that key typed alone, however
// quickly the next key comes".
func TestDataGridAnEditStartedByTypingTakesWhatThatKeyTyped(t *testing.T) {
	rows := gridPeople()
	commits := make(chan string, 16)
	g := runGrid(t, func() Child {
		return Window(Props{"title": "t"}, DataGrid(Props{"id": "g", "rows": rows, "rowKey": gridPersonKey,
			"onCommit": func(c DataGridCommit) { commits <- fmt.Sprint(c.Key, " ", c.Column, " ", c.Value) },
			"columns": []DataGridColumn{
				{Key: "Name", Header: "Name", Editable: func(row any, _ int) bool { return row.(*gridPerson).Name == "Bob" }},
				{Key: "Age", Header: "Age", Editable: true}}}))
	})
	typed := func(query, target string) {
		g.send(`{"type":"typeAhead","id":"g-body","query":"` + query + `","target":"` + target + `"}`)
	}
	enter := func() { g.send(`{"type":"key","id":"g-editor","key":"Enter"}`) }
	// "5⏎6⏎7⏎" typed fast: the type-ahead string runs on from one cell to the next.
	typed("5", "g-cell-1-Age")
	g.expect("focus g-editor")
	enter()
	g.expect("say Age changed to 5", "focus g-cell-2-Age")
	typed("56", "g-cell-2-Age")
	g.expect("focus g-editor")
	enter()
	g.expect("say Age changed to 6", "focus g-cell-3-Age")
	typed("567", "g-cell-3-Age")
	g.expect("focus g-editor")
	// A key before the editor took the focus adds to the edit.
	typed("5678", "g-cell-3-Age")
	enter()
	g.expect("say Age changed to 78", "focus g-cell-3-Age")
	// "b" goes to Bob's row, whose name edits: the "o" typed there starts its edit.
	typed("b", "g-cell-1-Name")
	g.expect("focus g-cell-2-Name")
	typed("bo", "g-cell-2-Name")
	g.expect("focus g-editor")
	enter()
	g.expect("say Name changed to o", "focus g-cell-3-Name")
	var got []string
	for range 4 {
		got = append(got, receive(t, commits, "commit"))
	}
	if want := []string{"1 Age 5", "2 Age 6", "3 Age 78", "2 Name o"}; !reflect.DeepEqual(got, want) {
		t.Fatalf("commits %v, want %v", got, want)
	}
}

// desktop-controls.test.tsx "the row being edited stays mounted as the grid scrolls it out of view
// and back, its draft kept, and an edit whose row goes ends cancelled".
func TestDataGridKeepsTheRowBeingEditedMountedAsItScrolls(t *testing.T) {
	var all []any
	for i := range 80 {
		all = append(all, &gridPerson{i + 1, fmt.Sprint("P", i+1), 20 + i})
	}
	rows := all
	offset := 0.0
	var commits []any
	view := func() Child {
		return Window(Props{"title": "t"}, DataGrid(Props{"id": "g", "rows": rows, "rowKey": gridPersonKey, "height": 200, "rowHeight": 40, "offset": offset,
			"onScroll": func(next, _ float64, _ ScrollInfo) { offset = next },
			"onCommit": func(c DataGridCommit) { commits = append(commits, c.Value) },
			"columns":  []DataGridColumn{{Key: "Name", Header: "Name"}, {Key: "Age", Header: "Age", Editable: true}}}))
	}
	scope := newRenderScope()
	var tree *CompiledTree
	render := func() { tree = compileTree(view, false, "auto", scope, true, &Size{400, 300}, tree) }
	handler := func(id, name string) func(string) {
		h, ok := tree.Handlers[id][name].(func(string))
		if !ok {
			t.Fatalf("%s has no %s", id, name)
		}
		return h
	}
	render()
	handler("g-cell-1-Age", "onKeyDown")("F2")
	render()
	handler("g-editor", "onChange")("209")
	offset = 1500
	render()
	if tree.Nodes["g-cell-2-Name"] != nil || tree.Nodes["g-editor"] == nil || tree.Nodes["g-editor"].F["value"] != "209" {
		t.Fatalf("scrolled away: row 2 %v, editor %v", tree.Nodes["g-cell-2-Name"] != nil, tree.Nodes["g-editor"])
	}
	offset = 0
	render()
	if tree.Nodes["g-editor"] == nil || tree.Nodes["g-editor"].F["value"] != "209" {
		t.Fatalf("scrolled back: editor %v", tree.Nodes["g-editor"])
	}
	handler("g-editor", "onKeyDown")("Enter")
	if !reflect.DeepEqual(commits, []any{"209"}) {
		t.Fatalf("commits %v", commits)
	}
	render()
	handler("g-cell-2-Age", "onKeyDown")("F2")
	render()
	rows = slices.DeleteFunc(slices.Clone(all), func(row any) bool { return row.(*gridPerson).ID == 2 })
	render()
	if tree.Nodes["g-editor"] != nil {
		t.Fatal("the edit of a row the grid no longer shows stays open")
	}
	// It ended: the row back does not bring it back.
	rows = all
	render()
	if tree.Nodes["g-editor"] != nil || !reflect.DeepEqual(commits, []any{"209"}) {
		t.Fatalf("row back: editor %v, commits %v", tree.Nodes["g-editor"] != nil, commits)
	}
}

// gridOf80 is 80 people (ids 1 to 80) in a grid 200 px high of 40 px rows whose Age edits, each
// scroll it asks for sent to scrolls, over a "remove" pressable that runs remove.
func gridOf80(rows *[]any, scrolls chan<- float64, remove func()) func() Child {
	for i := range 80 {
		*rows = append(*rows, &gridPerson{i + 1, fmt.Sprint("P", i+1), 20 + i})
	}
	offset := 0.0
	return func() Child {
		return Window(Props{"title": "t"}, Column(Props{},
			DataGrid(Props{"id": "g", "rows": *rows, "rowKey": gridPersonKey, "height": 200, "rowHeight": 40, "offset": offset,
				"onScroll": func(next, _ float64, _ ScrollInfo) { offset = next; scrolls <- next },
				"columns":  []DataGridColumn{{Key: "Name", Header: "Name"}, {Key: "Age", Header: "Age", Editable: true}}}),
			Pressable(Props{"id": "remove", "onClick": remove}, Text(Props{}, "Remove"))))
	}
}

// desktop-controls.test.tsx "Escape on an edit scrolled out of view scrolls its row back and
// focuses its cell".
func TestDataGridEscapeOnAnEditScrolledAwayScrollsBackToItsCell(t *testing.T) {
	var rows []any
	scrolls := make(chan float64, 8)
	g := runGrid(t, gridOf80(&rows, scrolls, func() {}))
	g.send(`{"type":"key","id":"g-cell-3-Age","key":"F2"}`)
	g.expect("focus g-editor")
	g.send(`{"type":"scroll","id":"g-body","offset":1500,"max":3038,"source":"user"}`)
	receive(t, scrolls, "scroll away")
	g.send(`{"type":"escape","target":"g-editor"}`)
	g.expect("say Edit cancelled", "focus g-cell-3-Age")
	// Row 3, the third, shows at the top of the 162 px under the header.
	if got := receive(t, scrolls, "scroll back"); got != 80 {
		t.Fatalf("scrolled to %v, want 80", got)
	}
}

// desktop-controls.test.tsx "the edited row going takes the focus to the same column's cell in the
// nearest row left, scrolled to, or its header without rows".
func TestDataGridTheEditedRowGoingFocusesTheNearestRow(t *testing.T) {
	var rows []any
	scrolls := make(chan float64, 8)
	// Each press of "remove" drops the next of these rows (none: all).
	drops, next := [][]int{{2}, {4, 5, 6}, {7}, {80}, nil}, 0
	g := runGrid(t, gridOf80(&rows, scrolls, func() {
		drop := drops[next]
		next++
		rows = slices.DeleteFunc(slices.Clone(rows), func(row any) bool { return drop == nil || slices.Contains(drop, row.(*gridPerson).ID) })
	}))
	// In view: the next row takes its place.
	g.send(`{"type":"key","id":"g-cell-2-Age","key":"F2"}`)
	g.expect("focus g-editor")
	g.send(`{"type":"click","id":"remove"}`)
	g.expect("say Edit cancelled", "focus g-cell-3-Age")
	// The two after it go too (a filter): the one before it is nearer.
	g.send(`{"type":"key","id":"g-cell-4-Age","key":"F2"}`)
	g.expect("focus g-editor")
	g.send(`{"type":"click","id":"remove"}`)
	g.expect("say Edit cancelled", "focus g-cell-3-Age")
	// Scrolled out of view: the grid scrolls back to it, the third row.
	g.send(`{"type":"key","id":"g-cell-7-Age","key":"F2"}`)
	g.expect("focus g-editor")
	g.send(`{"type":"scroll","id":"g-body","offset":1500,"max":2878,"source":"user"}`)
	receive(t, scrolls, "scroll away")
	g.send(`{"type":"click","id":"remove"}`)
	g.expect("say Edit cancelled", "focus g-cell-8-Age")
	if got := receive(t, scrolls, "scroll back"); got != 80 {
		t.Fatalf("scrolled to %v, want 80", got)
	}
	// The commit that focuses it shows it in place: native scrolls to a focused cell only there.
	if at, placed := g.shows("g-body", "g-cell-8-Age"); at != 80 || !placed {
		t.Fatalf("focused, the grid shows offset %v with the cell in place %v, want 80 and true", at, placed)
	}
	// The last row: the one before it.
	g.send(`{"type":"scroll","id":"g-body","offset":2838,"max":2838,"source":"user"}`)
	receive(t, scrolls, "scroll to the end")
	g.send(`{"type":"key","id":"g-cell-80-Age","key":"F2"}`)
	g.expect("focus g-editor")
	g.send(`{"type":"click","id":"remove"}`)
	g.expect("say Edit cancelled", "focus g-cell-79-Age")
	g.send(`{"type":"key","id":"g-cell-79-Age","key":"F2"}`)
	g.expect("focus g-editor")
	g.send(`{"type":"click","id":"remove"}`)
	g.expect("say Edit cancelled", "focus g-head-Age")
}

// desktop-controls.test.tsx "a refused value shows its message by the editor; refused as focus
// leaves the field, the edit ends cancelled and says why".
func TestDataGridARefusedValueShowsItsMessageAndABlurEndsTheEdit(t *testing.T) {
	commits := make(chan any, 4)
	columns := []DataGridColumn{{Key: "Name", Header: "Name"}, {Key: "Age", Header: "Age", Editable: true,
		Validate: func(value, _ any, _ int) string {
			if _, err := strconv.Atoi(fmt.Sprint(value)); err != nil {
				return "Age must be a whole number"
			}
			return ""
		}}}
	view := func() Child {
		return Window(Props{"title": "t"}, DataGrid(Props{"id": "g", "rows": gridPeople(), "rowKey": gridPersonKey,
			"onCommit": func(c DataGridCommit) { commits <- c.Value }, "columns": columns}))
	}
	g := runGrid(t, view)
	g.send(`{"type":"key","id":"g-cell-1-Age","key":"F2"}`)
	g.expect("focus g-editor")
	g.send(`{"type":"change","id":"g-editor","value":"x"}`)
	g.send(`{"type":"key","id":"g-editor","key":"Enter"}`)
	g.expect("say Age must be a whole number", "focus g-editor")
	g.send(`{"type":"blur","id":"g-editor"}`)
	g.expect("say Age must be a whole number. Edit cancelled")
	g.send(`{"type":"key","id":"g-cell-2-Age","key":"F2"}`)
	g.expect("focus g-editor")
	select {
	case c := <-commits:
		t.Fatalf("committed %v", c)
	default:
	}

	// The message shows by the editor while the edit stays open, and goes with it.
	scope := newRenderScope()
	var tree *CompiledTree
	render := func() { tree = compileTree(view, false, "auto", scope, true, &Size{400, 300}, tree) }
	shown := func() bool {
		for _, n := range tree.Nodes {
			if n.F["text"] == "Age must be a whole number" {
				return true
			}
		}
		return false
	}
	render()
	tree.Handlers["g-cell-1-Age"]["onKeyDown"].(func(string))("F2")
	render()
	tree.Handlers["g-editor"]["onChange"].(func(string))("x")
	render()
	if shown() {
		t.Fatal("a message before the value was refused")
	}
	tree.Handlers["g-editor"]["onKeyDown"].(func(string))("Enter")
	render()
	if !shown() || tree.Nodes["g-editor"] == nil {
		t.Fatalf("refused: message %v, editor %v", shown(), tree.Nodes["g-editor"] != nil)
	}
	tree.Handlers["g-editor"]["onBlur"].(func())()
	render()
	if shown() || tree.Nodes["g-editor"] != nil {
		t.Fatalf("blurred: message %v, editor %v", shown(), tree.Nodes["g-editor"] != nil)
	}
}

// desktop-controls.test.tsx "Ctrl+Home and Ctrl+End on a cell go to the grid's first and last cell".
func TestDataGridCtrlHomeAndEndGoToTheFirstAndLastCell(t *testing.T) {
	var rows []any
	for i := range 20 {
		rows = append(rows, &gridPerson{i + 1, fmt.Sprint("P", i+1), i})
	}
	offset := 0.0
	g := runGrid(t, func() Child {
		return Window(Props{"title": "t"}, DataGrid(Props{"id": "g", "rows": rows, "rowKey": gridPersonKey, "height": 200, "rowHeight": 40,
			"offset": offset, "onScroll": func(next, _ float64, _ ScrollInfo) { offset = next },
			"columns": []DataGridColumn{{Key: "Name", Header: "Name", Editable: true}, {Key: "Age", Header: "Age"}, {Key: "ID", Header: "Id"}}}))
	})
	g.send(`{"type":"key","id":"g-cell-5-Age","key":"ModEnd"}`)
	g.expect("focus g-cell-20-ID")
	g.send(`{"type":"key","id":"g-cell-20-ID","key":"ModHome"}`)
	g.expect("focus g-cell-1-Name")
}

// desktop-controls.test.tsx "double-clicking a column's edge fits its text as the system's text
// size lays it out".
func TestDataGridFitsAColumnAtTheSystemTextSize(t *testing.T) {
	if err := canvasLibrary(); err != nil {
		t.Skipf("measuring text needs the native library: %v", err)
	}
	const text = "Wolfeschlegelsteinhausen"
	resizes := make(chan float64, 4)
	g := runGrid(t, func() Child {
		return Window(Props{"title": "t"}, DataGrid(Props{"id": "g", "rows": []any{&gridPerson{1, text, 0}}, "rowKey": gridPersonKey,
			"onColumnResize": func(_ string, width float64) { resizes <- width },
			"columns":        []DataGridColumn{{Key: "Name", Header: "Name", Width: 60, Resizable: true}}}))
	})
	t.Cleanup(func() { setEnvironment(map[string]any{"fontScale": 1.0}) })
	g.send(`{"type":"environment","fontScale":1.5,"reducedMotion":false,"pointer":"fine"}`)
	g.send(`{"type":"doubleClick","id":"g-resize-Name","clickCount":2}`)
	want := math.Ceil(measureNative(fontSpec{size: 19.5, weight: 400, family: FontFamily}, text, plainTextStyle)[0]) + 20
	if got := receive(t, resizes, "fit"); got != want {
		t.Fatalf("fit %v, want %v", got, want)
	}
}
