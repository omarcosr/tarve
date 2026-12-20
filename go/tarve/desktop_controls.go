package tarve

import (
	"fmt"
	"math"
	"reflect"
	"slices"
	"strconv"
	"strings"
	"unicode"
)

// Desktop collections of @tarve/core (desktop-controls.ts, collection-selection.ts).

// selectionGesture is how a press or key changes a multiselectable collection's selection:
// "replace", "toggle", "extend", "add" or "all"; "" for none.
func clickGesture(e PointerEvent) string {
	toggle := e.CtrlKey || e.MetaKey
	if e.ShiftKey {
		if toggle {
			return "add"
		}
		return "extend"
	}
	if toggle {
		return "toggle"
	}
	return "replace"
}

func keyGesture(key string) string {
	switch key {
	case "ModSpace":
		return "toggle"
	case "SelectAll":
		return "all"
	case "ShiftArrowUp", "ShiftArrowDown", "ShiftHome", "ShiftEnd", "ShiftPageUp", "ShiftPageDown":
		return "extend"
	}
	return ""
}

// nextSelection is the selection after gesture on target: order holds the items that can be
// selected, as shown. Keys come in that order, then the selected ones it does not show; a range
// runs from anchor, else from the first selected item.
func nextSelection[K comparable](order, selected []K, anchor *K, target K, gesture string) ([]K, K) {
	chosen := map[K]bool{}
	if gesture != "replace" && gesture != "extend" {
		for _, k := range selected {
			chosen[k] = true
		}
	}
	from := target
	if anchor != nil && slices.Contains(order, *anchor) {
		from = *anchor
	} else {
		for _, k := range order {
			if slices.Contains(selected, k) {
				from = k
				break
			}
		}
	}
	rangeKeys := func() []K {
		start, end := slices.Index(order, from), slices.Index(order, target)
		if start < 0 || end < 0 {
			return []K{target}
		}
		return order[min(start, end) : max(start, end)+1]
	}
	switch gesture {
	case "replace":
		chosen[target] = true
	case "toggle":
		if chosen[target] {
			delete(chosen, target)
		} else {
			chosen[target] = true
		}
	case "extend", "add":
		for _, k := range rangeKeys() {
			chosen[k] = true
		}
	case "all":
		for _, k := range order {
			chosen[k] = true
		}
	}
	var keys []K
	for _, k := range order {
		if chosen[k] {
			keys = append(keys, k)
		}
	}
	for _, k := range selected {
		if chosen[k] && !slices.Contains(order, k) {
			keys = append(keys, k)
		}
	}
	if gesture == "replace" || gesture == "toggle" {
		return keys, target
	}
	return keys, from
}

// selectionAnchors are multiselectable collections' anchors, per render scope by collection id.
func selectionAnchors(scope *renderScope) map[string]any {
	return scopedState(scope, "tarve.selectionAnchors", func() map[string]any { return map[string]any{} })
}

// TreeNode is a TreeView node; Icon is an icon name, Data the app's own.
type TreeNode struct {
	ID, Label string
	Children  []TreeNode
	Disabled  bool
	Icon      string
	Data      any
}

type flatTreeNode struct {
	node   *TreeNode
	depth  int
	parent *TreeNode
}

func flattenTree(nodes []TreeNode, expanded map[string]bool, depth int, out []flatTreeNode, parent *TreeNode) []flatTreeNode {
	for i := range nodes {
		node := &nodes[i]
		out = append(out, flatTreeNode{node, depth, parent})
		if len(node.Children) > 0 && expanded[node.ID] {
			out = flattenTree(node.Children, expanded, depth+1, out, node)
		}
	}
	return out
}

