package tarve

import (
	"encoding/json"
	"errors"
	"fmt"
	"reflect"
	"strings"
	"sync"
	"testing"
)

func expectLog(t *testing.T, got []string, want ...string) {
	t.Helper()
	if want == nil {
		want = []string{}
	}
	if got == nil {
		got = []string{}
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("log\n got %q\nwant %q", got, want)
	}
}

// logged is a component that logs its setup, mount and cleanups.
func logged(log *[]string) *ComponentType {
	return NewComponent(func(props Props) Component {
		name := props["name"].(string)
		*log = append(*log, "setup "+name)
		OnMount(func() func() {
			*log = append(*log, "mount "+name)
			return func() { *log = append(*log, "unmount "+name) }
		})
		OnCleanup(func() { *log = append(*log, "cleanup "+name) })
		return func(p Props) Child {
			if p["children"] != nil {
				return Column(nil, p["children"])
			}
			return Text(nil, name)
		}
	})
}

func TestComponentLifecycleOrder(t *testing.T) {
	var log []string
	item := logged(&log)
	show := true
	r := NewTestRenderer(func() Child {
		if !show {
			return Window(Props{"title": "t"}, Text(nil, "gone"))
		}
		return Window(Props{"title": "t"}, E(item, Props{"name": "parent"}, E(item, Props{"name": "a"}), E(item, Props{"name": "b"})))
	})
	r.Render()
	expectLog(t, log, "setup parent", "setup a", "setup b", "mount a", "mount b", "mount parent")
	log = nil
	r.Render()
	expectLog(t, log)
	show = false
	r.Render()
	expectLog(t, log, "unmount a", "cleanup a", "unmount b", "cleanup b", "unmount parent", "cleanup parent")
}

func TestComponentReplacedAndKeyedMoves(t *testing.T) {
	var log []string
	item := logged(&log)
	other := NewComponent(func(Props) Component {
		log = append(log, "setup other")
		OnMount(func() func() { log = append(log, "mount other"); return nil })
		return func(Props) Child { return Text(nil, "other") }
	})
	first := true
	names := []string{"a", "b", "c"}
	r := NewTestRenderer(func() Child {
		var head Child = E(other, nil)
		if first {
			head = E(item, Props{"name": "first"})
		}
		rows := []Child{}
		for _, name := range names {
			rows = append(rows, E(item, Props{"key": name, "name": name}))
		}
		return Window(Props{"title": "t"}, head, Column(Props{"id": "list"}, rows))
	})
	r.Render()
	log = nil
	first = false
	r.Render()
	expectLog(t, log, "setup other", "unmount first", "cleanup first", "mount other")
	log = nil
	names = []string{"c", "a", "b"}
	r.Render()
	expectLog(t, log)
	names = []string{"c", "d", "a"}
	r.Render()
	expectLog(t, log, "setup d", "unmount b", "cleanup b", "mount d")
}

func TestErrorBoundaryRecoversPanicsPerSubtree(t *testing.T) {
	broken := true
	var reset func()
	var caught, log []string
	item := logged(&log)
	bomb := func(Props) Child {
		if broken {
			panic(errors.New("boom"))
		}
		return Text(nil, "fine")
	}
	outside := "outside 1"
	r := NewTestRenderer(func() Child {
		return Window(Props{"title": "t"},
			Text(Props{"id": "outside"}, outside),
			ErrorBoundary(Props{
				"onError": func(err error) { caught = append(caught, err.Error()) },
				"fallback": func(err error, retry func()) Child {
					reset = retry
					return Text(nil, "failed: "+err.Error())
				},
			}, E(item, Props{"name": "before"}), E(bomb, nil)))
	})
	doc := string(r.Render())
	if !strings.Contains(doc, "failed: boom") || strings.Contains(doc, `"fine"`) {
		t.Fatalf("no fallback in %s", doc)
	}
	expectLog(t, caught, "boom")
	// What rendered before the panic never mounts: its setup's cleanups run.
	expectLog(t, log, "setup before", "cleanup before")
	outside = "outside 2"
	if doc := string(r.Render()); !strings.Contains(doc, "outside 2") || !strings.Contains(doc, "failed: boom") {
		t.Fatalf("the rest of the app did not render: %s", doc)
	}
	broken = false
	reset()
	if doc := string(r.Render()); !strings.Contains(doc, `"fine"`) {
		t.Fatalf("reset did not render the children: %s", doc)
	}
	expectLog(t, log, "setup before", "cleanup before", "setup before", "mount before")
	expectLog(t, caught, "boom")
}

