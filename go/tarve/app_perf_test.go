package tarve

import (
	"reflect"
	"strings"
	"testing"
	"time"
)

// A handler can read Stats, Performance and Inspect: each renders the update the handler queued,
// then waits for native's answer, which comes in without the app goroutine.
func TestStatsPerformanceAndInspectAnswerAHandler(t *testing.T) {
	answer := func(c map[string]any) string {
		switch c["type"] {
		case "stats":
			return reply(c, map[string]any{"stats": map[string]any{"phases": map[string]any{}}})
		case "inspect":
			return reply(c, map[string]any{"snapshot": map[string]any{"frames": 7}})
		}
		return ""
	}
	label := "before"
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}, Text(Props{"id": "label"}, label)) }, Options{}, answer)
	var statsErr, performanceErr, inspectErr error
	var snapshot map[string]any
	done := make(chan struct{})
	a.Post(func() {
		defer close(done)
		label = "after"
		a.Update()
		_, statsErr = a.Stats(false)
		_, performanceErr = a.Performance()
		snapshot, inspectErr = a.Inspect()
	})
	receive(t, done, "Stats, Performance and Inspect from a handler")
	if statsErr != nil || performanceErr != nil || inspectErr != nil || snapshot["frames"] != 7.0 {
		t.Fatalf("Stats %v, Performance %v, Inspect %v %v", statsErr, performanceErr, inspectErr, snapshot)
	}
	bridge.mu.Lock()
	defer bridge.mu.Unlock()
	rendered, asked := -1, -1
	for i, frame := range bridge.sent {
		if rendered < 0 && strings.Contains(frame, `"after"`) {
			rendered = i
		}
		if asked < 0 && strings.Contains(frame, `"type":"stats"`) {
			asked = i
		}
	}
	if rendered < 0 || asked < rendered {
		t.Fatalf("the queued render (frame %d) did not go before the stats request (frame %d)", rendered, asked)
	}
}

// Performance counts the synchronous requests (Layout, TextSelection…) and the time they held
// up the app; one native does not answer counts as timed out.
func TestPerformanceCountsSynchronousRequests(t *testing.T) {
	answer := func(c map[string]any) string {
		switch c["type"] {
		case "layout":
			return reply(c, map[string]any{"boxes": map[string]any{}})
		case "stats":
			return reply(c, map[string]any{"stats": map[string]any{"phases": map[string]any{}}})
		}
		return ""
	}
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{OnError: func(string, error) {}}, answer)
	onApp(t, a, func() {
		if _, err := a.Layout("x"); err != nil {
			t.Error(err)
		}
		a.TextSelection()
	})
	reading, err := a.Performance()
	if err != nil {
		t.Fatal(err)
	}
	if got := reading.SyncRequests; got.Count != 2 || got.TimedOut != 1 || got.Max < time.Second || got.Total < got.Max {
		t.Fatalf("sync requests %+v, want 2 with 1 timed out after a second", got)
	}
}

// Performance reads native's phases with the stats request and counts the native events that came
// after the first reading, by type; OnPerformance delivers readings until stopped.
func TestPerformanceReadsPhasesAndCountsEvents(t *testing.T) {
	stats := make(chan map[string]any, 8)
	phases := map[string]any{"paint": map[string]any{"count": 2.0, "p50": 1.5}}
	answer := func(c map[string]any) string {
		if c["type"] != "stats" {
			return ""
		}
		select {
		case stats <- withoutRequestID(c):
		default:
		}
		return reply(c, map[string]any{"stats": map[string]any{"phases": phases}})
	}
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	first, err := a.Performance()
	if err != nil || !reflect.DeepEqual(first.Native, phases) {
		t.Fatalf("Performance() = %+v, %v", first, err)
	}
	if got := receive(t, stats, "stats request"); !reflect.DeepEqual(got, map[string]any{"type": "stats", "reset": false}) {
		t.Fatalf("stats request %v", got)
	}
	bridge.events <- `{"type":"windowFocus","focused":true}`
	bridge.events <- `{"type":"windowFocus","focused":false}`
	second, err := a.Performance()
	if err != nil || second.Events.ByType["windowFocus"] != 2 || second.Events.Total < 2 {
		t.Fatalf("second Performance() = %+v, %v", second.Events, err)
	}
	<-stats

	readings := make(chan AppPerformance, 4)
	var stop func()
	onApp(t, a, func() { stop = a.OnPerformance(func(p AppPerformance) { readings <- p }, time.Millisecond) })
	if got := receive(t, readings, "performance reading"); !reflect.DeepEqual(got.Native, phases) {
		t.Fatalf("reading %+v", got)
	}
	stop()
	if !panics(func() { a.OnPerformance(nil, 0) }) {
		t.Fatal("OnPerformance without a listener did not panic")
	}
}
