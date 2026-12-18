package tarve

import (
	"strconv"
	"testing"
)

func benchView(tick *int) func() Child {
	return rowsView(tick, func(int) Child { return Button(Props{"size": "sm"}, "Open") })
}

// rowsView is the bench scene: 2000 rows of a text and control(i).
func rowsView(tick *int, control func(i int) Child) func() Child {
	return func() Child {
		rows := make([]Child, 2000)
		for i := range rows {
			rows[i] = Row(Props{"key": i, "style": S{"height": 36, "shrink": 0}, "gap": 12},
				Text(Props{"style": S{"flex": 1}}, "Record ", i, ": native layout and text"),
				control(i))
		}
		return Window(Props{"title": "bench", "width": 1024, "height": 760},
			Column(Props{"padding": 16, "gap": 12, "flex": 1},
				Text(nil, "Tick ", *tick),
				Scroll(Props{"id": "list", "flex": 1}, Column(nil, rows))))
	}
}

// BenchmarkUpdate2000Rows is one app update of the bench scene: render, compile, diff and encode.
func BenchmarkUpdate2000Rows(b *testing.B) {
	benchUpdate(b, benchView)
}

// BenchmarkUpdate2000SwitchRows is the bench scene with a Switch in each row.
func BenchmarkUpdate2000SwitchRows(b *testing.B) {
	benchUpdate(b, func(tick *int) func() Child {
		return rowsView(tick, func(i int) Child { return Switch(Props{"checked": i%2 == 0, "label": "On"}) })
	})
}

var benchOptions = []SelectOption{{Value: "a", Label: "A"}, {Value: "b", Label: "B"}, {Value: "c", Label: "C"}}

// BenchmarkUpdate2000SelectRows is the bench scene with a Select in each row.
func BenchmarkUpdate2000SelectRows(b *testing.B) {
	benchUpdate(b, func(tick *int) func() Child {
		return rowsView(tick, func(i int) Child {
			return Select(Props{"id": "sel-" + strconv.Itoa(i), "value": "a", "options": benchOptions})
		})
	})
}

// BenchmarkUpdateSmallTree is one update of a small view: a dozen rows and a Switch.
func BenchmarkUpdateSmallTree(b *testing.B) {
	benchUpdate(b, func(tick *int) func() Child {
		return func() Child {
			kids := []Child{Text(nil, "Tick ", *tick)}
			for i := range 10 {
				kids = append(kids, Row(Props{"key": i, "gap": 8}, Text(nil, "Item ", i), Button(nil, "Go")))
			}
			kids = append(kids, Switch(Props{"checked": true, "label": "S"}))
			return Window(Props{"title": "small"}, Column(Props{"padding": 16, "gap": 8}, kids...))
		}
	})
}

func benchUpdate(b *testing.B, scene func(tick *int) func() Child) {
	tick := 0
	a := newApp(scene(&tick), Options{}, nil)
	tree, _ := a.compileView()
	a.committed, a.observed = tree, a.nativeShadow(tree, nil)
	b.ReportAllocs()
	for b.Loop() {
		tick++
		next, _ := a.compileView()
		a.reconciliationCommand(a.observed, next)
		next.base, next.fresh, next.freshSet = nil, nil, nil
		a.observed = a.nativeShadow(next, a.observed)
		a.committed = next
	}
}

// BenchmarkView2000Rows is building the elements alone (the app's view function).
func BenchmarkView2000Rows(b *testing.B) {
	tick := 0
	view := benchView(&tick)
	b.ReportAllocs()
	for b.Loop() {
		view()
	}
}

// BenchmarkFirstDocument is the first frame's Go side: compile the view and encode the document.
func BenchmarkFirstDocument(b *testing.B) {
	tick := 0
	b.ReportAllocs()
	for b.Loop() {
		a := newApp(benchView(&tick), Options{}, nil)
		tree, _ := a.compileView()
		a.encodeDocument(tree)
	}
}