func TestNestedErrorBoundaries(t *testing.T) {
	innerFails := false
	bomb := func(Props) Child { panic("boom") }
	r := NewTestRenderer(func() Child {
		return Window(Props{"title": "t"},
			ErrorBoundary(Props{"fallback": func(err error, _ func()) Child { return Text(nil, "outer: "+err.Error()) }},
				Text(nil, "sibling"),
				ErrorBoundary(Props{"fallback": func(err error, _ func()) Child {
					if innerFails {
						panic(errors.New("fallback failed"))
					}
					return Text(nil, "inner: "+err.Error())
				}}, E(bomb, nil))))
	})
	doc := string(r.Render())
	if !strings.Contains(doc, "inner: boom") || !strings.Contains(doc, "sibling") {
		t.Fatalf("the inner boundary did not catch: %s", doc)
	}
	innerFails = true
	r = NewTestRenderer(r.view)
	doc = string(r.Render())
	if !strings.Contains(doc, "outer: fallback failed") || strings.Contains(doc, "sibling") {
		t.Fatalf("the outer boundary did not catch the fallback's panic: %s", doc)
	}
}

func TestErrorBoundaryCatchesEffectsAndMounts(t *testing.T) {
	value := NewSignal(1)
	var log []string
	watcher := NewComponent(func(Props) Component {
		Effect(func() func() {
			if value.Get() > 1 {
				panic(errors.New("too big"))
			}
			return nil
		})
		OnCleanup(func() { log = append(log, "watcher cleanup") })
		return func(Props) Child { return Text(nil, "watching") }
	})
	badMount := NewComponent(func(Props) Component {
		OnMount(func() func() { panic(errors.New("mount failed")) })
		return func(Props) Child { return Text(nil, "mounting") }
	})
	r := NewTestRenderer(func() Child {
		return Window(Props{"title": "t"},
			ErrorBoundary(Props{"fallback": func(err error, _ func()) Child { return Text(nil, "first: "+err.Error()) }}, E(watcher, nil)),
			ErrorBoundary(Props{"fallback": func(err error, _ func()) Child { return Text(nil, "second: "+err.Error()) }}, E(badMount, nil)))
	})
	r.Render()
	value.Set(2)
	doc := string(r.Render())
	if !strings.Contains(doc, "first: too big") || !strings.Contains(doc, "second: mount failed") {
		t.Fatalf("no fallbacks in %s", doc)
	}
	expectLog(t, log, "watcher cleanup")
}

func TestErrorBoundaryInsideMemo(t *testing.T) {
	value := NewSignal(1)
	var reset func()
	watcher := NewComponent(func(Props) Component {
		Effect(func() func() {
			if value.Get() > 1 {
				panic(errors.New("too big"))
			}
			return nil
		})
		return func(Props) Child { return Text(nil, "watching") }
	})
	section := NewMemo(func(Props) Child {
		return ErrorBoundary(Props{"fallback": func(err error, retry func()) Child {
			reset = retry
			return Text(nil, "section: "+err.Error())
		}}, E(watcher, nil))
	}, nil)
	r := NewTestRenderer(func() Child { return Window(Props{"title": "t"}, E(section, Props{})) })
	r.Render()
	value.Set(2)
	if doc := string(r.Render()); !strings.Contains(doc, "section: too big") {
		t.Fatalf("the memoized boundary kept its children: %s", doc)
	}
	value.Set(1)
	reset()
	if doc := string(r.Render()); !strings.Contains(doc, "watching") {
		t.Fatalf("the memoized boundary did not reset: %s", doc)
	}
}