// TreeView is a controlled desktop tree with roving keyboard focus. Props: nodes ([]TreeNode),
// expandedIds ([]string), selectedId, selectionMode ("single" or "multiple": a click selects the
// node alone, Ctrl/Cmd+click toggles it, Shift+click and Shift with the moving keys select from the
// anchor, Ctrl/Cmd+Space toggles, Ctrl/Cmd+A selects every visible node), selectedIds ([]string),
// indent (18), rowHeight (32), onExpandedChange([]string), onSelectedChange(func(string, TreeNode)),
// onSelectionChange([]string), onActivate(func(string, TreeNode)), id, style.
func TreeView(p Props) *VNode { return jsx(treeViewType, p) }

// TreeView renders where the compiler reaches it, so it has its own path and direction.
var treeViewType = &controlType{render: treeView}

func treeView(p Props, at place) Child {
	p = copyProps(p)
	nodes, _ := p["nodes"].([]TreeNode)
	ids := map[string]bool{}
	var visit func([]TreeNode)
	visit = func(items []TreeNode) {
		for _, item := range items {
			if item.ID == "" {
				panic("tarve: TreeView node ids must not be empty")
			}
			if ids[item.ID] {
				panic("tarve: TreeView node ids must be unique: " + item.ID)
			}
			ids[item.ID] = true
			visit(item.Children)
		}
	}
	visit(nodes)
	indent, rowHeight := numOr(p, "indent", 18), numOr(p, "rowHeight", 32)
	if !finite(indent, rowHeight) || indent < 0 || rowHeight <= 0 {
		panic("tarve: TreeView indent must be nonnegative and rowHeight must be greater than zero")
	}
	expandedIDs, _ := p["expandedIds"].([]string)
	expanded := map[string]bool{}
	for _, e := range expandedIDs {
		expanded[e] = true
	}
	if len(expanded) != len(expandedIDs) {
		panic("tarve: TreeView expandedIds must be unique")
	}
	visible := flattenTree(nodes, expanded, 0, nil, nil)
	selectedID, hasSelected := p["selectedId"].(string)
	if hasSelected && !ids[selectedID] {
		panic("tarve: TreeView selectedId must reference a node")
	}
	multiple := p["selectionMode"] == "multiple"
	selectedIDs, _ := p["selectedIds"].([]string)
	chosen := map[string]bool{}
	for _, s := range selectedIDs {
		if chosen[s] {
			panic("tarve: TreeView selectedIds must be unique")
		}
		if !ids[s] {
			panic("tarve: TreeView selectedIds must reference nodes")
		}
		chosen[s] = true
	}
	onExpandedChange, _ := p["onExpandedChange"].(func([]string))
	onSelectedChange, _ := p["onSelectedChange"].(func(string, TreeNode))
	onSelectionChange, _ := p["onSelectionChange"].(func([]string))
	onActivate, _ := p["onActivate"].(func(string, TreeNode))
	id, style := str(p, "id"), styleOf(p)
	without(p, "nodes", "expandedIds", "selectedId", "selectionMode", "selectedIds", "indent", "rowHeight", "onExpandedChange",
		"onSelectedChange", "onSelectionChange", "onActivate", "style")
	if id == "" {
		delete(p, "id")
	}
	setExpanded := func(nodeID string, next bool) {
		values := slices.Clone(expandedIDs)
		if next && !expanded[nodeID] {
			values = append(values, nodeID)
		} else if !next {
			values = slices.DeleteFunc(values, func(v string) bool { return v == nodeID })
		}
		if onExpandedChange != nil {
			onExpandedChange(values)
		}
	}
	focus := focusLater(at.scope)
	base := id
	if base == "" {
		base = at.path
	}
	rowIDOf := func(nodeID string) string { return base + "-node-" + nodeID }
	anchors := selectionAnchors(at.scope)
	selectWith := func(nodeID, gesture string) {
		var order []string
		for _, entry := range visible {
			if !entry.node.Disabled {
				order = append(order, entry.node.ID)
			}
		}
		var anchor *string
		if a, ok := anchors[base].(string); ok {
			anchor = &a
		}
		keys, next := nextSelection(order, selectedIDs, anchor, nodeID, gesture)
		anchors[base] = next
		if onSelectionChange != nil {
			onSelectionChange(keys)
		}
	}
	direction := at.direction(style["textDirection"])
	rtl := direction == "rtl"
	rows := make([]Child, len(visible))
	for i, entry := range visible {
		node, depth, parent := *entry.node, entry.depth, entry.parent
		hasChildren := len(node.Children) > 0
		isExpanded := hasChildren && expanded[node.ID]
		selected := node.ID == selectedID && hasSelected
		if multiple {
			selected = chosen[node.ID]
		}
		rowID := rowIDOf(node.ID)
		control := S{"role": "treeitem", "label": node.Label, "selected": selected}
		if hasChildren {
			control["expanded"] = isExpanded
		}
		padding := S{"left": 6 + float64(depth)*indent, "right": 8}
		if rtl {
			padding = S{"right": 6 + float64(depth)*indent, "left": 8}
		}
		background := "#00000000"
		if selected {
			background = T.Muted
		}
		var toggle Child = View(Props{"style": S{"width": 20, "height": 20, "shrink": 0}})
		if hasChildren {
			verb, chevron := "Expand", "chevron-right"
			if rtl {
				chevron = "chevron-left"
			}
			if isExpanded {
				verb, chevron = "Collapse", "chevron-down"
			}
			toggle = Pressable(Props{"id": rowID + "-toggle", "focusable": false, "control": S{"role": "button", "label": verb + " " + node.Label},
				"onClick":  func() { setExpanded(node.ID, !isExpanded) },
				"style":    S{"width": 20, "height": 20, "align": "center", "justify": "center", "background": "#00000000"},
				"children": Icon(Props{"name": chevron, "size": 13})})
		}
		color := T.Foreground
		if node.Disabled {
			color = T.DisabledForeground
		}
		var icon Child
		if node.Icon != "" {
			icon = Icon(Props{"name": node.Icon, "size": 15, "color": color})
		}
		rows[i] = Pressable(Props{"key": node.ID, "id": rowID, "disabled": trueOrNil(node.Disabled), "control": control,
			"onClick": func(e PointerEvent) {
				if !multiple {
					if onSelectedChange != nil {
						onSelectedChange(node.ID, node)
					}
					if onActivate != nil {
						onActivate(node.ID, node)
					}
					return
				}
				gesture := clickGesture(e)
				selectWith(node.ID, gesture)
				if gesture == "replace" && onActivate != nil {
					onActivate(node.ID, node)
				}
			},
			// WAI-ARIA tree: Right opens a closed node, then goes to its first child; Left closes an
			// open node, else goes to its parent (the other way round right-to-left).
			"onKeyDown": func(pressed string) {
				key := logicalArrow(pressed, direction)
				switch {
				case key == "ArrowRight" && hasChildren:
					if !isExpanded {
						setExpanded(node.ID, true)
					} else {
						focus(rowIDOf(node.Children[0].ID))
					}
				case key == "ArrowLeft":
					if isExpanded {
						setExpanded(node.ID, false)
					} else if parent != nil {
						focus(rowIDOf(parent.ID))
					}
				case multiple:
					if gesture := keyGesture(key); gesture != "" {
						selectWith(node.ID, gesture)
					}
				}
			},
			"style": S{"height": rowHeight, "minHeight": rowHeight, "shrink": 0, "direction": "row", "align": "center", "gap": 6, "padding": padding,
				"radius": RadiusSm, "background": background, "hover": S{"background": T.Muted}, "disabled": S{"foreground": T.DisabledForeground}},
			"children": []Child{toggle, icon, Text(Props{"size": 13, "color": color, "children": node.Label})}})
	}
	control := S{"role": "tree", "orientation": "vertical", "label": "Tree"}
	if multiple {
		control["multiselectable"] = true
	}
	p["control"], p["gap"] = control, 1
	p["style"] = merge(S{"width": "100%"}, style)
	// Typing moves focus to the next visible node the text names.
	p["onTypeAhead"] = func(e TypeAheadEvent) {
		from := -1
		for i, entry := range visible {
			if rowIDOf(entry.node.ID) == e.Target {
				from = i
				break
			}
		}
		index := TypeAheadMatch(e.Query, len(visible), func(i int) string {
			if visible[i].node.Disabled {
				return ""
			}
			return visible[i].node.Label
		}, from)
		if index >= 0 {
			focus(rowIDOf(visible[index].node.ID))
		}
	}
	p["children"] = rows
	return Column(p)
}

