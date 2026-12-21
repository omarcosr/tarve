package tarve

import (
	"fmt"
	"math"
	"strconv"
	"strings"
)

// DataGrid's resizable, frozen, reorderable and editable columns, as @tarve/core
// (desktop-controls.ts gridWithColumnFeatures).

// DataGridEditor is what a column's Editor renders from: the edit under way and what ends it.
// Value is what typing started the edit with, else the column's EditValue, else its value; Error
// what Validate said of the last commit, until the value changes; ID the id of the editor's field
// (the grid focuses it as the edit starts); Label the field's accessible name. Commit validates
// the value, hands it to onCommit, then moves focus ("down", "up", "next", "previous"; "stay" or
// "" back to the cell); an error keeps the edit open. Cancel ends the edit, the cell as it was.
type DataGridEditor struct {
	Row      any
	Index    int
	Column   string
	Value    any
	Error    string
	ID       string
	Label    string
	OnChange func(value any)
	Commit   func(move string)
	Cancel   func()
}

// DataGridCommit is an edit onCommit receives: the row (its source index and key), the column
// and the value.
type DataGridCommit struct {
	Row    any
	Index  int
	Key    any
	Column string
	Value  any
}

const (
	gridHeaderHeight = 38
	// gridMinWidth is the narrowest a resize takes a column, and a column without a numeric width
	// in a grid that scrolls sideways.
	gridMinWidth = 48
	// gridResizeStep is how far Ctrl/Option with Left or Right resizes a column.
	gridResizeStep = 10
	// gridResizeHit is how wide a column's resize handle takes presses, centred on its end edge.
	gridResizeHit = 8
)

// gridEditKeys are where focus goes from an editor's key as its edit commits.
var gridEditKeys = map[string]string{"Enter": "down", "ShiftEnter": "up", "Tab": "next", "ShiftTab": "previous"}

// gridEdit is an open edit; row and at are where its cell last showed, its row's index among the
// rows shown then (order) and its column's index.
type gridEdit struct {
	token, column string
	row, at       int
	order         []gridEntry
	value         any
	err           string
}

// gridUI is a grid's own state between renders: the open edit, the edge being dragged, the
// header dragged over another and the last type-ahead string typed on its cells ("" for none).
type gridUI struct {
	edit   *gridEdit
	resize *struct {
		column         string
		width, x, last float64
	}
	drag  *struct{ column, over string }
	typed string
}

func gridUIOf(scope *renderScope, base string) *gridUI {
	grids := scopedState(scope, "tarve.dataGridUi", func() map[string]*gridUI { return map[string]*gridUI{} })
	ui := grids[base]
	if ui == nil {
		ui = &gridUI{}
		grids[base] = ui
	}
	return ui
}

func columnName(column DataGridColumn) string {
	if s, ok := jsString(column.Header); ok {
		return s
	}
	return column.Key
}

// gridText is String(value), as the cells show it.
func gridText(v any) string {
	if s, ok := jsString(v); ok {
		return s
	}
	return fmt.Sprint(v)
}

// mirroredKey is key as a left-to-right grid takes it: right to left, Left and Right swap, alone
// and with Shift or the word modifier.
func mirroredKey(key string, rtl bool) string {
	if !rtl {
		return key
	}
	switch {
	case len(key) >= 4 && key[len(key)-4:] == "Left":
		return key[:len(key)-4] + "Right"
	case len(key) >= 5 && key[len(key)-5:] == "Right":
		return key[:len(key)-5] + "Left"
	}
	return key
}

// gridColumnFeatures checks the columns' resize, freeze, reorder and edit options: whether one is
// frozen or resizable (the grid scrolls sideways), editable or reorderable.
func gridColumnFeatures(columns []DataGridColumn) (wide, editing, reordering bool) {
	for _, column := range columns {
		if column.Frozen != "" || column.Resizable {
			if column.Frozen != "" && column.Frozen != "start" && column.Frozen != "end" {
				panic(`tarve: DataGrid column ` + column.Key + `: frozen must be "start" or "end"`)
			}
			if w, ok := num(column.Width); !ok || !finite(w) || w < 0 {
				panic("tarve: DataGrid column " + column.Key + ": a frozen or resizable column needs a numeric width")
			}
			wide = true
		}
		if column.MinWidth != nil || column.MaxWidth != nil {
			minW, maxW := 0.0, math.Inf(1)
			minOK, maxOK := true, true
			if column.MinWidth != nil {
				minW, minOK = num(column.MinWidth)
			}
			if column.MaxWidth != nil {
				maxW, maxOK = num(column.MaxWidth)
			}
			if !minOK || !maxOK || !finite(minW) || minW < 0 || math.IsNaN(maxW) || maxW < minW {
				panic("tarve: DataGrid column " + column.Key + ": minWidth and maxWidth must be nonnegative, the min no wider")
			}
		}
		if column.Editable != nil && column.Editable != false {
			editing = true
		}
		if column.Reorderable {
			reordering = true
		}
	}
	return
}