func TestComputedAndEffect(t *testing.T) {
	first, last := NewSignal("Ada"), NewSignal("Lovelace")
	runs := 0
	upper := NewComputed(func() string { runs++; return strings.ToUpper(first.Get()) })
	full := NewComputed(func() string { return first.Get() + " " + last.Get() })
	if runs != 0 {
		t.Fatal("a computed ran before it was read")
	}
	var seen []string
	stop := Effect(func() func() {
		seen = append(seen, upper.Get()+"|"+full.Get())
		return nil
	})
	first.Set("Grace")
	Batch(func() { first.Set("Alan"); last.Set("Turing") })
	expectLog(t, seen, "ADA|Ada Lovelace", "GRACE|Grace Lovelace", "ALAN|Alan Turing")
	// A change that comes back within a batch runs nothing.
	Batch(func() { last.Set("x"); last.Set("Turing") })
	if len(seen) != 3 {
		t.Fatalf("seen %q", seen)
	}
	stop()
	first.Set("Barbara")
	if len(seen) != 3 {
		t.Fatalf("a disposed effect ran: %q", seen)
	}
	if upper.Get() != "BARBARA" || runs != 4 {
		t.Fatalf("upper %q after %d runs", upper.Get(), runs)
	}
}

func TestEffectCleanupsAndNesting(t *testing.T) {
	outer, inner := NewSignal(0), NewSignal(0)
	var log []string
	stop := Effect(func() func() {
		round := outer.Get()
		OnCleanup(func() { log = append(log, "outer cleanup") })
		Effect(func() func() {
			v := inner.Get()
			log = append(log, "inner "+string(rune('0'+round))+":"+string(rune('0'+v)))
			return func() { log = append(log, "inner cleanup") }
		})
		return nil
	})
	inner.Set(1)
	outer.Set(1)
	stop()
	inner.Set(2)
	expectLog(t, log, "inner 0:0", "inner cleanup", "inner 0:1", "inner cleanup", "outer cleanup", "inner 1:1", "inner cleanup", "outer cleanup")
}

// lifecycleBridge answers layout requests and records the commands; the test hands it events.
type lifecycleBridge struct {
	mu     sync.Mutex
	sent   []map[string]any
	events chan string
	boxes  map[string]any
}

func (b *lifecycleBridge) start(_, _ []byte) error         { return nil }
func (b *lifecycleBridge) join() error                     { return nil }
func (b *lifecycleBridge) putBytes([]byte) (uint32, error) { return 1, nil }
func (b *lifecycleBridge) releaseBytes(uint32)             {}
func (b *lifecycleBridge) wait(buf []byte) ([]byte, []byte, error) {
	return buf, []byte(<-b.events), nil
}
func (b *lifecycleBridge) send(frame []byte) error {
	var command map[string]any
	if json.Unmarshal(frame, &command) != nil {
		return nil
	}
	b.mu.Lock()
	b.sent = append(b.sent, command)
	b.mu.Unlock()
	if command["type"] == "layout" {
		answer, _ := json.Marshal(map[string]any{"type": "layout", "requestId": command["requestId"], "boxes": b.boxes})
		go func() { b.events <- string(answer) }()
	}
	return nil
}

func (b *lifecycleBridge) commands(kind string) []map[string]any {
	b.mu.Lock()
	defer b.mu.Unlock()
	var out []map[string]any
	for _, c := range b.sent {
		if c["type"] == kind {
			out = append(out, c)
		}
	}
	return out
}