// DataGridSort is a DataGrid's sort: the column's key and "asc" or "desc".
type DataGridSort struct{ Column, Direction string }

// DataGridColumn is a DataGrid column: a cell shows Render(row, index), else Value(row, index),
// else the row's Key (a map key or struct field). Searchable defaults to true; Compare replaces the
// sort's comparison of values.
//
// Resizable: its width changes (onColumnResize) as its header's end edge is dragged, to fit its
// widest text when the edge is double-clicked, or by 10 px with Ctrl+Left/Right (Option on macOS)
// while its header has focus; it needs a numeric Width, and the grid then scrolls sideways.
// MinWidth (48 by default) and MaxWidth (nil or a number) bound a resize; MinWidth is also the
// width of a column without a numeric Width in a grid that scrolls sideways. Frozen ("start" or
// "end") keeps it at that edge while the other columns scroll sideways under it; frozen columns
// show first and last, and need a numeric Width. Reorderable: its header drags onto another
// column's to move it there, or Shift+Left/Right moves it while its header has focus
// (onColumnReorder), among the columns frozen as it is.
//
// Editable (true, or func(row any, index int) bool): its cells edit in place: F2, Enter, a double
// click or typing starts an edit, Escape cancels it, Enter and Tab commit it (onCommit) and move
// on; cells then take focus one by one, as a spreadsheet's do. EditValue is the value an edit
// starts from (the column's value by default); Validate checks a value before it commits (a
// message refuses it, keeping the edit open with that error shown; "" takes it; refused as focus
// leaves the field, a press elsewhere or Tab, the edit ends as Escape ends it, the message said);
// Editor renders the edit in place of the default text field, its field taking DataGridEditor.ID.
type DataGridColumn struct {
	Key         string
	Header      Child
	Value       func(row any, index int) any
	Render      func(row any, index int) Child
	Width       any
	Align       string
	Sortable    bool
	Searchable  *bool
	Compare     func(a, b any) int
	Resizable   bool
	MinWidth    any
	MaxWidth    any
	Frozen      string
	Reorderable bool
	Editable    any
	EditValue   func(row any, index int) any
	Validate    func(value, row any, index int) string
	Editor      func(editor DataGridEditor) Child
}

