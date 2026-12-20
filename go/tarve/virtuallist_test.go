package tarve

import (
	"fmt"
	"testing"
)

// A VirtualList scrolls where its owner scrolls it through a ref (Element.ScrollTo), each time,
// even back to where the last call put it; the offsets an owner applying onScroll a report late
// renders ask native for no scroll.
func TestAVirtualListScrollsOnlyWhereItsOwnerScrollsIt(t *testing.T) {
	for _, variable := range []bool{false, true} {
		list := NewRef[*Element]()
		offset, previous := 0.0, 0.0
		reported := make(chan float64, 8)
		view := func() Child {
			p := Props{"id": "list", "ref": list, "count": 1000, "height": 100, "offset": offset, "overscan": 0,
				"onScroll": func(next, _ float64, _ ScrollInfo) {
					offset, previous = previous, next
					reported <- next
				},
				"renderItem": func(i int) Child { return Text(nil, i) }}
			if variable {
				p["estimatedItemHeight"] = 20
				p["keyForItem"] = func(i int) any { return i }
			} else {
				p["itemHeight"] = 20
			}
			return Window(Props{"title": "t"}, VirtualList(p))
		}
		bridge := &lifecycleBridge{events: make(chan string, 16)}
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
		userScroll := func(to float64) {
			bridge.events <- fmt.Sprintf(`{"type":"scroll","id":"list","offset":%v,"max":19900,"source":"user"}`, to)
			<-reported
		}
		top := 0.0
		for _, to := range []float64{100, 200, 300} {
			userScroll(to)
		}
		onApp(func() {})
		if scrolls := bridge.commands("scrollTo"); len(scrolls) != 0 {
			t.Fatalf("variable %v: an owner a report behind asked to scroll: %v", variable, scrolls)
		}
		onApp(func() { list.Current.ScrollTo(nil, &top, false) })
		userScroll(500)
		onApp(func() { list.Current.ScrollTo(nil, &top, false) })
		scrolls := bridge.commands("scrollTo")
		if len(scrolls) != 2 {
			t.Fatalf("variable %v: Top twice sent %v", variable, scrolls)
		}
		for _, scroll := range scrolls {
			if scroll["id"] != "list" || scroll["y"] != 0.0 {
				t.Fatalf("variable %v: Top twice sent %v", variable, scrolls)
			}
		}
		bridge.events <- `{"type":"closed"}`
		if err := <-done; err != nil {
			t.Fatal(err)
		}
	}
}

// A VirtualList whose owner applies onScroll a report late sends native the same list, at the same
// offset, as one whose owner applies it at once: it asks native for no scroll a prompt owner doesn't.
func TestAVirtualListOwnerAReportLateSendsWhatAPromptOneDoes(t *testing.T) {
	for _, variable := range []bool{false, true} {
		sent := func(reports []float64, late bool) string {
			offset, previous := 0.0, 0.0
			view := func() Child {
				p := Props{"id": "list", "count": 1000, "height": 100, "offset": offset, "overscan": 0,
					"onScroll": func(next, _ float64, _ ScrollInfo) {
						if late {
							offset, previous = previous, next
						} else {
							offset = next
						}
					},
					"renderItem": func(i int) Child { return Text(nil, i) }}
				if variable {
					p["estimatedItemHeight"] = 20
					p["keyForItem"] = func(i int) any { return i }
				} else {
					p["itemHeight"] = 20
				}
				return Window(Props{"title": "t"}, VirtualList(p))
			}
			scope := newRenderScope()
			tree := compileTree(view, false, "auto", scope, true, &Size{400, 300}, nil)
			for _, next := range reports {
				tree.Handlers["list"]["onScroll"].(func(float64, float64, ScrollInfo))(next, 19_900, ScrollInfo{Source: "user"})
				tree = compileTree(view, false, "auto", scope, true, &Size{400, 300}, tree)
			}
			node := tree.Nodes["list"]
			return string(appendValue(nil, node.F["control"])) + string(appendValue(nil, node.F["virtualList"]))
		}
		if late, prompt := sent([]float64{100, 200}, true), sent([]float64{100}, false); late != prompt {
			t.Fatalf("variable %v: an owner a report late at 100 sent %q, a prompt one %q", variable, late, prompt)
		}
	}
}