func TestRefsAndCloseInApp(t *testing.T) {
	var log []string
	item := logged(&log)
	field := NewRef[*Element]()
	row := NewRef[*Element]()
	var calls []string
	onLabel := func(e *Element) {
		if e == nil {
			calls = append(calls, "nil")
		} else {
			calls = append(calls, e.ID)
		}
	}
	show := true
	label := "a"
	view := func() Child {
		var maybe Child
		if show {
			maybe = Input(Props{"id": "name", "ref": field})
		}
		return Window(Props{"title": "t"}, maybe,
			Text(Props{"id": "label", "ref": onLabel}, label),
			Scroll(Props{"id": "list", "style": S{"height": 100}}, Column(nil, Text(Props{"id": "row", "ref": row}, "far down"))),
			E(item, Props{"name": "outer"}, E(item, Props{"name": "inner"})))
	}
	bridge := &lifecycleBridge{events: make(chan string, 16), boxes: map[string]any{
		"list": map[string]any{"x": 0, "y": 0, "width": 200, "height": 100, "borderWidth": 200, "borderHeight": 100, "scrollY": 0, "scrollMaxY": 900},
		"row":  map[string]any{"x": 0, "y": 500, "width": 200, "height": 20, "borderWidth": 200, "borderHeight": 20},
	}}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error)
	go func() { done <- a.Run() }()
	onApp := func(fn func()) {
		ran := make(chan struct{})
		a.Post(func() { fn(); close(ran) })
		<-ran
		// The render the step queued ran before the next posted function.
		ran = make(chan struct{})
		a.Post(func() { close(ran) })
		<-ran
	}
	var handle *Element
	onApp(func() {
		handle = field.Current
		if handle == nil || handle.ID != "name" {
			t.Errorf("field ref %v", handle)
		}
		handle.Focus()
		if box, ok := row.Current.Measure(); !ok || box.Y != 500 {
			t.Errorf("measure %v %v", box, ok)
		}
		row.Current.ScrollIntoView(ScrollIntoViewOptions{Block: "center"})
		label = "b"
		a.Update()
	})
	onApp(func() {
		if field.Current != handle {
			t.Error("the handle changed across a render")
		}
		show = false
		a.Update()
	})
	onApp(func() {
		if field.Current != nil {
			t.Error("the ref was not cleared on removal")
		}
	})
	expectLog(t, log, "setup outer", "setup inner", "mount inner", "mount outer")
	if focus := bridge.commands("focus"); len(focus) != 1 || focus[0]["id"] != "name" {
		t.Fatalf("focus commands %v", focus)
	}
	if scroll := bridge.commands("scrollTo"); len(scroll) != 1 || scroll[0]["id"] != "list" || scroll[0]["y"] != 460.0 {
		t.Fatalf("scrollTo commands %v", scroll)
	}
	bridge.events <- `{"type":"closed"}`
	if err := <-done; err != nil {
		t.Fatal(err)
	}
	expectLog(t, log, "setup outer", "setup inner", "mount inner", "mount outer", "unmount inner", "cleanup inner", "unmount outer", "cleanup outer")
	expectLog(t, calls, "label", "nil")
	if row.Current != nil {
		t.Fatal("closing did not clear the refs")
	}
}

func TestErrorBoundaryFallbackOfTheFailedComponentIsItsOwn(t *testing.T) {
	tick := NewSignal(0)
	var log []string
	card := NewComponent(func(initial Props) Component {
		if initial["bad"] == true {
			panic(errors.New("card failed"))
		}
		label := initial["label"].(string)
		log = append(log, "setup "+label)
		Effect(func() func() { log = append(log, fmt.Sprintf("effect %s %d", label, tick.Get())); return nil })
		OnMount(func() func() { log = append(log, "mount "+label); return nil })
		OnCleanup(func() { log = append(log, "cleanup "+label) })
		return func(p Props) Child { return Column(nil, Text(nil, "card "+p["label"].(string)), p["children"]) }
	})
	bomb := func(Props) Child { panic(errors.New("boom")) }
	r := NewTestRenderer(func() Child {
		return Window(Props{"title": "t"},
			ErrorBoundary(Props{"fallback": E(card, Props{"label": "first fallback"})}, E(card, Props{"bad": true, "label": "first child"})),
			ErrorBoundary(Props{"fallback": E(card, Props{"label": "second fallback"})}, E(card, Props{"label": "second child"}, E(bomb, nil))))
	})
	var doc string
	if rec, panicked := capture(func() { doc = string(r.Render()) }); panicked {
		t.Fatalf("render panicked: %v", rec)
	}
	if !strings.Contains(doc, "card first fallback") || !strings.Contains(doc, "card second fallback") {
		t.Fatalf("no fallbacks in %s", doc)
	}
	expectLog(t, log,
		"setup first fallback", "effect first fallback 0",
		"setup second child", "effect second child 0", "cleanup second child", "setup second fallback", "effect second fallback 0",
		"mount first fallback", "mount second fallback")
	log = nil
	tick.Set(1)
	expectLog(t, log, "effect first fallback 1", "effect second fallback 1")
}