type gridEntry struct {
	row         any
	sourceIndex int
	key         any
}

func gridValue(column DataGridColumn, row any, index int) any {
	if column.Value != nil {
		return column.Value(row, index)
	}
	v := tableValue(TableColumn{Field: column.Key}, row, index)
	if v == "" {
		return nil
	}
	return v
}

func gridCell(column DataGridColumn, entry gridEntry) Child {
	var value any
	if column.Render != nil {
		value = column.Render(entry.row, entry.sourceIndex)
	}
	if value == nil {
		value = gridValue(column, entry.row, entry.sourceIndex)
	}
	switch v := value.(type) {
	case nil:
		return Text(Props{"size": 13, "children": ""})
	case bool:
		return Text(Props{"size": 13, "children": strconv.FormatBool(v)})
	case *VNode:
		return v
	}
	if _, ok := jsString(value); ok {
		return Text(Props{"size": 13, "children": value})
	}
	return Text(Props{"size": 13, "children": fmt.Sprint(value)})
}

// compareGridText compares text as the grid's collator does: case and accents aside (the
// type-ahead fold), runs of digits by their number.
func compareGridText(a, b string) int {
	x, y := []rune(string(foldName(a, false))), []rune(string(foldName(b, false)))
	i, j := 0, 0
	for i < len(x) && j < len(y) {
		if unicode.IsDigit(x[i]) && unicode.IsDigit(y[j]) {
			si, sj := i, j
			for i < len(x) && unicode.IsDigit(x[i]) {
				i++
			}
			for j < len(y) && unicode.IsDigit(y[j]) {
				j++
			}
			na := strings.TrimLeft(string(x[si:i]), "0")
			nb := strings.TrimLeft(string(y[sj:j]), "0")
			if len(na) != len(nb) {
				return len(na) - len(nb)
			}
			if c := strings.Compare(na, nb); c != 0 {
				return c
			}
			continue
		}
		if x[i] != y[j] {
			if x[i] < y[j] {
				return -1
			}
			return 1
		}
		i++
		j++
	}
	return (len(x) - i) - (len(y) - j)
}

