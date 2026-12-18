package tarve

import (
	"reflect"
	"slices"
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