func TestErrorBoundaryAbsorbsItsFailingSubtree(t *testing.T) {
	value := NewSignal(1)
	var log, caught []string
	badMount := NewComponent(func(p Props) Component {
		name := p["name"].(string)
		OnMount(func() func() { log = append(log, "mount "+name); panic(errors.New("mount " + name)) })
		return func(Props) Child { return Text(nil, name) }
	})
	watcher := NewComponent(func(p Props) Component {
		name := p["name"].(string)
		Effect(func() func() {
			if value.Get() > 1 {
				panic(errors.New(name + " too big"))
			}
			return nil
		})
		return func(Props) Child { return Text(nil, name) }
	})
	onError := func(err error) { caught = append(caught, err.Error()) }
	r := NewTestRenderer(func() Child {
		return Window(Props{"title": "t"},
			ErrorBoundary(Props{"onError": onError, "fallback": func(err error, _ func()) Child { return Text(nil, "mounts: "+err.Error()) }},
				E(badMount, Props{"name": "a"}), E(badMount, Props{"name": "b"})),
			ErrorBoundary(Props{"onError": onError, "fallback": func(err error, _ func()) Child { return Text(nil, "effects: "+err.Error()) }},
				E(watcher, Props{"name": "c"}), E(watcher, Props{"name": "d"})))
	})
	if rec, panicked := capture(func() { r.Render() }); panicked {
		t.Fatalf("a mount error escaped: %v", rec)
	}
	if rec, panicked := capture(func() { value.Set(2) }); panicked {
		t.Fatalf("an effect error escaped: %v", rec)
	}
	doc := string(r.Render())
	expectLog(t, log, "mount a")
	expectLog(t, caught, "mount a", "c too big")
	if !strings.Contains(doc, "mounts: mount a") || !strings.Contains(doc, "effects: c too big") {
		t.Fatalf("no fallbacks in %s", doc)
	}
}

func TestMemoComparesClosuresInPropsByIdentity(t *testing.T) {
	type holder struct{ f func() int }
	closure := func(n int) func() int { return func() int { return n } }
	var picked []int
	row := NewMemo(func(p Props) Child {
		held := p["held"].(holder)
		return Button(Props{"id": "pick", "onClick": func() { picked = append(picked, held.f()) }}, "pick")
	}, nil)
	n := 1
	r := NewTestRenderer(func() Child { return Window(Props{"title": "t"}, E(row, Props{"held": holder{closure(n)}})) })
	r.Render()
	n = 2
	r.Render()
	if err := r.Fire("pick", "onClick"); err != nil {
		t.Fatal(err)
	}
	if fmt.Sprint(picked) != "[2]" {
		t.Fatalf("the memo kept the first render's handler: a click picked %v", picked)
	}
}