func compareGridValues(a, b any) int {
	switch {
	case a == nil && b == nil:
		return 0
	case a == nil:
		return -1
	case b == nil:
		return 1
	}
	if x, ok := num(a); ok {
		if y, ok := num(b); ok {
			switch {
			case x < y:
				return -1
			case x > y:
				return 1
			}
			return 0
		}
	}
	if x, ok := a.(bool); ok {
		if y, ok := b.(bool); ok {
			if x == y {
				return 0
			}
			if y {
				return -1
			}
			return 1
		}
	}
	return compareGridText(fmt.Sprint(a), fmt.Sprint(b))
}

func gridToken(key any) string { return fmt.Sprintf("%T:%v", key, key) }

// DataGrid is a virtualized controlled data grid with local or manual sort, filtering and row
// selection. Props: columns ([]DataGridColumn), rows (a slice), rowKey(func(row any, index int)
// any), height (360), rowHeight (40), offset (0), overscan (3), sort (*DataGridSort), sortMode
// ("local", "manual"), filter, filterMode ("local", "manual"), selectionMode ("none", "single",
// "multiple"), selectedKeys ([]any), empty ("No results."), onSortChange(func(*DataGridSort)),
// onSelectionChange([]any), onRowActivate(func(row any, index int)), onScroll,
// onColumnResize(func(column string, width float64)): a resizable column's new width, rounded to
// a pixel within its MinWidth and MaxWidth; onColumnReorder(func(columns []string)): every
// column's key in its new order; onCommit(func(DataGridCommit)): an editable cell committed a
// value Validate took; id, style.
func DataGrid(p Props) *VNode { return jsx(dataGridType, p) }

// DataGrid renders where the compiler reaches it, so it has its own path and direction; it calls
// the app's row and column functions as it renders.
var dataGridType = &controlType{render: dataGrid, serial: always}

