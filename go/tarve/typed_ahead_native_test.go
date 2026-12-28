package tarve

import (
	"context"
	"encoding/json"
	"os"
	"os/exec"
	"strings"
	"testing"
	"time"
)

// Controlled fields through the real native library (CPU renderer, hidden window), in a process of
// their own (one native app per process): what the user types while the app is still answering an
// earlier change stays, in order, with its selection; the app's own values win. "While the app
// answers" is typing from inside its OnChange, before the render that answers it.
func TestTypedAheadNative(t *testing.T) {
	if os.Getenv("TARVE_TYPED_AHEAD_APP") == "1" {
		typedAheadApp()
		return
	}
	if _, err := LibraryPath(); err != nil {
		t.Skip("needs the built native library:", err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, os.Args[0], "-test.run=^TestTypedAheadNative$")
	cmd.Env = append(os.Environ(), "TARVE_TYPED_AHEAD_APP=1")
	out, err := cmd.CombinedOutput()
	var result map[string]any
	for _, line := range strings.Split(string(out), "\n") {
		if rest, ok := strings.CutPrefix(strings.TrimSpace(line), "RESULT "); ok {
			if err := json.Unmarshal([]byte(rest), &result); err != nil {
				t.Fatal(err)
			}
		}
	}
	if result == nil {
		t.Fatalf("no result (%v):\n%s", err, out)
	}
	want := map[string]string{
		"upper":  `{"heard":["a","ab","abc"],"text":"ABC"}`,
		"plain":  `{"heard":["a","ab","abc"],"text":"abc"}`,
		"select": `{"heard":["a","ab"],"selection":{"direction":"backward","end":2,"start":1},"text":"AB"}`,
		"ime":    `{"heard":["a","Ak"],"text":"AK"}`,
		"paste":  `{"heard":["a","abc","abcd"],"text":"ABCD"}`,
		"undo":   `{"heard":["a","ab",""],"text":""}`,
		"limit":  `{"heard":["a","ab","abc","abcd"],"text":"abc"}`,
		"chat":   `""`,
		"reset":  `""`,
		"whole":  `{"heard":["a","ab","abc"],"text":"ABC"}`,
	}
	for name, expected := range want {
		got, _ := json.Marshal(result[name])
		if string(got) != expected {
			t.Errorf("%s: got %s, want %s", name, got, expected)
		}
	}
}

// typedAheadApp runs the app TestTypedAheadNative reads, and prints what it found.
func typedAheadApp() {
	values := map[string]string{}
	heard := map[string][]string{}
	// What the user does while the app answers a value of a field.
	ahead := map[string]map[string]func(){}
	field := func(id string, transform func(string) string, more Props) Props {
		p := Props{"id": id, "value": values[id], "onChange": func(next string) {
			heard[id] = append(heard[id], next)
			values[id] = transform(next)
			if do := ahead[id][next]; do != nil {
				do()
			}
		}}
		for k, v := range more {
			p[k] = v
		}
		return p
	}
	same := func(value string) string { return value }
	badge := func() Child {
		if len(values["whole"])%2 == 1 {
			return Text(Props{"id": "badge"}, "odd")
		}
		return View(Props{"id": "badge"})
	}
	view := func() Child {
		return Window(Props{"title": "typed ahead", "width": 420, "height": 640}, Column(Props{},
			Input(field("upper", strings.ToUpper, nil)),
			TextArea(field("plain", same, Props{"placeholder": strings.Repeat("·", len(values["plain"]))})),
			Input(field("select", strings.ToUpper, nil)),
			Input(field("ime", strings.ToUpper, nil)),
			Input(field("paste", strings.ToUpper, nil)),
			Input(field("undo", strings.ToUpper, nil)),
			Input(field("limit", func(value string) string { return value[:min(len(value), 3)] }, nil)),
			Input(field("chat", same, Props{"onSubmit": func() { values["chat"] = "" }})),
			Button(Props{"id": "reset", "onClick": func() { values["upper"] = "" }}, Text(Props{}, "Reset")),
			badge(),
			Input(field("whole", strings.ToUpper, nil)),
		))
	}
	app, err := CreateApp(view, Options{Debug: true, Headless: true, Renderer: "cpu"})
	if err != nil {
		panic(err)
	}
	typeText := func(text string) { app.Debug(S{"type": "input", "action": "text", "text": text}) }
	key := func(text string) { app.Debug(S{"type": "input", "action": "key", "text": text}) }
	ime := func(action, text string) { app.Debug(S{"type": "input", "action": action, "text": text}) }
	// The node's text and the snapshot once native took everything sent so far.
	inspect := func() map[string]any {
		snapshot, err := app.Inspect()
		if err != nil {
			panic(err)
		}
		return snapshot
	}
	node := func(snapshot map[string]any, id string) map[string]any {
		nodes, _ := snapshot["nodes"].([]any)
		for _, n := range nodes {
			if m, _ := n.(map[string]any); m["id"] == id {
				return m
			}
		}
		return nil
	}
	text := func(id string) any { return node(inspect(), id)["text"] }
	onApp := func(read func() any) any {
		done := make(chan any, 1)
		app.Post(func() { done <- read() })
		return <-done
	}
	// Waits until the app heard count changes of id, at most 3 s (a lost edit never comes).
	heardFrom := func(id string, count int) []string {
		deadline := time.Now().Add(3 * time.Second)
		for onApp(func() any { return len(heard[id]) }).(int) < count && time.Now().Before(deadline) {
			time.Sleep(20 * time.Millisecond)
		}
		inspect()
		return onApp(func() any { return append([]string{}, heard[id]...) }).([]string)
	}
	// The node's text once it shows expected, at most 3 s.
	settled := func(id, expected string) any {
		deadline := time.Now().Add(3 * time.Second)
		shown := text(id)
		for shown != expected && time.Now().Before(deadline) {
			time.Sleep(20 * time.Millisecond)
			shown = text(id)
		}
		return shown
	}
	focus := func(id string) {
		app.Focus(id)
		for inspect()["focused"] != id {
			time.Sleep(10 * time.Millisecond)
		}
	}
	setAhead := func(id string, steps map[string]func()) {
		onApp(func() any { ahead[id] = steps; return nil })
	}
	result := map[string]any{}
	go func() {
		<-app.Ready()
		// Upper-cased by the app: "b" is typed while it answers "a", "c" while it answers "ab".
		setAhead("upper", map[string]func(){"a": func() { typeText("b") }, "ab": func() { typeText("c") }})
		focus("upper")
		typeText("a")
		result["upper"] = map[string]any{"heard": heardFrom("upper", 3), "text": text("upper")}

		// Taken as typed, but the placeholder changes with each value: the node goes again with it.
		setAhead("plain", map[string]func(){"a": func() { typeText("b") }, "ab": func() { typeText("c") }})
		focus("plain")
		typeText("a")
		result["plain"] = map[string]any{"heard": heardFrom("plain", 3), "text": text("plain")}

		// "b" typed and the caret moved left with Shift while the app answers "a".
		setAhead("select", map[string]func(){"a": func() { typeText("b"); key("ShiftArrowLeft") }})
		focus("select")
		typeText("a")
		selectHeard := heardFrom("select", 2)
		selection, _ := app.TextField("select").Selection()
		result["select"] = map[string]any{"heard": selectHeard, "text": text("select"),
			"selection": map[string]any{"start": selection.Start, "end": selection.End, "direction": selection.Direction}}

		// A composition begun while the app answers "a" goes on over its answer and commits after it.
		setAhead("ime", map[string]func(){"a": func() { ime("imePreedit", "k") }})
		focus("ime")
		typeText("a")
		heardFrom("ime", 1)
		ime("imeCommit", "k")
		result["ime"] = map[string]any{"heard": heardFrom("ime", 2), "text": text("ime")}

		// A paste (InsertText) while the app answers "a", then "d" typed while it answers that.
		setAhead("paste", map[string]func(){"a": func() { app.TextField("paste").InsertText("bc") }, "abc": func() { typeText("d") }})
		focus("paste")
		typeText("a")
		result["paste"] = map[string]any{"heard": heardFrom("paste", 3), "text": text("paste")}

		// Undo while the app answers what was typed.
		setAhead("undo", map[string]func(){"a": func() { typeText("b") }, "ab": func() { key("Undo") }})
		focus("undo")
		typeText("a")
		result["undo"] = map[string]any{"heard": heardFrom("undo", 3), "text": text("undo")}

		// Cut to three letters by the app, typed ahead past it.
		setAhead("limit", map[string]func(){"a": func() { typeText("b") }, "ab": func() { typeText("c") }, "abc": func() { typeText("d") }})
		focus("limit")
		typeText("a")
		result["limit"] = map[string]any{"heard": heardFrom("limit", 4), "text": text("limit")}

		// The app's own values: cleared on Enter, and reset by a button.
		focus("chat")
		typeText("hi")
		heardFrom("chat", 1)
		key("Enter")
		result["chat"] = settled("chat", "")
		button := node(inspect(), "reset")
		x := fnum(button["x"]) + fnum(button["width"])/2
		y := fnum(button["y"]) + fnum(button["height"])/2
		app.Debug(S{"type": "input", "action": "move", "x": x, "y": y})
		app.Debug(S{"type": "input", "action": "down"})
		app.Debug(S{"type": "input", "action": "up"})
		result["reset"] = settled("upper", "")

		// Each answer also turns the node before the field into another kind: the whole tree goes again.
		setAhead("whole", map[string]func(){"a": func() { typeText("b") }, "ab": func() { typeText("c") }})
		focus("whole")
		typeText("a")
		result["whole"] = map[string]any{"heard": heardFrom("whole", 3), "text": text("whole")}

		line, _ := json.Marshal(result)
		os.Stdout.WriteString("RESULT " + string(line) + "\n")
		app.Post(app.Close)
	}()
	if err := app.Run(); err != nil {
		panic(err)
	}
}
