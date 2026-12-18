package tarve

import (
	"bytes"
	"encoding/base64"
	"fmt"
	"reflect"
	"runtime"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

// nativeAnswers answers the requests a view makes while it renders, as native would.
func nativeAnswers(c map[string]any) string {
	switch c["type"] {
	case "stats":
		return reply(c, map[string]any{"stats": map[string]any{}})
	case "inspect":
		return reply(c, map[string]any{"snapshot": map[string]any{"frames": 1}})
	case "capture":
		return reply(c, map[string]any{"type": "captured"})
	case "motionAdvance":
		return reply(c, map[string]any{"type": "motionAdvanced"})
	case "layout":
		return reply(c, map[string]any{"boxes": map[string]any{"box": map[string]any{"width": 10, "height": 20}}})
	case "canvasRead":
		return reply(c, map[string]any{"type": "canvasPixels", "rgba": base64.StdEncoding.EncodeToString(make([]byte, 4))})
	}
	return ""
}

// eventually waits up to 5 s for cond, checked on the app's goroutine.
func eventually(t *testing.T, a *App, what string, cond func() bool) {
	t.Helper()
	for deadline := time.Now().Add(5 * time.Second); time.Now().Before(deadline); time.Sleep(2 * time.Millisecond) {
		ok := false
		onApp(t, a, func() { ok = cond() })
		if ok {
			return
		}
	}
	t.Fatalf("never: %s", what)
}

// A view that queues an update and then flushes it, asks native for its state or layout, reads a
// canvas or opens a window gets its answer while it renders; the update renders after that render.
func TestAViewCanFlushAndAskNativeWhileItRenders(t *testing.T) {
	calls := map[string]func(a *App) error{
		"Flush": func(a *App) error { a.Flush(); return nil },
		"Stats": func(a *App) error { _, err := a.Stats(false); return err },
		"Inspect": func(a *App) error {
			snapshot, err := a.Inspect()
			if err == nil && snapshot["frames"] != float64(1) {
				err = fmt.Errorf("snapshot %v", snapshot)
			}
			return err
		},
		"Capture":       func(a *App) error { return a.Capture("frame.png") },
		"AdvanceMotion": func(a *App) error { return a.AdvanceMotion(16 * time.Millisecond) },
		"Layout": func(a *App) error {
			boxes, err := a.Layout("box")
			if err == nil && boxes["box"].Height != 20 {
				err = fmt.Errorf("boxes %v", boxes)
			}
			return err
		},
		"ScrollIntoView": func(a *App) error { a.ScrollIntoView("box"); return nil },
		"GetImageData": func(a *App) error {
			data, err := a.Canvas("board").GetContext().GetImageData(0, 0, 1, 1)
			if err == nil && len(data.Data) != 4 {
				err = fmt.Errorf("pixels %v", data.Data)
			}
			return err
		},
		"OpenWindow": func(a *App) error {
			_, err := a.OpenWindow(func() Child { return Window(Props{"title": "second"}) }, OpenWindowOptions{ID: "second"})
			return err
		},
	}
	for name, call := range calls {
		t.Run(name, func(t *testing.T) {
			var app *App
			calling, renders := false, 0
			done := make(chan error, 1)
			a, _ := liveApp(t, func() Child {
				renders++
				if calling {
					calling = false
					app.Update()
					done <- call(app)
				}
				return Window(Props{"title": "t"}, Scroll(Props{"id": "area"}, View(Props{"id": "box"})),
					Canvas(Props{"id": "board", "width": 4, "height": 4}))
			}, Options{Debug: true}, nativeAnswers)
			onApp(t, a, func() { app, calling = a, true; a.Update() })
			if err := receive(t, done, name+" called by the view"); err != nil {
				t.Fatalf("%s in the view: %v", name, err)
			}
			eventually(t, a, "the update the view queued renders", func() bool { return renders >= 3 })
		})
	}
}

// A component's body, its setup's first effect run and an ErrorBoundary's fallback run while the
// view renders: they may flush and ask native too.
func TestComponentsEffectsAndFallbacksCanFlushWhileTheViewRenders(t *testing.T) {
	var app *App
	asked := map[string]bool{}
	results := make(chan string, 3)
	ask := func(where string) {
		if asked[where] {
			return
		}
		asked[where] = true
		app.Update()
		app.Flush()
		_, err := app.Stats(false)
		results <- fmt.Sprint(where, ": ", err)
	}
	widget := NewComponent(func(Props) Component {
		Effect(func() func() { ask("effect"); return nil })
		return func(Props) Child { ask("body"); return Text(nil, "w") }
	})
	broken := func(Props) Child { panic("broken") }
	show := false
	a, _ := liveApp(t, func() Child {
		if !show {
			return Window(Props{"title": "t"})
		}
		return Window(Props{"title": "t"}, E(widget, nil),
			ErrorBoundary(Props{"fallback": func(error, func()) Child { ask("fallback"); return Text(nil, "f") }}, E(broken, nil)))
	}, Options{}, nativeAnswers)
	onApp(t, a, func() { app, show = a, true; a.Update() })
	var got []string
	for range 3 {
		got = append(got, receive(t, results, "a flush and stats from the render"))
	}
	sort.Strings(got)
	if want := []string{"body: <nil>", "effect: <nil>", "fallback: <nil>"}; !reflect.DeepEqual(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
	onApp(t, a, func() {})
}

// A view that reads Stats on every render while another goroutine (a ticker) queues the next update.
func TestStatsInEveryRenderWhileATickerUpdates(t *testing.T) {
	var app *App
	answered, failed := 0, 0
	stop := make(chan struct{})
	tick := make(chan chan struct{})
	a, _ := liveApp(t, func() Child {
		if app != nil {
			ticked := make(chan struct{})
			select {
			case tick <- ticked:
				<-ticked
			case <-stop:
			}
			if _, err := app.Stats(false); err != nil {
				failed++
			} else {
				answered++
			}
		}
		return Window(Props{"title": "t"})
	}, Options{}, nativeAnswers)
	ticker := make(chan struct{})
	go func() {
		defer close(ticker)
		for {
			select {
			case <-stop:
				return
			case ticked := <-tick:
				a.Update()
				close(ticked)
			}
		}
	}()
	onApp(t, a, func() { app = a; a.Update() })
	eventually(t, a, "50 renders read Stats", func() bool { return answered >= 50 })
	close(stop)
	<-ticker
	onApp(t, a, func() {
		if failed > 0 {
			t.Errorf("%d of the renders' Stats failed", failed)
		}
	})
}

// Two apps' renders run at the same time: neither waits for the other's to end.
func TestTwoViewsRenderAtOnce(t *testing.T) {
	inA, inB := make(chan struct{}), make(chan struct{})
	meet := func(mine, theirs chan struct{}) func() Child {
		return func() Child {
			close(mine)
			select {
			case <-theirs:
			case <-time.After(5 * time.Second):
				t.Error("a render waited for another app's render to end")
			}
			return Window(Props{"title": "t"})
		}
	}
	var wg sync.WaitGroup
	for _, view := range []func() Child{meet(inA, inB), meet(inB, inA)} {
		wg.Add(1)
		go func() {
			defer wg.Done()
			compileTree(view, false, "cpu", newRenderScope(), true, nil, nil)
		}()
	}
	wg.Wait()
}

// A's view asks B, an app with an update queued on its own goroutine, for its stats, a capture and a
// motion step (no timeout): B renders and answers.
func TestAViewAsksAnotherAppWhileItRenders(t *testing.T) {
	b, _ := liveApp(t, func() Child { return Window(Props{"title": "b"}) }, Options{Debug: true}, nativeAnswers)
	var other *App
	asking := false
	done := make(chan error, 1)
	a, _ := liveApp(t, func() Child {
		if asking {
			asking = false
			other.Update()
			_, err := other.Stats(false)
			if err == nil {
				other.Update()
				err = other.Capture("b.png")
			}
			if err == nil {
				other.Update()
				err = other.AdvanceMotion(time.Millisecond)
			}
			done <- err
		}
		return Window(Props{"title": "a"})
	}, Options{}, nil)
	onApp(t, a, func() { other, asking = b, true; a.Update() })
	if err := receive(t, done, "B's answers to A's view"); err != nil {
		t.Fatal(err)
	}
}

// Two apps' views ask each other for their state: neither waits forever, nor for a timeout (a
// motion step has none). One is answered; the other's question fails at once, as its app's
// goroutine is the one the first waits for.
func TestTwoAppsViewsAskEachOther(t *testing.T) {
	asks := map[string]func(*App) error{
		"Stats":         func(a *App) error { _, err := a.Stats(false); return err },
		"AdvanceMotion": func(a *App) error { return a.AdvanceMotion(time.Millisecond) },
	}
	for name, ask := range asks {
		t.Run(name, func(t *testing.T) {
			var appA, appB *App
			var askA, askB atomic.Bool
			results := make(chan error, 2)
			b, _ := liveApp(t, func() Child {
				if askB.CompareAndSwap(true, false) {
					appA.Update()
					results <- ask(appA)
				}
				return Window(Props{"title": "b"})
			}, Options{Debug: true}, nativeAnswers)
			a, _ := liveApp(t, func() Child {
				if askA.CompareAndSwap(true, false) {
					askB.Store(true)
					appB.Update()
					results <- ask(appB)
				}
				return Window(Props{"title": "a"})
			}, Options{Debug: true}, nativeAnswers)
			appA, appB = a, b
			onApp(t, b, func() {})
			onApp(t, a, func() { askA.Store(true); a.Update() })
			var got []error
			deadline := time.After(5 * time.Second)
			for len(got) < 2 {
				select {
				case err := <-results:
					got = append(got, err)
				case <-deadline:
					t.Fatalf("after 5 s, %d of the two views' questions returned", len(got))
				}
			}
			if (got[0] == nil) == (got[1] == nil) {
				t.Fatalf("the two views' questions returned %v, want one answer and one error", got)
			}
		})
	}
}

// A question to an app whose goroutine is busy fails when its timeout passes: the timeout covers
// the wait for that goroutine too.
func TestAQuestionToABusyAppTimesOut(t *testing.T) {
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, nativeAnswers)
	busy, release := make(chan struct{}), make(chan struct{})
	defer close(release)
	a.Post(func() {
		close(busy)
		<-release
	})
	receive(t, busy, "the app's goroutine busy")
	done := make(chan error, 1)
	go func() {
		_, err := a.requestAfterRender(S{"type": "stats"}, 50*time.Millisecond)
		done <- err
	}()
	select {
	case err := <-done:
		if err == nil || !strings.Contains(err.Error(), "timed out") {
			t.Errorf("a question to a busy app returned %v, want it timed out", err)
		}
	case <-time.After(5 * time.Second):
		t.Error("a question to a busy app waited past its timeout")
	}
}

// An app sends another's question, and its next render asks that app: the asker waits for native
// now, not for this app's goroutine, so the question is answered, not refused as a cycle; also
// when that render runs at once (one CPU).
func TestAnAppAsksTheAppWhoseQuestionItSent(t *testing.T) {
	for _, procs := range []int{1, 0} {
		t.Run(fmt.Sprint("GOMAXPROCS ", procs), func(t *testing.T) {
			if procs > 0 {
				defer runtime.GOMAXPROCS(runtime.GOMAXPROCS(procs))
			}
			var appA, appB *App
			var bridgeB *answeringBridge
			var ask atomic.Bool
			var sentBefore atomic.Int64
			results := make(chan error, 1)
			b, bb := liveApp(t, func() Child {
				if ask.Load() {
					if int64(len(sentOfType(bridgeB, "stats"))) > sentBefore.Load() {
						ask.Store(false)
						_, err := appA.Stats(false)
						results <- err
					} else {
						appB.Update()
					}
				}
				return Window(Props{"title": "b"})
			}, Options{}, nativeAnswers)
			a, _ := liveApp(t, func() Child { return Window(Props{"title": "a"}) }, Options{}, nativeAnswers)
			appA, appB, bridgeB = a, b, bb
			onApp(t, b, func() {})
			const rounds = 100
			for round := range rounds {
				sentBefore.Store(int64(len(sentOfType(bridgeB, "stats"))))
				ask.Store(true)
				onApp(t, a, func() {
					b.Update()
					if _, err := b.Stats(false); err != nil {
						t.Errorf("A's question to B: %v", err)
					}
				})
				select {
				case err := <-results:
					if err != nil {
						t.Fatalf("round %d: B's question to A, after B sent A's: %v", round, err)
					}
				case <-time.After(5 * time.Second):
					t.Fatalf("round %d: B's question to A did not return in 5 s", round)
				}
			}
		})
	}
}

// Two apps render long lists of controls (compiled in parallel) at the same time, each the same
// every render; under -race, nothing one render writes is read by the other.
func TestTwoAppsRenderControlListsAtOnce(t *testing.T) {
	view := func(prefix string) func() Child {
		return func() Child {
			rows := make([]Child, 300)
			for i := range rows {
				rows[i] = Row(Props{"key": i}, Switch(Props{"checked": i%2 == 0, "label": "On"}),
					Select(Props{"id": fmt.Sprintf("%s-sel-%d", prefix, i), "value": "a", "options": benchOptions}),
					Tooltip(Props{"id": fmt.Sprintf("%s-tip-%d", prefix, i), "trigger": Button(nil, "?"), "content": "tip"}),
					Button(Props{"size": "sm", "variant": "outline"}, "Open"))
			}
			return Window(Props{"title": prefix}, Column(nil, rows))
		}
	}
	var wg sync.WaitGroup
	for _, prefix := range []string{"a", "b"} {
		wg.Add(1)
		go func() {
			defer wg.Done()
			scope := newRenderScope()
			var first []byte
			var prev *CompiledTree
			for i := range 10 {
				tree := compileTree(view(prefix), false, "cpu", scope, true, nil, prev)
				prev = tree
				if doc := appendValue(nil, tree.Document); i == 0 {
					first = bytes.Clone(doc)
				} else if !bytes.Equal(doc, first) {
					t.Errorf("app %s rendered %d bytes, then %d", prefix, len(first), len(doc))
					return
				}
			}
		}()
	}
	wg.Wait()
}

// describe is what an element holds, its nested elements, maps and slices included.
func describe(v any) string {
	var b strings.Builder
	var walk func(reflect.Value)
	walk = func(v reflect.Value) {
		switch v.Kind() {
		case reflect.Invalid:
			b.WriteString("nil")
		case reflect.Interface:
			walk(v.Elem())
		case reflect.Pointer:
			if el, ok := v.Interface().(*VNode); ok && el != nil {
				fmt.Fprintf(&b, "<%T:%v key=%v ", el.Type, el.Type, el.Key)
				walk(reflect.ValueOf(el.Props))
				b.WriteString(">")
				return
			}
			fmt.Fprintf(&b, "%#v", v.Interface())
		case reflect.Map:
			keys := v.MapKeys()
			sort.Slice(keys, func(i, j int) bool { return fmt.Sprint(keys[i]) < fmt.Sprint(keys[j]) })
			b.WriteString("{")
			for _, k := range keys {
				fmt.Fprintf(&b, "%v:", k)
				walk(v.MapIndex(k))
				b.WriteString(" ")
			}
			b.WriteString("}")
		case reflect.Slice:
			b.WriteString("[")
			for i := range v.Len() {
				walk(v.Index(i))
				b.WriteString(" ")
			}
			b.WriteString("]")
		default:
			fmt.Fprintf(&b, "%#v", v.Interface())
		}
	}
	walk(reflect.ValueOf(v))
	return b.String()
}

// An element is a value: kept by the app and returned by every render, a control renders it the
// same each time and leaves its props as they were.
func TestKeptControlsRenderAlikeAndKeepTheirProps(t *testing.T) {
	columns := []DataGridColumn{{Key: "name", Header: "Name"}}
	rows := []map[string]any{{"name": "x"}}
	options := []SelectOption{{Value: "a", Label: "A"}, {Value: "b", Label: "B"}}
	nodes := []TreeNode{{ID: "a", Label: "A", Children: []TreeNode{{ID: "a1", Label: "A1"}}}, {ID: "b", Label: "B"}}
	items := []DropdownMenuItem{{Value: "copy", Label: "Copy"}, {Value: "cut", Label: "Cut"}}
	kept := map[string]*VNode{
		"Switch":         Switch(Props{"id": "sw", "checked": true, "label": "Wi-Fi", "style": S{"gap": 4}, "onCheckedChange": func(bool) {}}),
		"GlassSwitch":    Switch(Props{"checked": false, "label": "Glass", "glass": true}),
		"Select":         Select(Props{"id": "sel", "value": "a", "options": options, "open": true, "style": S{"width": 200}}),
		"TreeView":       TreeView(Props{"nodes": nodes, "expandedIds": []string{"a"}, "selectedId": "a1", "style": S{"gap": 2}}),
		"DataGrid":       DataGrid(Props{"id": "dg", "columns": columns, "rows": rows, "selectionMode": "single"}),
		"Calendar":       Calendar(Props{"month": "2026-12", "value": "2026-12-18"}),
		"Breadcrumb":     Breadcrumb(Props{"items": []BreadcrumbItem{{Label: "Home", OnClick: func() {}}, {Label: "Page"}}, "style": S{"gap": 2}}),
		"NavigationMenu": NavigationMenu(Props{"items": []NavigationMenuItem{{Value: "a", Label: "A", Links: []NavigationMenuLink{{Value: "a1", Label: "A1"}}}}, "openValue": "a"}),
		"AppMenuBar":     AppMenuBar(Props{"items": []MenuBarItem{{Label: "&File", Items: []MenuBarItem{{ID: "open", Label: "Open"}}}}}),
		"HoverCard":      HoverCard(Props{"id": "hc", "open": true, "trigger": Button(nil, "t")}, "Body"),
		"Menubar":        Menubar(Props{"menus": []MenubarMenu{{Value: "m", Label: "M", Items: []MenubarItem{{Value: "o", Label: "Open"}}}}, "openMenu": "m"}),
		"Tooltip":        Tooltip(Props{"id": "tip", "open": true, "trigger": Button(nil, "?"), "content": "tip", "style": S{"gap": 1}}),
		"DropdownMenu":   DropdownMenu(Props{"id": "dd", "open": true, "trigger": Button(nil, "Edit"), "items": items}),
		"ContextMenu":    ContextMenu(Props{"id": "cm", "open": true, "trigger": Text(nil, "Area"), "items": items}),
		"Combobox":       Combobox(Props{"id": "cb", "open": true, "query": "a", "options": []ComboboxOption{{Value: "apple", Label: "Apple"}}}),
		"ToggleGroup":    ToggleGroup(Props{"id": "tg", "value": "l", "glass": true, "items": []ToggleGroupItem{{Value: "l", Label: "L"}, {Value: "r", Label: "R"}}}),
		"Overflow": Overflow(Props{"id": "of", "items": []string{"a", "b"}, "gap": 4, "max": 300,
			"renderItem": func(item any, _ int) Child { return Text(nil, item) }}),
		"VirtualList": VirtualList(Props{"id": "vl", "count": 20, "itemHeight": 20,
			"renderItem": func(i int) Child { return Text(nil, i) }, "style": S{"gap": 0}}),
		"AnimatePresence": E(AnimatePresence, Props{"id": "ap", "present": true}, View(Props{"id": "box", "style": S{"opacity": 1}})),
	}
	for name, el := range kept {
		before := describe(el)
		view := func() Child { return Window(Props{"title": "t"}, el) }
		scope := newRenderScope()
		first := compileTree(view, false, "cpu", scope, true, nil, nil)
		one := bytes.Clone(appendValue(nil, first.Document))
		second := compileTree(view, false, "cpu", scope, true, nil, first)
		if two := appendValue(nil, second.Document); !bytes.Equal(one, two) {
			t.Errorf("a kept %s rendered %d bytes, then %d bytes", name, len(one), len(two))
		}
		if after := describe(el); after != before {
			t.Errorf("rendering a %s changed its element\nbefore: %s\nafter:  %s", name, before, after)
		}
	}
}

// One Switch element shown in every row renders checked and labelled in each, in a short list and
// in a long one compiled in parallel.
func TestOneSwitchElementInManyRows(t *testing.T) {
	for _, n := range []int{10, 2 * parallelMin} {
		sw := Switch(Props{"checked": true, "label": "On"})
		rows := make([]Child, n)
		for i := range rows {
			rows[i] = Row(Props{"key": i}, sw)
		}
		tree := compileTree(func() Child { return Window(Props{"title": "t"}, Column(nil, rows)) }, false, "cpu", newRenderScope(), true, nil, nil)
		shown := 0
		for _, node := range tree.Nodes {
			if node == nil {
				continue
			}
			if c, ok := node.F["control"].(S); ok && c["role"] == "switch" && c["label"] == "On" && c["checked"] == true {
				shown++
			}
		}
		if shown != n {
			t.Errorf("%d of %d rows sharing one Switch element render it checked and labelled", shown, n)
		}
	}
}

// A control's items carry elements of their own (a ToggleGroup item's Content, a field of a control
// added later): a component, a Memo or a component with state there is the app's code, run on the
// render's goroutine also in a list long enough to compile in parallel, and every row shows it.
func TestAppCodeInControlItemsRunsOnTheRendersGoroutine(t *testing.T) {
	var mu sync.Mutex
	ran := map[uint64]int{}
	record := func() {
		mu.Lock()
		ran[goroutineID()]++
		mu.Unlock()
	}
	contents := map[string]any{
		"component": Component(func(p Props) Child { record(); return Text(nil, p["text"]) }),
		"memo":      NewMemo(func(p Props) Child { record(); return Text(nil, p["text"]) }, nil),
		"stateful component": NewComponent(func(Props) Component {
			n := NewSignal(0)
			return func(p Props) Child { record(); return Text(nil, p["text"], n.Get()) }
		}),
	}
	type held struct{ Content Child }
	// A control added later that keeps an element in a field of its own.
	holder := &controlType{render: func(p Props, _ place) Child { return Row(nil, p["held"].(held).Content) }}
	controls := map[string]func(Child) Child{
		"ToggleGroup item": func(content Child) Child {
			return ToggleGroup(Props{"value": "a", "items": []ToggleGroupItem{{Value: "a", Label: "A", Content: content}, {Value: "b", Label: "B"}}})
		},
		"field of a later control": func(content Child) Child { return E(holder, Props{"held": held{content}}) },
	}
	const n = 2 * parallelMin
	for name, content := range contents {
		for in, control := range controls {
			t.Run(name+" in "+in, func(t *testing.T) {
				clear(ran)
				view := func() Child {
					rows := make([]Child, n)
					for i := range rows {
						rows[i] = Row(Props{"key": i}, control(E(content, Props{"text": fmt.Sprint("item ", i)})))
					}
					return Window(Props{"title": "t"}, Column(nil, rows))
				}
				scope := newRenderScope()
				var tree *CompiledTree
				for range 3 {
					tree = compileTree(view, false, "cpu", scope, true, nil, tree)
				}
				if me := goroutineID(); len(ran) != 1 || ran[me] == 0 {
					t.Errorf("the app's code ran on goroutines %v, not only the render's (%d)", ran, me)
				}
				shown := 0
				for _, node := range tree.Nodes {
					if node == nil {
						continue
					}
					if text, _ := node.F["text"].(string); node.Kind == "text" && strings.HasPrefix(text, "item ") {
						shown++
					}
				}
				if shown != n {
					t.Errorf("%d of %d rows show their item's content", shown, n)
				}
			})
		}
	}
}

// A text's inline elements run too: a component, a Memo or a function inline in a Text, in a
// ToggleGroup item or in the row itself, is the app's code, run on the render's goroutine also in
// a list long enough to compile in parallel, and every row's text shows what it returned.
func TestAppCodeInlineInTextRunsOnTheRendersGoroutine(t *testing.T) {
	var mu sync.Mutex
	ran := map[uint64]int{}
	record := func() {
		mu.Lock()
		ran[goroutineID()]++
		mu.Unlock()
	}
	contents := map[string]any{
		"component": Component(func(Props) Child { record(); return "from code" }),
		"memo":      NewMemo(func(Props) Child { record(); return "from code" }, nil),
		"function":  func(Props) Child { record(); return "from code" },
	}
	places := map[string]func(Child) Child{
		"a ToggleGroup item": func(text Child) Child {
			return ToggleGroup(Props{"value": "a", "items": []ToggleGroupItem{{Value: "a", Label: "A", Content: text}, {Value: "b", Label: "B"}}})
		},
		"the row": func(text Child) Child { return text },
	}
	const n = 2 * parallelMin
	for name, content := range contents {
		for in, place := range places {
			t.Run(name+" in "+in, func(t *testing.T) {
				clear(ran)
				view := func() Child {
					rows := make([]Child, n)
					for i := range rows {
						rows[i] = Row(Props{"key": i}, place(Text(nil, "Item ", i, " ", E(content, Props{"i": i}))))
					}
					return Window(Props{"title": "t"}, Column(nil, rows))
				}
				scope := newRenderScope()
				var tree *CompiledTree
				for range 3 {
					tree = compileTree(view, false, "cpu", scope, true, nil, tree)
				}
				if me := goroutineID(); len(ran) != 1 || ran[me] == 0 {
					t.Errorf("the app's code ran on goroutines %v, not only the render's (%d)", ran, me)
				}
				shown := 0
				for _, node := range tree.Nodes {
					if node == nil {
						continue
					}
					if text, _ := node.F["text"].(string); node.Kind == "text" && strings.HasPrefix(text, "Item ") && strings.HasSuffix(text, " from code") {
						shown++
					}
				}
				if shown != n {
					t.Errorf("%d of %d rows' texts show what their inline element returned", shown, n)
				}
			})
		}
	}
}

// A Switch with no checked prop sends no control.checked, as TypeScript's leaves it undefined;
// checked false sends false.
func TestSwitchWithoutCheckedSendsNoChecked(t *testing.T) {
	tree := compileTree(func() Child {
		return Window(Props{"title": "t"}, Switch(Props{"id": "plain", "label": "Plain"}), Switch(Props{"id": "off", "label": "Off", "checked": false}))
	}, false, "cpu", nil, true, nil, nil)
	plain, off := string(appendValue(nil, tree.Nodes["plain"].F["control"])), string(appendValue(nil, tree.Nodes["off"].F["control"]))
	if plain != `{"label":"Plain","role":"switch"}` {
		t.Errorf("a Switch without checked sends control %s", plain)
	}
	if off != `{"checked":false,"label":"Off","role":"switch"}` {
		t.Errorf("a Switch with checked false sends control %s", off)
	}
}

func controlLabel(a *App, id string) string {
	if n := a.committed.Nodes[id]; n != nil {
		if c, ok := n.F["control"].(S); ok {
			label, _ := c["label"].(string)
			return label
		}
	}
	return ""
}

// playingAudio is an app with an <audio controls> native reports playing.
func playingAudio(t *testing.T) (*App, *answeringBridge) {
	t.Helper()
	a, bridge := liveApp(t, func() Child {
		return Window(Props{"title": "t"}, Audio(Props{"id": "au", "src": "x.mp3", "controls": true}))
	}, Options{}, nil)
	bridge.events <- `{"type":"media","id":"au","event":"play","paused":false,"time":1,"duration":10}`
	eventually(t, a, "the play button reads Pause", func() bool { return controlLabel(a, "au-play") == "Pause" })
	return a, bridge
}

// mediaActions are the actions of the media commands the app sent after the first from.
func mediaActions(bridge *answeringBridge, from int) []any {
	var actions []any
	for _, c := range sentOfType(bridge, "media")[from:] {
		actions = append(actions, c["action"])
	}
	return actions
}

// The audio controls' handlers read the media state of the render that made them: a click on the
// button of a playing audio pauses it.
func TestAudioControlsPauseWhatPlays(t *testing.T) {
	a, bridge := playingAudio(t)
	before := len(sentOfType(bridge, "media"))
	bridge.events <- `{"type":"click","id":"au-play"}`
	eventually(t, a, "a media command", func() bool { return len(sentOfType(bridge, "media")) > before })
	if got := mediaActions(bridge, before); !reflect.DeepEqual(got, []any{"pause"}) {
		t.Fatalf("clicking the button of a playing audio sent %v, want [pause]", got)
	}
}

// Muting a playing audio keeps its bar showing it playing (TypeScript copies the scope's state and
// flips muted).
func TestMutingAudioKeepsItsBarPlaying(t *testing.T) {
	a, bridge := playingAudio(t)
	bridge.events <- `{"type":"click","id":"au-mute"}`
	eventually(t, a, "the mute button reads Unmute", func() bool { return controlLabel(a, "au-mute") == "Unmute" })
	onApp(t, a, func() {
		if play := controlLabel(a, "au-play"); play != "Pause" {
			t.Errorf("muting a playing audio made its play button read %q, want Pause", play)
		}
	})
}

// While another app renders on its own goroutine, an app's audio controls act on its own state.
func TestAudioControlsWhileAnotherAppRenders(t *testing.T) {
	a, bridge := playingAudio(t)
	tick := 0
	b, _ := liveApp(t, func() Child {
		tick++
		return Window(Props{"title": "b"}, Text(nil, "tick ", tick))
	}, Options{}, nil)
	stop, stopped := make(chan struct{}), make(chan struct{})
	go func() {
		defer close(stopped)
		for {
			select {
			case <-stop:
				return
			default:
				b.Update()
				time.Sleep(50 * time.Microsecond)
			}
		}
	}()
	before := len(sentOfType(bridge, "media"))
	for i := range 40 {
		bridge.events <- `{"type":"click","id":"au-play"}`
		eventually(t, a, "a media command", func() bool { return len(sentOfType(bridge, "media")) > before+i })
	}
	close(stop)
	<-stopped
	for _, action := range mediaActions(bridge, before) {
		if action != "pause" {
			t.Fatalf("40 clicks on a playing audio's button sent %v, want pause each time", mediaActions(bridge, before))
		}
	}
}