func dataGrid(p Props, at place) Child {
	p = copyProps(p)
	columns, _ := p["columns"].([]DataGridColumn)
	if len(columns) == 0 {
		panic("tarve: DataGrid requires at least one column")
	}
	keys := make([]string, len(columns))
	for i, c := range columns {
		keys[i] = c.Key
	}
	seenKeys := map[string]bool{}
	for _, k := range keys {
		if seenKeys[k] {
			panic("tarve: DataGrid column keys must be unique")
		}
		seenKeys[k] = true
	}
	wide, editing, reordering := gridColumnFeatures(columns)
	height, rowHeight, offset, overscanF := numOr(p, "height", 360), numOr(p, "rowHeight", 40), numOr(p, "offset", 0), numOr(p, "overscan", 3)
	if !finite(height, rowHeight, offset, overscanF) || height <= 0 || rowHeight <= 0 || offset < 0 || overscanF < 0 || overscanF != math.Trunc(overscanF) {
		panic("tarve: DataGrid requires positive height/rowHeight, nonnegative offset and integer overscan")
	}
	sort, _ := p["sort"].(*DataGridSort)
	if sort != nil {
		ok := false
		for _, c := range columns {
			ok = ok || (c.Key == sort.Column && c.Sortable)
		}
		if !ok {
			panic("tarve: DataGrid sort must reference a sortable column")
		}
	}
	sortMode, filter, filterMode := orString(p["sortMode"], "local"), str(p, "filter"), orString(p["filterMode"], "local")
	selectionMode := orString(p["selectionMode"], "none")
	selectedKeys, _ := p["selectedKeys"].([]any)
	selectedTokens := map[string]bool{}
	for _, k := range selectedKeys {
		selectedTokens[gridToken(k)] = true
	}
	if len(selectedTokens) != len(selectedKeys) {
		panic("tarve: DataGrid selectedKeys must be unique")
	}
	rowKey, _ := p["rowKey"].(func(row any, index int) any)
	var rows []any
	if list := p["rows"]; list != nil {
		rv := reflectSlice(list)
		rows = rv
	}
	entries := make([]gridEntry, len(rows))
	rowTokens := map[string]bool{}
	for i, row := range rows {
		var key any = i
		if rowKey != nil {
			key = rowKey(row, i)
		}
		token := gridToken(key)
		if rowTokens[token] {
			panic(fmt.Sprintf("tarve: DataGrid row keys must be unique: %v", key))
		}
		rowTokens[token] = true
		entries[i] = gridEntry{row, i, key}
	}
	empty, hasEmpty := p["empty"]
	if !hasEmpty {
		empty = "No results."
	}
	onSortChange, _ := p["onSortChange"].(func(*DataGridSort))
	onSelectionChange, _ := p["onSelectionChange"].(func([]any))
	onRowActivate, _ := p["onRowActivate"].(func(row any, index int))
	onScroll := p["onScroll"]
	if onScroll == nil {
		onScroll = func(float64, float64, ScrollInfo) {}
	}
	onColumnResize, _ := p["onColumnResize"].(func(column string, width float64))
	onColumnReorder, _ := p["onColumnReorder"].(func(columns []string))
	onCommit, _ := p["onCommit"].(func(DataGridCommit))
	id, style := str(p, "id"), styleOf(p)
	without(p, "columns", "rows", "rowKey", "height", "rowHeight", "offset", "overscan", "sort", "sortMode", "filter", "filterMode",
		"selectionMode", "selectedKeys", "empty", "onSortChange", "onSelectionChange", "onRowActivate", "onScroll", "onColumnResize",
		"onColumnReorder", "onCommit", "style")
	if id == "" {
		delete(p, "id")
	}
	visible := entries
	needle := strings.ToLower(strings.TrimSpace(filter))
	if needle != "" && filterMode == "local" {
		var shown []gridEntry
		for _, entry := range visible {
			for _, c := range columns {
				if c.Searchable != nil && !*c.Searchable {
					continue
				}
				v := gridValue(c, entry.row, entry.sourceIndex)
				text := ""
				if v != nil {
					text = fmt.Sprint(v)
				}
				if strings.Contains(strings.ToLower(text), needle) {
					shown = append(shown, entry)
					break
				}
			}
		}
		visible = shown
	}
	if sort != nil && sortMode == "local" {
		var column DataGridColumn
		for _, c := range columns {
			if c.Key == sort.Column {
				column = c
			}
		}
		direction := -1
		if sort.Direction == "asc" {
			direction = 1
		}
		visible = slices.Clone(visible)
		slices.SortStableFunc(visible, func(a, b gridEntry) int {
			if column.Compare != nil {
				return direction * column.Compare(a.row, b.row)
			}
			return direction * compareGridValues(gridValue(column, a.row, a.sourceIndex), gridValue(column, b.row, b.sourceIndex))
		})
	}
	multiple := selectionMode == "multiple"
	base := id
	if base == "" {
		base = at.path
	}
	anchors := selectionAnchors(at.scope)
	selectWith := func(entry gridEntry, gesture string) {
		if selectionMode == "none" {
			return
		}
		if !multiple {
			if onSelectionChange != nil {
				if selectedTokens[gridToken(entry.key)] {
					onSelectionChange([]any{})
				} else {
					onSelectionChange([]any{entry.key})
				}
			}
			return
		}
		order := make([]any, len(visible))
		for i, shown := range visible {
			order[i] = shown.key
		}
		var anchor *any
		if a, ok := anchors[base]; ok {
			anchor = &a
		}
		keys, next := nextSelection(order, selectedKeys, anchor, entry.key, gesture)
		anchors[base] = next
		if onSelectionChange != nil {
			onSelectionChange(keys)
		}
	}
	if wide || editing || reordering {
		return gridWithColumnFeatures(gridFeatures{p: p, id: id, base: base, style: style, at: at, columns: columns, visible: visible,
			selectedTokens: selectedTokens, selectWith: selectWith, wide: wide, editing: editing, reordering: reordering,
			height: height, rowHeight: rowHeight, offset: offset, overscan: int(overscanF), sort: sort, selectionMode: selectionMode,
			empty: empty, onSortChange: onSortChange, onRowActivate: onRowActivate, onScroll: onScroll,
			onResize: onColumnResize, onReorder: onColumnReorder, onCommit: onCommit})
	}
	headers := make([]Child, len(columns))
	for i, column := range columns {
		active := sort != nil && sort.Column == column.Key
		var label Child = column.Header
		if _, ok := jsString(label); ok {
			label = Text(Props{"size": 12, "weight": 600, "color": T.MutedForeground, "children": label})
		}
		var arrow Child
		if active {
			glyph := "↓"
			if sort.Direction == "asc" {
				glyph = "↑"
			}
			arrow = Text(Props{"size": 11, "color": T.MutedForeground, "children": glyph})
		}
		// The header cell lays its label out in a row: the column's horizontal alignment is justify here.
		justify := "start"
		if column.Align == "center" || column.Align == "end" {
			justify = column.Align
		}
		cell := S{"width": column.Width, "minWidth": 0, "height": "100%", "padding": S{"left": 10, "right": 10}, "direction": "row", "align": "center", "justify": justify, "gap": 5}
		if column.Width == nil {
			cell["flex"] = 1
		}
		content := []Child{label, arrow}
		if !column.Sortable {
			headers[i] = Row(Props{"key": column.Key, "style": cell, "children": content})
			continue
		}
		name := column.Key
		if s, ok := column.Header.(string); ok {
			name = s
		}
		control := S{"role": "button", "label": "Sort by " + name}
		if active {
			control["sortDirection"] = "descending"
			if sort.Direction == "asc" {
				control["sortDirection"] = "ascending"
			}
		}
		headers[i] = Pressable(idProps(id, "-sort-"+column.Key, Props{"key": column.Key, "control": control,
			"onClick": func() {
				if onSortChange == nil {
					return
				}
				switch {
				case !active:
					onSortChange(&DataGridSort{Column: column.Key, Direction: "asc"})
				case sort.Direction == "asc":
					onSortChange(&DataGridSort{Column: column.Key, Direction: "desc"})
				default:
					onSortChange(nil)
				}
			},
			// Table cells are square: Pressable's default rounding reads as a button.
			"style":    merge(cell, S{"radius": 0, "background": "#00000000", "hover": S{"background": T.Muted}, "focus": S{"outlineWidth": 0, "outlineStyle": "none"}}),
			"children": content}))
	}
	header := Row(idProps(id, "-header", Props{"style": S{"width": "100%", "height": 38, "shrink": 0, "borderWidth": S{"bottom": 1}, "borderColor": T.Border,
		"background": "#00000000"}, "children": headers}))
	bodyHeight := math.Max(rowHeight, height-38)
	var body Child
	if len(visible) == 0 {
		content := empty
		if _, ok := jsString(empty); ok {
			content = Text(Props{"size": 13, "color": T.MutedForeground, "children": empty})
		}
		body = View(idProps(id, "-empty", Props{"style": S{"height": bodyHeight, "align": "center", "justify": "center"}, "children": content}))
	} else {
		firstColumn := columns[0]
		selectable := selectionMode != "none"
		rowID := func(i int) string {
			s, _ := jsString(visible[i].key)
			if s == "" {
				s = fmt.Sprint(visible[i].key)
			}
			return base + "-row-" + s
		}
		body = VirtualList(idProps(id, "-body", Props{"count": len(visible), "itemHeight": rowHeight, "height": bodyHeight, "offset": offset,
			"overscan": int(overscanF), "keyForItem": func(i int) any { return visible[i].key }, "onScroll": onScroll,
			// Typing moves focus to the next row whose first column the text names.
			"typeAheadLabel": func(i int) string {
				v := gridValue(firstColumn, visible[i].row, visible[i].sourceIndex)
				if v == nil {
					return ""
				}
				return fmt.Sprint(v)
			},
			"itemFocusId": rowID,
			"renderItem": func(i int) Child {
				entry := visible[i]
				selected := selectedTokens[gridToken(entry.key)]
				control := S{"role": "row", "label": "Row " + strconv.Itoa(entry.sourceIndex+1)}
				if selectable {
					control = S{"role": "option", "label": "Row " + strconv.Itoa(entry.sourceIndex+1), "selected": selected}
				}
				background := "#00000000"
				if selected {
					background = T.Muted
				}
				cells := make([]Child, len(columns))
				for c, column := range columns {
					cs := S{"width": column.Width, "minWidth": 0, "height": "100%", "padding": S{"left": 10, "right": 10}, "align": orString(column.Align, "start"), "justify": "center"}
					if column.Width == nil {
						cs["flex"] = 1
					}
					cells[c] = View(Props{"key": column.Key, "style": cs, "children": gridCell(column, entry)})
				}
				rp := Props{"id": rowID(i), "control": control,
					"onClick": func(e PointerEvent) {
						selectWith(entry, clickGesture(e))
						if onRowActivate != nil {
							onRowActivate(entry.row, entry.sourceIndex)
						}
					},
					"style": S{"width": "100%", "height": rowHeight, "shrink": 0, "direction": "row", "radius": 0, "background": background,
						"hover": S{"background": T.Muted}, "borderWidth": S{"bottom": 1}, "borderColor": T.Border},
					"children": cells}
				if selectable {
					rp["rovingGroup"] = true
				}
				if multiple {
					rp["onKeyDown"] = func(key string) {
						if gesture := keyGesture(key); gesture != "" {
							selectWith(entry, gesture)
						}
					}
				}
				return Pressable(rp)
			}}))
	}
	control := S{"role": "grid", "orientation": "vertical", "label": "Data grid"}
	if multiple {
		control["multiselectable"] = true
	}
	p["control"] = control
	p["style"] = merge(S{"width": "100%", "height": height, "borderWidth": 1, "borderColor": T.Border, "radius": RadiusMd, "background": T.Card}, style)
	p["children"] = []Child{header, body}
	return Column(p)
}

func reflectSlice(list any) []any {
	switch v := list.(type) {
	case []any:
		return v
	}
	var out []any
	rv := reflect.ValueOf(list)
	if rv.Kind() != reflect.Slice {
		panic(fmt.Sprintf("tarve: DataGrid rows must be a slice, not %T", list))
	}
	for i := range rv.Len() {
		out = append(out, rv.Index(i).Interface())
	}
	return out
}
