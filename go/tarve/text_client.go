package tarve

// TextClient makes a View, Row, Column or Scroll an editor the app draws (Props "textClient", as
// TypeScript's textClient): it takes keyboard focus, and typing, the IME's composition, editing
// keys and the clipboard reach it as onTextInput, onComposition and onTextCommand instead of
// editing a value. Caret is its caret's box in the node, where the IME puts its candidate window;
// Tab takes Tab and Shift+Tab as insertTab and insertBacktab (Ctrl+Tab still moves focus);
// Multiline, Value (with ValueOffset and DocumentLength when it is part of a document: for a
// large one, the lines around the caret), Selection (document offsets) and Lines (the layouts its
// lines are drawn from) are what assistive technology reads; ReadOnly takes moves, selection and
// copy only. Keys "raw" gives it its keys as they come (onTextKey, presses and releases) instead
// of commands (a terminal): Tarve keeps the IME, open menus, Ctrl+Tab and Ctrl+Shift+Tab (focus
// moves on), the Menu key, the app's hotkeys and menu accelerators, and the system's keys.
type TextClient struct {
	Caret          *TextRect
	Tab            bool
	Multiline      bool
	ReadOnly       bool
	Value          *string
	ValueOffset    int
	DocumentLength *int
	Selection      *TextClientSelection
	Lines          []TextClientLine
	Keys           string
}

// TextClientLine is a line of a text client's Value (split at \n) as it shows: the layout it is
// drawn from, placed at X, Y in the client (a nil Layout for a line that does not show).
// Assistive technology finds each character there (a magnifier follows the caret).
type TextClientLine struct {
	Layout *TextLayout
	X, Y   float64
}

// TextClientSelection is a selection in a text client's document, UTF-16 offsets: where it
// started (Anchor) and where its caret is (Focus).
type TextClientSelection struct{ Anchor, Focus int }

// TextRange is a range of a text client's document, UTF-16 offsets.
type TextRange struct{ Start, End int }

// TextInputEvent is text typed into a text client, or committed by the IME: it replaces Range
// when it has one, else the open composition (which ends), else the selection. Desktop input
// methods send no Range; a mobile keyboard's corrections will.
type TextInputEvent struct {
	Text  string
	Range *TextRange
}

// CompositionCursor is the IME's caret or selection in its composition, UTF-16 offsets.
type CompositionCursor struct{ Start, End int }

// CompositionEvent is the IME's composition in a text client, shown where the caret is: Text
// empty once it ended (cancelled, or committed by the onTextInput that follows); Cursor nil when
// it shows none; Range, when it has one, the text it composes over in place of the selection.
type CompositionEvent struct {
	Text   string
	Cursor *CompositionCursor
	Range  *TextRange
}

// TextCommandEvent is an editing command for a text client, from a key (with the platform's
// bindings), the edit menu or assistive technology: Command is one of moveLeft, moveRight, moveUp,
// moveDown, moveWordLeft, moveWordRight, moveLineStart, moveLineEnd, moveDocumentStart,
// moveDocumentEnd, movePageUp, movePageDown, deleteBackward, deleteForward, deleteWordBackward,
// deleteWordForward, deleteToLineStart, deleteToLineEnd, insertParagraph, insertLineBreak,
// insertTab, insertBacktab, submit, selectAll, undo, redo, copy, cut, paste, setSelection. Extend:
// Shift held, the selection's end moves. Text: what paste pastes (the clipboard's text, line
// breaks as \n). Selection: where setSelection puts the selection (document offsets).
type TextCommandEvent struct {
	Command   string
	Extend    bool
	Text      string
	Selection *TextClientSelection
}

// TextKeyEvent is a key going down or up (Phase "down", "up") in a text client taking raw keys,
// named as the app's "keyboard" events name it (DOM key and code). Text: what a key going down
// types (none with Ctrl or Meta held, or for a key that types no character).
type TextKeyEvent struct {
	Phase, Key, Code, Text                     string
	Repeat, CtrlKey, AltKey, ShiftKey, MetaKey bool
}

// textClientValue is a "textClient" prop as the node carries it.
func textClientValue(v any) any {
	var client TextClient
	switch c := v.(type) {
	case TextClient:
		client = c
	case *TextClient:
		client = *c
	default:
		return v
	}
	out := S{}
	if client.Caret != nil {
		out["caret"] = S{"x": client.Caret.X, "y": client.Caret.Y, "width": client.Caret.Width, "height": client.Caret.Height}
	}
	if client.Tab {
		out["tab"] = true
	}
	if client.Multiline {
		out["multiline"] = true
	}
	if client.ReadOnly {
		out["readOnly"] = true
	}
	if client.Value != nil {
		out["value"] = *client.Value
	}
	if client.ValueOffset != 0 {
		out["valueOffset"] = client.ValueOffset
	}
	if client.DocumentLength != nil {
		out["documentLength"] = *client.DocumentLength
	}
	if client.Selection != nil {
		out["selection"] = S{"anchor": client.Selection.Anchor, "focus": client.Selection.Focus}
	}
	if client.Lines != nil {
		lines := make([]any, len(client.Lines))
		for i, line := range client.Lines {
			if line.Layout != nil {
				lines[i] = S{"layout": textLayoutHandle(line.Layout), "x": line.X, "y": line.Y}
			}
		}
		out["lines"] = lines
	}
	if client.Keys != "" {
		out["keys"] = client.Keys
	}
	return out
}

// textRange reads an event's range ([start, end]), nil without one.
func textRange(v any) *TextRange {
	if r, ok := v.([]any); ok && len(r) == 2 {
		return &TextRange{Start: int(fnum(r[0])), End: int(fnum(r[1]))}
	}
	return nil
}

// textClientEvent dispatches a text client's event (textInput, composition, textCommand, textKey) to its handler.
func textClientEvent(kind string, ev map[string]any, h func(string) any, run func(string, func())) {
	str := func(k string) string { s, _ := ev[k].(string); return s }
	switch kind {
	case "textInput":
		if f, ok := h("onTextInput").(func(TextInputEvent)); ok {
			e := TextInputEvent{Text: str("text"), Range: textRange(ev["range"])}
			run(kind, func() { f(e) })
		}
	case "composition":
		if f, ok := h("onComposition").(func(CompositionEvent)); ok {
			e := CompositionEvent{Text: str("text"), Range: textRange(ev["range"])}
			if cursor, ok := ev["cursor"].([]any); ok && len(cursor) == 2 {
				e.Cursor = &CompositionCursor{Start: int(fnum(cursor[0])), End: int(fnum(cursor[1]))}
			}
			run(kind, func() { f(e) })
		}
	case "textCommand":
		if f, ok := h("onTextCommand").(func(TextCommandEvent)); ok {
			e := TextCommandEvent{Command: str("command"), Extend: ev["extend"] == true, Text: str("text")}
			if _, ok := ev["anchor"].(float64); ok {
				e.Selection = &TextClientSelection{Anchor: int(fnum(ev["anchor"])), Focus: int(fnum(ev["focus"]))}
			}
			run(kind, func() { f(e) })
		}
	case "textKey":
		if f, ok := h("onTextKey").(func(TextKeyEvent)); ok {
			e := TextKeyEvent{Phase: str("phase"), Key: str("key"), Code: str("code"), Text: str("text"), Repeat: ev["repeat"] == true,
				CtrlKey: ev["ctrlKey"] == true, AltKey: ev["altKey"] == true, ShiftKey: ev["shiftKey"] == true, MetaKey: ev["metaKey"] == true}
			run(kind, func() { f(e) })
		}
	}
}