type gridFeatures struct {
	p              Props
	id, base       string
	style          S
	at             place
	columns        []DataGridColumn
	visible        []gridEntry
	selectedTokens map[string]bool
	selectWith     func(gridEntry, string)
	wide, editing  bool
	reordering     bool
	height         float64
	rowHeight      float64
	offset         float64
	overscan       int
	sort           *DataGridSort
	selectionMode  string
	empty          Child
	onSortChange   func(*DataGridSort)
	onRowActivate  func(row any, index int)
	onScroll       any
	onResize       func(column string, width float64)
	onReorder      func(columns []string)
	onCommit       func(DataGridCommit)
}

// gridWithColumnFeatures is a DataGrid with resizable, frozen, reorderable or editable columns.
// Frozen or resizable ones make it scroll sideways, its header sticking to the top inside the
// scroll and its frozen columns to its sides; editable ones give each cell keyboard focus
// (WAI-ARIA grid).
func gridWithColumnFeatures(g gridFeatures) Child {
	columns, visible, base, id, wide, rowHeight := g.columns, g.visible, g.base, g.id, g.wide, g.rowHeight
	cellFocus := g.editing
	scope := g.at.scope
	focus := focusLater(scope)
	ui := gridUIOf(scope, base)
	rtl := g.at.direction(g.style["textDirection"]) == "rtl"
	multiple := g.selectionMode == "multiple"
	selectable := g.selectionMode != "none"
	startSide, endSide := "left", "right"
	if rtl {
		startSide, endSide = "right", "left"
	}
	say := func(text string, assertive bool) {
		if app := scope.app; app != nil {
			if assertive {
				app.Announce(text, AnnounceOptions{Politeness: "assertive"})
			} else {
				app.Announce(text)
			}
		}
	}
	// Frozen columns show first and last, each group in the order columns gives.
	var shown []DataGridColumn
	for _, frozen := range []string{"start", "", "end"} {
		for _, column := range columns {
			if column.Frozen == frozen {
				shown = append(shown, column)
			}
		}
	}
	widthOf := func(column DataGridColumn) float64 { w, _ := num(column.Width); return w }
	// Where each frozen column sticks: its side, how far in from it, and the side a border parts it
	// from the scrolling ones ("" for none).
	type stick struct {
		side  string
		inset float64
		edge  string
	}
	stuck := map[string]stick{}
	inset := 0.0
	for i := 0; i < len(shown) && shown[i].Frozen == "start"; i++ {
		s := stick{side: startSide, inset: inset}
		if i+1 >= len(shown) || shown[i+1].Frozen != "start" {
			s.edge = endSide
		}
		stuck[shown[i].Key] = s
		inset += widthOf(shown[i])
	}
	inset = 0
	for i := len(shown) - 1; i >= 0 && shown[i].Frozen == "end"; i-- {
		s := stick{side: endSide, inset: inset}
		if i-1 < 0 || shown[i-1].Frozen != "end" {
			s.edge = startSide
		}
		stuck[shown[i].Key] = s
		inset += widthOf(shown[i])
	}
	minOf := func(column DataGridColumn) float64 {
		if w, ok := num(column.MinWidth); ok {
			return w
		}
		return gridMinWidth
	}
	contentWidth := 0.0
	for _, column := range shown {
		if w, ok := num(column.Width); ok {
			contentWidth += w
		} else {
			contentWidth += minOf(column)
		}
	}
	sizeOf := func(column DataGridColumn) S {
		if !wide {
			s := S{"width": column.Width, "minWidth": 0}
			if column.Width == nil {
				s["flex"] = 1
			}
			return s
		}
		if _, ok := num(column.Width); ok {
			return S{"width": column.Width, "shrink": 0, "minWidth": 0}
		}
		s := S{"width": column.Width, "minWidth": minOf(column)}
		if column.Width == nil {
			s["flex"] = 1
		}
		return s
	}
	// A frozen cell is opaque: the cells scrolling under it do not show through, nor what they
	// raise (zIndex: a resize handle, an edit's error) over their neighbours; zIndex 0 for none.
	pinned := func(column DataGridColumn, background string, zIndex int) S {
		at, ok := stuck[column.Key]
		if !ok {
			return nil
		}
		s := S{"position": "sticky", at.side: at.inset, "background": background}
		if at.edge != "" {
			s["borderWidth"], s["borderColor"] = S{at.edge: 1}, T.Border
		}
		if zIndex != 0 {
			s["zIndex"] = zIndex
		}
		return s
	}
	headID := func(key string) string { return base + "-head-" + key }
	keyText := func(entry gridEntry) string { return gridText(entry.key) }
	rowID := func(entry gridEntry) string { return base + "-row-" + keyText(entry) }
	cellID := func(entry gridEntry, column DataGridColumn) string {
		return base + "-cell-" + keyText(entry) + "-" + column.Key
	}
	editorID := base + "-editor"
	headerHeight := 0.0
	if wide {
		headerHeight = gridHeaderHeight
	}
	bodyHeight := math.Max(rowHeight, g.height-gridHeaderHeight)
	listHeight := bodyHeight + headerHeight
	page := max(1, int(math.Floor(bodyHeight/rowHeight)))
	// scrolled is the offset the list shows: offset, within how far its rows scroll.
	scrolled := math.Min(g.offset, math.Max(0, headerHeight+float64(len(visible))*rowHeight-listHeight))
	onScroll, _ := g.onScroll.(func(float64, float64, ScrollInfo))
	reveal := func(index int) float64 {
		return revealFixedItem(len(visible), index, rowHeight, listHeight, g.offset, headerHeight, onScroll)
	}

	headerFocus := func(column DataGridColumn) bool {
		return cellFocus || column.Sortable || column.Reorderable || column.Resizable
	}
	// focusHeader focuses the first header from index on, step by step, that takes focus.
	focusHeader := func(index, step int) {
		for at := index; at >= 0 && at < len(shown); at += step {
			if headerFocus(shown[at]) {
				focus(headID(shown[at].Key))
				return
			}
		}
	}
	focusRow := func(index int) {
		reveal(index)
		focus(rowID(visible[index]))
	}
	// focusCell focuses column at's cell in row index (the nearest row there is), scrolling it
	// into view. It returns the offset that shows it (offset without one).
	focusCell := func(index, at int) float64 {
		if at < 0 || at >= len(shown) || len(visible) == 0 {
			return g.offset
		}
		row := max(0, min(len(visible)-1, index))
		shows := reveal(row)
		focus(cellID(visible[row], shown[at]))
		return shows
	}

	resize := func(column DataGridColumn, width float64) float64 {
		maxW := math.Inf(1)
		if w, ok := num(column.MaxWidth); ok {
			maxW = w
		}
		next := math.Round(math.Min(maxW, math.Max(minOf(column), width)))
		if next != widthOf(column) && g.onResize != nil {
			g.onResize(column.Key, next)
		}
		return next
	}
	sayWidth := func(column DataGridColumn, width float64) {
		say(columnName(column)+" column, "+formatNumber(width)+" pixels wide", false)
	}
	// fit is the width that shows the column's widest text whole, as its cells lay it out (at the
	// system's text size): its header's, or a value of the rows in view (as a browser's grid fits a
	// column).
	fit := func(column DataGridColumn) float64 {
		scale := Viewport().FontScale
		advance := func(text string, size, weight float64) float64 {
			return measureNative(fontSpec{size: size * scale, weight: weight, family: FontFamily}, text, plainTextStyle)[0]
		}
		widest := 0.0
		if s, ok := jsString(column.Header); ok {
			widest = advance(s, 12, 600)
		}
		if column.Sortable {
			widest += 5 + advance("↓", 11, 400)
		}
		first, last := int(math.Floor(scrolled/rowHeight)), min(len(visible), int(math.Ceil((scrolled+listHeight-headerHeight)/rowHeight)))
		seen := map[string]bool{}
		for index := first; index < last; index++ {
			value := gridValue(column, visible[index].row, visible[index].sourceIndex)
			if value == nil {
				continue
			}
			text := gridText(value)
			if seen[text] {
				continue
			}
			seen[text] = true
			widest = math.Max(widest, advance(text, 13, 400))
		}
		return math.Ceil(widest) + 20
	}
	indexOf := func(key string) int {
		for i, column := range shown {
			if column.Key == key {
				return i
			}
		}
		return -1
	}
	moveColumn := func(column DataGridColumn, to int) {
		from := indexOf(column.Key)
		if to < 0 || to >= len(shown) || to == from || shown[to].Frozen != column.Frozen {
			return
		}
		order := make([]string, 0, len(shown))
		for _, other := range shown {
			if other.Key != column.Key {
				order = append(order, other.Key)
			}
		}
		order = append(order[:to], append([]string{column.Key}, order[to:]...)...)
		if g.onReorder != nil {
			g.onReorder(order)
		}
		say(columnName(column)+" column moved to position "+strconv.Itoa(to+1)+" of "+strconv.Itoa(len(order)), false)
	}

	resizeHandle := func(column DataGridColumn) *VNode {
		// Centred on the column's end edge, over the next column's header too (raised over it), so
		// a press either side of the edge resizes rather than takes the header.
		style := S{"position": "absolute", "top": 0, endSide: -gridResizeHit / 2, "width": gridResizeHit, "height": "100%", "zIndex": 1, "radius": 0,
			"cursor": "col-resize", "background": "#00000000", "hover": S{"background": T.Border}}
		return Pressable(Props{"key": "resize", "id": base + "-resize-" + column.Key, "focusable": false, "draggable": true, "aria-hidden": true,
			"onDragStart": func(e DragPosition) {
				w := widthOf(column)
				ui.resize = &struct {
					column         string
					width, x, last float64
				}{column.Key, w, e.X, w}
			},
			"onDragMove": func(e DragMoveEvent) {
				if held := ui.resize; held != nil && held.column == column.Key {
					moved := e.X - held.x
					if rtl {
						moved = held.x - e.X
					}
					held.last = resize(column, held.width+moved)
				}
			},
			// Escape puts it back as it was.
			"onDragEnd": func(e DragEndEvent) {
				held := ui.resize
				if held == nil || held.column != column.Key {
					return
				}
				ui.resize = nil
				if e.Cancelled {
					sayWidth(column, resize(column, held.width))
				} else {
					sayWidth(column, held.last)
				}
			},
			"onDoubleClick": func(PointerEvent) { sayWidth(column, resize(column, fit(column))) },
			"style":         style})
	}

	headerKey := func(column DataGridColumn, at int, pressed string) {
		key := mirroredKey(pressed, rtl)
		switch key {
		case "ArrowLeft":
			focusHeader(at-1, -1)
		case "ArrowRight":
			focusHeader(at+1, 1)
		case "Home":
			focusHeader(0, 1)
		case "End":
			focusHeader(len(shown)-1, -1)
		case "ArrowDown":
			if len(visible) == 0 {
				return
			}
			if cellFocus {
				focusCell(0, at)
			} else {
				focusRow(0)
			}
		case "ShiftArrowLeft", "ShiftArrowRight":
			if column.Reorderable {
				step := -1
				if key == "ShiftArrowRight" {
					step = 1
				}
				moveColumn(column, at+step)
			}
		case "WordLeft", "WordRight":
			if column.Resizable {
				step := -gridResizeStep
				if key == "WordRight" {
					step = gridResizeStep
				}
				sayWidth(column, resize(column, widthOf(column)+float64(step)))
			}
		}
	}

	dragFrom := -1
	if ui.drag != nil {
		dragFrom = indexOf(ui.drag.column)
	}
	headers := make([]Child, len(shown))
	for at, column := range shown {
		active := g.sort != nil && g.sort.Column == column.Key
		// The header cell lays its label out in a row, so the column's horizontal alignment is
		// justify here.
		justify := "start"
		if column.Align == "center" || column.Align == "end" {
			justify = column.Align
		}
		// A header dragged over this one goes to its place: a bar on the side it lands.
		var marker S
		if dragFrom >= 0 && dragFrom != at && ui.drag.over == headID(column.Key) && shown[dragFrom].Frozen == column.Frozen {
			side := "right"
			if (at > dragFrom) == rtl {
				side = "left"
			}
			marker = S{"borderWidth": S{side: 2}, "borderColor": T.Primary}
		}
		control := S{"role": "columnheader", "label": columnName(column)}
		var label Child = column.Header
		if _, ok := jsString(label); ok {
			label = Text(Props{"size": 12, "weight": 600, "color": T.MutedForeground, "children": label})
		}
		var arrow Child
		if active {
			control["sortDirection"] = "descending"
			glyph := "↓"
			if g.sort.Direction == "asc" {
				control["sortDirection"], glyph = "ascending", "↑"
			}
			arrow = Text(Props{"size": 11, "color": T.MutedForeground, "children": glyph})
		}
		var handle Child
		if column.Resizable {
			handle = resizeHandle(column)
		}
		style := merge(sizeOf(column), S{"height": "100%", "padding": S{"left": 10, "right": 10}, "direction": "row", "align": "center", "justify": justify, "gap": 5},
			pinned(column, T.Card, 2), marker)
		hp := Props{"key": column.Key, "id": headID(column.Key), "control": control, "children": []Child{label, arrow, handle}}
		if cellFocus {
			hp["aria"] = S{"colIndex": at + 1}
		}
		if g.reordering {
			hp["dropTarget"] = true
		}
		if !headerFocus(column) {
			hp["style"] = style
			headers[at] = View(hp)
			continue
		}
		// The headers that take focus are one Tab stop, the arrows moving between them.
		hp["rovingGroup"] = true
		if column.Sortable {
			hp["onClick"] = func() {
				if g.onSortChange == nil {
					return
				}
				switch {
				case !active:
					g.onSortChange(&DataGridSort{Column: column.Key, Direction: "asc"})
				case g.sort.Direction == "asc":
					g.onSortChange(&DataGridSort{Column: column.Key, Direction: "desc"})
				default:
					g.onSortChange(nil)
				}
			}
		}
		if column.Reorderable {
			hp["draggable"] = true
			hp["onDragMove"] = func(e DragMoveEvent) {
				over := ""
				if e.Over != nil {
					over = *e.Over
				}
				if ui.drag != nil && ui.drag.column == column.Key && ui.drag.over == over {
					return
				}
				ui.drag = &struct{ column, over string }{column.Key, over}
				scope.requestRender()
			}
			hp["onDragEnd"] = func(e DragEndEvent) {
				ui.drag = nil
				scope.requestRender()
				if e.Cancelled || e.Target == nil {
					return
				}
				for to, other := range shown {
					if headID(other.Key) == *e.Target {
						moveColumn(column, to)
					}
				}
			}
		}
		hp["onKeyDown"] = func(key string) { headerKey(column, at, key) }
		background := "#00000000"
		if _, ok := stuck[column.Key]; ok {
			background = T.Card
		}
		hp["style"] = merge(style, S{"radius": 0, "background": background, "hover": S{"background": T.Muted}})
		headers[at] = Pressable(hp)
	}
	headerStyle := S{"width": "100%", "height": gridHeaderHeight, "shrink": 0, "borderWidth": S{"bottom": 1}, "borderColor": T.Border, "background": "#00000000"}
	if wide {
		// Raised over the rows scrolling under it, and what they raise.
		headerStyle["background"], headerStyle["zIndex"] = T.Card, 3
	}
	hrp := Props{"control": S{"role": "row"}, "style": headerStyle, "children": headers}
	if cellFocus {
		hrp["aria"] = S{"rowIndex": 1}
	}
	header := Row(idProps(id, "-header", hrp))

	editable := func(column DataGridColumn, entry gridEntry) bool {
		switch e := column.Editable.(type) {
		case bool:
			return e
		case func(row any, index int) bool:
			return e(entry.row, entry.sourceIndex)
		}
		return false
	}
	editOf := func(entry gridEntry, column DataGridColumn) *gridEdit {
		if edit := ui.edit; edit != nil && edit.token == gridToken(entry.key) && edit.column == column.Key {
			return edit
		}
		return nil
	}
	startEdit := func(entry gridEntry, index int, column DataGridColumn, at int, typed *string) {
		var value any
		switch {
		case typed != nil:
			value = *typed
		case column.EditValue != nil:
			value = column.EditValue(entry.row, entry.sourceIndex)
		default:
			value = gridValue(column, entry.row, entry.sourceIndex)
		}
		ui.edit = &gridEdit{token: gridToken(entry.key), column: column.Key, row: index, at: at, order: visible, value: value}
		focus(editorID)
	}
	// commit commits the cell's open edit, if Validate takes it, then moves focus ("blur": leaves
	// it where it went).
	commit := func(entry gridEntry, index int, column DataGridColumn, at int, move string) {
		if edit := editOf(entry, column); edit != nil {
			if column.Validate != nil {
				if err := column.Validate(edit.value, entry.row, entry.sourceIndex); err != "" {
					// Focus went elsewhere: the edit ends rather than stay open in a field without it.
					if move == "blur" {
						ui.edit = nil
						scope.requestRender()
						say(err+". Edit cancelled", true)
						return
					}
					if err != edit.err {
						say(err, true)
					}
					edit.err = err
					focus(editorID)
					return
				}
			}
			ui.edit = nil
			scope.requestRender()
			if g.onCommit != nil {
				g.onCommit(DataGridCommit{Row: entry.row, Index: entry.sourceIndex, Key: entry.key, Column: column.Key, Value: edit.value})
			}
			text := ""
			if edit.value != nil {
				text = gridText(edit.value)
			}
			say(columnName(column)+" changed to "+text, false)
		}
		last := len(shown) - 1
		switch move {
		case "down":
			focusCell(index+1, at)
		case "up":
			focusCell(index-1, at)
		case "next":
			switch {
			case at < last:
				focusCell(index, at+1)
			case index+1 < len(visible):
				focusCell(index+1, 0)
			default:
				focusCell(index+1, at)
			}
		case "previous":
			switch {
			case at > 0:
				focusCell(index, at-1)
			case index > 0:
				focusCell(index-1, last)
			default:
				focusCell(index-1, at)
			}
		case "stay", "":
			focusCell(index, at)
		}
	}
	cancel := func(entry gridEntry, index int, column DataGridColumn, at int) {
		if editOf(entry, column) != nil {
			ui.edit = nil
			scope.requestRender()
			say("Edit cancelled", false)
		}
		focusCell(index, at)
	}
	editor := func(entry gridEntry, index int, column DataGridColumn, at int, edit *gridEdit) Child {
		label := columnName(column) + ", row " + strconv.Itoa(entry.sourceIndex+1)
		onChange := func(value any) {
			if ui.edit != edit {
				return
			}
			edit.value, edit.err = value, ""
			scope.requestRender()
		}
		done := func(move string) { commit(entry, index, column, at, move) }
		stop := func() { cancel(entry, index, column, at) }
		if column.Editor != nil {
			return column.Editor(DataGridEditor{Row: entry.row, Index: entry.sourceIndex, Column: column.Key, Value: edit.value, Error: edit.err,
				ID: editorID, Label: label, OnChange: onChange, Commit: done, Cancel: stop})
		}
		value := ""
		if edit.value != nil {
			value = gridText(edit.value)
		}
		style := S{"width": "100%", "minWidth": 0, "height": math.Min(32, rowHeight-4), "padding": S{"left": 6, "right": 6}, "fontSize": 13}
		ip := Props{"id": editorID, "value": value, "aria-label": label,
			"onChange": func(value string) { onChange(value) },
			"onEscape": stop,
			// Focus went elsewhere (a press on another cell): the edit commits there.
			"onBlur": func() { commit(entry, index, column, at, "blur") },
			"onKeyDown": func(key string) {
				if move, ok := gridEditKeys[key]; ok {
					done(move)
				}
			}}
		if edit.err == "" {
			ip["style"] = style
			return []Child{Input(ip), nil}
		}
		ip["aria-invalid"], ip["aria-description"] = true, edit.err
		style["borderColor"] = T.Destructive
		ip["style"] = style
		// The error shows under the cell, over the row below, or over the row above when no row
		// below is in view; the field already gives it to screen readers.
		bubble := S{"position": "absolute", startSide: 0, "zIndex": 1, "padding": S{"left": 6, "right": 6, "top": 3, "bottom": 3}, "radius": 4,
			"background": T.Destructive}
		if headerHeight+float64(index+2)*rowHeight-scrolled <= listHeight {
			bubble["top"] = rowHeight - 2
		} else {
			bubble["bottom"] = rowHeight - 2
		}
		return []Child{Input(ip), View(Props{"id": editorID + "-error", "aria-hidden": true, "style": bubble,
			"children": Text(Props{"size": 12, "color": T.DestructiveForeground, "children": edit.err})})}
	}
	cellKey := func(entry gridEntry, index int, column DataGridColumn, at int, pressed string) {
		// Shift with a moving key moves to the row as the key alone does, and selects from the
		// anchor to it.
		extend := func(to int) {
			row := max(0, min(len(visible)-1, to))
			focusCell(row, at)
			if multiple {
				g.selectWith(visible[row], "extend")
			}
		}
		switch mirroredKey(pressed, rtl) {
		case "ArrowLeft":
			focusCell(index, at-1)
		case "ArrowRight":
			focusCell(index, at+1)
		case "ArrowUp":
			if index == 0 {
				focus(headID(column.Key))
			} else {
				focusCell(index-1, at)
			}
		case "ArrowDown":
			focusCell(index+1, at)
		case "Home":
			focusCell(index, 0)
		case "End":
			focusCell(index, len(shown)-1)
		case "ModHome":
			focusCell(0, 0)
		case "ModEnd":
			focusCell(len(visible)-1, len(shown)-1)
		case "PageUp":
			focusCell(index-page, at)
		case "PageDown":
			focusCell(index+page, at)
		case "ShiftArrowUp":
			extend(index - 1)
		case "ShiftArrowDown":
			extend(index + 1)
		case "ShiftPageUp":
			extend(index - page)
		case "ShiftPageDown":
			extend(index + page)
		case "ShiftHome":
			extend(0)
		case "ShiftEnd":
			extend(len(visible) - 1)
		case "F2":
			if editable(column, entry) {
				startEdit(entry, index, column, at, nil)
			}
		case "ModSpace":
			g.selectWith(entry, "toggle")
		case "SelectAll":
			g.selectWith(entry, "all")
		}
	}

	type gridCellAt struct {
		entry  gridEntry
		index  int
		column DataGridColumn
		at     int
	}
	cells := map[string]gridCellAt{}
	bodyCell := func(entry gridEntry, index int, column DataGridColumn, at int, selected, raised bool) Child {
		background := T.Card
		if selected {
			background = T.Muted
		}
		zIndex := 0
		if raised {
			zIndex = 2
		}
		style := merge(sizeOf(column), S{"height": "100%", "padding": S{"left": 10, "right": 10}, "align": orString(column.Align, "start"), "justify": "center"},
			pinned(column, background, zIndex))
		if !cellFocus {
			return View(Props{"key": column.Key, "style": style, "children": gridCell(column, entry)})
		}
		own := cellID(entry, column)
		cells[own] = gridCellAt{entry, index, column, at}
		canEdit := editable(column, entry)
		edit := editOf(entry, column)
		control := S{"role": "gridcell"}
		if selectable {
			control["selected"] = selected
		}
		var content Child
		if edit != nil {
			content = editor(entry, index, column, at, edit)
		} else {
			content = gridCell(column, entry)
		}
		if _, ok := stuck[column.Key]; !ok {
			background = "#00000000"
		}
		aria := S{"colIndex": at + 1}
		if !canEdit {
			aria["readOnly"] = true
		}
		cp := Props{"key": column.Key, "id": own, "control": control, "aria": aria,
			// Enter or Space (a click from the keyboard) edits an editable cell; a press selects the row.
			"onClick": func(e PointerEvent) {
				if canEdit && e.ClickCount == 0 {
					startEdit(entry, index, column, at, nil)
					return
				}
				g.selectWith(entry, clickGesture(e))
				if g.onRowActivate != nil {
					g.onRowActivate(entry.row, entry.sourceIndex)
				}
			},
			"onKeyDown": func(key string) { cellKey(entry, index, column, at, key) },
			"style":     merge(style, S{"radius": 0, "background": background}),
			"children":  content}
		if canEdit {
			cp["onDoubleClick"] = func(PointerEvent) { startEdit(entry, index, column, at, nil) }
		}
		return Pressable(cp)
	}

	firstColumn := shown[0]
	nameOf := func(i int) string {
		v := gridValue(firstColumn, visible[i].row, visible[i].sourceIndex)
		if v == nil {
			return ""
		}
		return fmt.Sprint(v)
	}
	// The row being edited stays mounted out of view, its field keeping the focus and the draft. An
	// edit whose row or column the grid no longer shows ends as Escape ends it, the focus its field
	// had going to the same column's cell in the nearest row left (the column's header without
	// rows). This render shows that row in place: native scrolls to a focused cell only there, and
	// the offset the owner takes from onScroll comes a render later.
	edited, kept, offset := -1, -1, g.offset
	if open := ui.edit; open != nil {
		at := indexOf(open.column)
		if at >= 0 {
			for i, entry := range visible {
				if gridToken(entry.key) == open.token {
					edited = i
					break
				}
			}
		}
		if edited >= 0 {
			kept, open.row, open.at, open.order = edited, edited, at, visible
		} else {
			ui.edit = nil
			say("Edit cancelled", false)
			if at < 0 {
				at = min(open.at, len(shown)-1)
			}
			// Nearest among the rows shown with it (itself when its column went), the one after it first.
			shownAt := make(map[string]int, len(visible))
			for i, entry := range visible {
				shownAt[gridToken(entry.key)] = i
			}
			for distance := 0; kept < 0 && distance < len(open.order); distance++ {
				for _, from := range []int{open.row + distance, open.row - distance} {
					if from < 0 || from >= len(open.order) {
						continue
					}
					if i, ok := shownAt[gridToken(open.order[from].key)]; ok {
						kept = i
						break
					}
				}
			}
			if kept >= 0 {
				offset = focusCell(kept, at)
			} else {
				focus(headID(shown[at].Key))
			}
		}
	}
	rowsList := func(listViewport float64) Child {
		lp := Props{"count": len(visible), "itemHeight": rowHeight, "height": listViewport, "offset": offset, "overscan": g.overscan,
			"keyForItem": func(i int) any { return visible[i].key }, "onScroll": g.onScroll,
			"renderItem": func(index int) Child {
				entry := visible[index]
				selected := g.selectedTokens[gridToken(entry.key)]
				rowBackground := "#00000000"
				if selected {
					rowBackground = T.Muted
				}
				rowStyle := S{"width": "100%", "height": rowHeight, "shrink": 0, "direction": "row", "radius": 0, "background": rowBackground,
					"hover": S{"background": T.Muted}, "borderWidth": S{"bottom": 1}, "borderColor": T.Border}
				label := "Row " + strconv.Itoa(entry.sourceIndex+1)
				// An edit's error, shown over the rows around it, stays under the frozen cells beside it.
				raised := index == edited && ui.edit != nil && ui.edit.err != ""
				children := make([]Child, len(shown))
				for at, column := range shown {
					children[at] = bodyCell(entry, index, column, at, selected, raised)
				}
				if cellFocus {
					control := S{"role": "row", "label": label}
					if selectable {
						control["selected"] = selected
					}
					return View(Props{"id": rowID(entry), "control": control, "aria": S{"rowIndex": index + 2}, "style": rowStyle, "children": children})
				}
				control := S{"role": "row", "label": label}
				if selectable {
					control = S{"role": "option", "label": label, "selected": selected}
				}
				rp := Props{"id": rowID(entry), "control": control, "style": rowStyle, "children": children,
					"onClick": func(e PointerEvent) {
						g.selectWith(entry, clickGesture(e))
						if g.onRowActivate != nil {
							g.onRowActivate(entry.row, entry.sourceIndex)
						}
					}}
				if selectable {
					rp["rovingGroup"] = true
				}
				if multiple {
					rp["onKeyDown"] = func(key string) {
						if gesture := keyGesture(key); gesture != "" {
							g.selectWith(entry, gesture)
						}
					}
				}
				return Pressable(rp)
			}}
		if wide {
			lp["header"], lp["headerHeight"], lp["contentWidth"] = header, gridHeaderHeight, contentWidth
		}
		if kept >= 0 {
			lp["keepMounted"] = kept
		}
		if cellFocus {
			// Typing on an editable cell starts its edit with the text; elsewhere it goes to the next
			// row whose first column the text names, in the same column.
			lp["onTypeAhead"] = func(e TypeAheadEvent) {
				// Typed quickly the string runs on from the last one: what this key typed is what it added.
				before := ui.typed
				ui.typed = e.Query
				cell, ok := cells[e.Target]
				if !ok {
					return
				}
				if editable(cell.column, cell.entry) {
					text := e.Query
					if before != "" && len(text) > len(before) && strings.HasPrefix(text, before) {
						text = text[len(before):]
					}
					if edit := editOf(cell.entry, cell.column); edit != nil {
						value := ""
						if edit.value != nil {
							value = gridText(edit.value)
						}
						edit.value, edit.err = value+text, ""
						scope.requestRender()
					} else {
						startEdit(cell.entry, cell.index, cell.column, cell.at, &text)
					}
					return
				}
				if next := TypeAheadMatch(e.Query, len(visible), nameOf, cell.index); next >= 0 {
					reveal(next)
					focus(cellID(visible[next], cell.column))
				}
			}
		} else {
			lp["typeAheadLabel"] = nameOf
			lp["itemFocusId"] = func(i int) string { return rowID(visible[i]) }
		}
		return VirtualList(idProps(id, "-body", lp))
	}
	empty := func() Child {
		content := g.empty
		if _, ok := jsString(content); ok {
			content = Text(Props{"size": 13, "color": T.MutedForeground, "children": content})
		}
		return View(idProps(id, "-empty", Props{"style": S{"height": bodyHeight, "align": "center", "justify": "center"}, "children": content}))
	}
	control := S{"role": "grid", "orientation": "vertical", "label": "Data grid"}
	if multiple {
		control["multiselectable"] = true
	}
	p := g.p
	p["control"] = control
	if cellFocus {
		aria, _ := asMap(p["aria"])
		p["aria"] = merge(aria, S{"rowCount": len(visible) + 1, "colCount": len(shown)})
	}
	p["style"] = merge(S{"width": "100%", "height": g.height, "borderWidth": 1, "borderColor": T.Border, "radius": RadiusMd, "background": T.Card}, g.style)
	// Without rows a grid that scrolls sideways keeps its header in a list of none, which clips it
	// and scrolls it as its rows would.
	switch {
	case len(visible) > 0 && wide:
		p["children"] = []Child{rowsList(listHeight)}
	case len(visible) > 0:
		p["children"] = []Child{header, rowsList(listHeight)}
	case wide:
		p["children"] = []Child{rowsList(gridHeaderHeight), empty()}
	default:
		p["children"] = []Child{header, empty()}
	}
	return Column(p)
}