func TestEffectThatStartsLoopingGoesToItsOwnerNotTheWriter(t *testing.T) {
	mode := NewSignal(false)
	runs := map[string]int{}
	var caught, reported []string
	looper := NewComponent(func(p Props) Component {
		name := p["name"].(string)
		count := NewSignal(0)
		Effect(func() func() {
			runs[name]++
			if v := count.Get(); mode.Get() {
				count.Set(v + 1)
			}
			return nil
		})
		return func(Props) Child { return Text(nil, name) }
	})
	view := func() Child {
		return Window(Props{"title": "t"},
			ErrorBoundary(Props{
				"onError":  func(err error) { caught = append(caught, err.Error()) },
				"fallback": func(err error, _ func()) Child { return Text(nil, "caught") },
			}, E(looper, Props{"name": "inside"})),
			E(looper, Props{"name": "outside"}))
	}
	_, step, stop := runApp(t, view, Options{OnError: func(source string, err error) { reported = append(reported, source+": "+err.Error()) }})
	defer stop()
	var r any
	panicked := false
	step(func() {
		runs = map[string]int{}
		r, panicked = capture(func() { mode.Set(true) })
	})
	if panicked {
		t.Fatalf("the writer got %v", r)
	}
	const runaway = "tarve: an effect kept changing the signals it reads for 100 runs"
	expectLog(t, caught, runaway)
	expectLog(t, reported, "lifecycle: "+runaway)
	if runs["inside"] != 100 || runs["outside"] != 100 {
		t.Fatalf("the effects ran %v times", runs)
	}
	step(func() { mode.Set(false) })
	if runs["inside"] != 100 || runs["outside"] != 100 {
		t.Fatalf("the stopped effects ran again: %v", runs)
	}
}

// runApp starts view in an app on a test bridge; step runs fn on the app's goroutine, then lets
// the render it queued run, and stop closes the app.
func runApp(t *testing.T, view func() Child, options Options) (a *App, step func(func()), stop func()) {
	t.Helper()
	bridge := &lifecycleBridge{events: make(chan string, 16)}
	a, err := startApp(view, options, bridge)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error)
	go func() { done <- a.Run() }()
	step = func(fn func()) {
		ran := make(chan struct{})
		a.Post(func() { fn(); close(ran) })
		<-ran
		ran = make(chan struct{})
		a.Post(func() { close(ran) })
		<-ran
	}
	stop = func() {
		bridge.events <- `{"type":"closed"}`
		if err := <-done; err != nil {
			t.Fatal(err)
		}
	}
	return a, step, stop
}

func TestErrorBoundaryCatchesRefCallbackPanics(t *testing.T) {
	var log, caught, reported []string
	item := logged(&log)
	view := func() Child {
		return Window(Props{"title": "t"},
			ErrorBoundary(Props{
				"onError":  func(err error) { caught = append(caught, err.Error()) },
				"fallback": func(err error, _ func()) Child { return Text(nil, "ref: "+err.Error()) },
			},
				E(item, Props{"name": "sibling"}),
				Text(Props{"ref": func(e *Element) {
					if e != nil {
						panic(errors.New("ref failed"))
					}
				}}, "with ref")))
	}
	_, step, stop := runApp(t, view, Options{OnError: func(source string, err error) { reported = append(reported, source+": "+err.Error()) }})
	step(func() {})
	expectLog(t, caught, "ref failed")
	expectLog(t, reported)
	expectLog(t, log, "setup sibling", "cleanup sibling")
	stop()
}

func TestAnotherCallbackRefReattaches(t *testing.T) {
	var calls []string
	callback := func(name string) func(*Element) {
		return func(e *Element) {
			if e == nil {
				calls = append(calls, name+" nil")
			} else {
				calls = append(calls, name+" "+e.ID)
			}
		}
	}
	first, second := callback("first"), callback("second")
	ref, label := first, "a"
	view := func() Child { return Window(Props{"title": "t"}, Text(Props{"id": "label", "ref": ref}, label)) }
	a, step, stop := runApp(t, view, Options{})
	step(func() { label = "b"; a.Update() })
	expectLog(t, calls, "first label")
	step(func() { ref = second; a.Update() })
	step(func() { label = "c"; a.Update() })
	expectLog(t, calls, "first label", "first nil", "second label")
	stop()
}

func TestErrorBoundaryInAppReportsUncaught(t *testing.T) {
	var reported []string
	bad := NewComponent(func(Props) Component {
		OnMount(func() func() { panic(errors.New("no boundary")) })
		return func(Props) Child { return Text(nil, "bad") }
	})
	bridge := &lifecycleBridge{events: make(chan string, 4)}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}, E(bad, nil)) }, Options{OnError: func(source string, err error) {
		reported = append(reported, source+": "+err.Error())
	}}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	expectLog(t, reported, "lifecycle: no boundary")
	bridge.events <- `{"type":"closed"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
}
