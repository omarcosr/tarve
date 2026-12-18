package tarve

import (
	"errors"
	"math"
	"runtime"
	"slices"
	"sync"
	"sync/atomic"
	"time"
)

// phaseCapacity is the samples kept per phase, as on the native side.
const phaseCapacity = 600

// phaseSamples is a ring of recent durations with nearest-rank percentiles.
type phaseSamples struct {
	values     [phaseCapacity]float64
	size, next int
}

func (p *phaseSamples) push(d time.Duration) {
	p.values[p.next] = float64(d) / float64(time.Millisecond)
	p.next = (p.next + 1) % phaseCapacity
	if p.size < phaseCapacity {
		p.size++
	}
}

// PhaseSummary is the percentiles, in ms, of a phase's recent samples (@tarve/protocol PhaseSummary).
type PhaseSummary struct {
	Count              int
	P50, P95, P99, Max float64
}

func roundMs(ms float64) float64 { return math.Round(ms*1000) / 1000 }

func (p *phaseSamples) summary() PhaseSummary {
	sorted := slices.Clone(p.values[:p.size])
	slices.Sort(sorted)
	at := func(q float64) float64 {
		if len(sorted) == 0 {
			return 0
		}
		return roundMs(sorted[min(len(sorted), max(1, int(math.Ceil(float64(len(sorted))*q))))-1])
	}
	s := PhaseSummary{Count: len(sorted), P50: at(0.5), P95: at(0.95), P99: at(0.99)}
	if len(sorted) > 0 {
		s.Max = roundMs(sorted[len(sorted)-1])
	}
	return s
}

func (p *phaseSamples) reset() { p.size, p.next = 0, 0 }

// jsPhases are the Go update phases: the view and compile, the diff, the shadow of the native
// tree, the send, and one whole update.
type jsPhases struct {
	mu                                 sync.Mutex
	render, diff, shadow, send, update phaseSamples
}

// AppJSStats are the host's update phases, each a summary in ms (@tarve/core AppJsStats; the
// JavaScript heap is Go's heap here).
type AppJSStats struct {
	Render, Diff, Shadow, Send, Update PhaseSummary
	HeapUsedMb                         float64
}

func (j *jsPhases) summary() AppJSStats {
	var m runtime.MemStats
	runtime.ReadMemStats(&m)
	return AppJSStats{Render: j.render.summary(), Diff: j.diff.summary(), Shadow: j.shadow.summary(), Send: j.send.summary(),
		Update: j.update.summary(), HeapUsedMb: math.Round(float64(m.HeapAlloc)/104857.6) / 10}
}

func (j *jsPhases) reset() {
	for _, p := range []*phaseSamples{&j.render, &j.diff, &j.shadow, &j.send, &j.update} {
		p.reset()
	}
}

// AppStats are where time and memory go (app.stats()): the host's update phases and native's
// snapshot of its frame phases and memory.
type AppStats struct {
	JS     AppJSStats
	Native map[string]any
}

// Stats returns the host's and native's phase percentiles and memory, after a queued render; reset
// clears the samples after reading them. It blocks until native answers, also in a handler.
func (a *App) Stats(reset bool) (AppStats, error) {
	native, err := a.nativeStats(reset)
	if err != nil {
		return AppStats{}, err
	}
	a.jsStats.mu.Lock()
	js := a.jsStats.summary()
	if reset {
		a.jsStats.reset()
	}
	a.jsStats.mu.Unlock()
	return AppStats{JS: js, Native: native}, nil
}

func (a *App) nativeStats(reset bool) (map[string]any, error) {
	ev, err := a.requestAfterRender(S{"type": "stats", "reset": reset}, 10*time.Second)
	if err != nil {
		return nil, err
	}
	if ev["type"] != "stats" {
		err := errors.New("tarve: unexpected native stats response")
		a.reportError("request:stats", err)
		return nil, err
	}
	s, _ := ev["stats"].(map[string]any)
	return s, nil
}

// SyncRequestStats are the synchronous native requests (Layout, TextSelection, TextField
// selection reads): how many, how many got no answer in time, and the time they blocked.
type SyncRequestStats struct {
	Count, TimedOut int
	Total, Max      time.Duration
}

// EventCounts are the native events received since performance was first read, in total and by type.
type EventCounts struct {
	Total  int
	ByType map[string]int
}

// AppPerformance is one window's performance reading (app.performance()).
type AppPerformance struct {
	JS AppJSStats
	// Native is native's frame phases of this window (apply, layout, scene, paint, present, frame,
	// gpu, eventWait), ms percentiles over the last 600 samples.
	Native       map[string]any
	Events       EventCounts
	SyncRequests SyncRequestStats
}

// performanceMonitor backs Performance and OnPerformance over samples the app keeps anyway: event
// counting starts with the first reading, so it costs nothing before.
type performanceMonitor struct {
	mu         sync.Mutex
	counting   atomic.Bool
	events     map[string]int
	total      int
	sync       SyncRequestStats
	stops      []chan struct{}
	disposed   bool
	collecting bool
}

func (p *performanceMonitor) count(kind string) {
	p.mu.Lock()
	p.total++
	p.events[kind]++
	p.mu.Unlock()
}

// timeSync records one synchronous request; answered false counts as timed out.
func (p *performanceMonitor) timeSync(started time.Time, answered bool) {
	elapsed := time.Since(started)
	p.mu.Lock()
	p.sync.Count++
	if !answered {
		p.sync.TimedOut++
	}
	p.sync.Total += elapsed
	if elapsed > p.sync.Max {
		p.sync.Max = elapsed
	}
	p.mu.Unlock()
}

func (p *performanceMonitor) start() {
	p.mu.Lock()
	if p.events == nil {
		p.events = map[string]int{}
	}
	p.mu.Unlock()
	p.counting.Store(true)
}

// Performance reads this window's performance: the host's update and native's frame phase
// percentiles, native events received (counted from the first reading on) and synchronous native
// requests with the time they blocked. The samples Stats(true) clears are left alone. It blocks
// until native answers, also in a handler.
func (a *App) Performance() (AppPerformance, error) {
	a.perf.start()
	native, err := a.nativeStats(false)
	if err != nil {
		return AppPerformance{}, err
	}
	a.jsStats.mu.Lock()
	js := a.jsStats.summary()
	a.jsStats.mu.Unlock()
	phases, _ := native["phases"].(map[string]any)
	a.perf.mu.Lock()
	defer a.perf.mu.Unlock()
	byType := make(map[string]int, len(a.perf.events))
	for k, v := range a.perf.events {
		byType[k] = v
	}
	return AppPerformance{JS: js, Native: phases, Events: EventCounts{Total: a.perf.total, ByType: byType}, SyncRequests: a.perf.sync}, nil
}

// OnPerformance calls listener with Performance every interval (default 1 s, at least 100 ms), on
// the app goroutine, until the returned func is called or the window closes. Readings never overlap.
func (a *App) OnPerformance(listener func(AppPerformance), interval time.Duration) func() {
	if listener == nil {
		panic("tarve: OnPerformance listener must be a function")
	}
	a.perf.mu.Lock()
	if a.perf.disposed {
		a.perf.mu.Unlock()
		return func() {}
	}
	stop := make(chan struct{})
	a.perf.stops = append(a.perf.stops, stop)
	a.perf.mu.Unlock()
	a.perf.start()
	if interval <= 0 {
		interval = time.Second
	}
	interval = max(interval, 100*time.Millisecond)
	go func() {
		ticker := time.NewTicker(interval)
		defer ticker.Stop()
		for {
			select {
			case <-stop:
				return
			case <-ticker.C:
				// A slow native answer does not stack readings: the next tick waits for this one.
				reading, err := a.Performance()
				select {
				case <-stop:
					return
				default:
				}
				if err != nil {
					a.reportError("listener:performance", err)
					continue
				}
				a.Post(func() { a.invoke("performance", "", func() { listener(reading) }) })
			}
		}
	}()
	var once sync.Once
	return func() {
		once.Do(func() {
			a.perf.mu.Lock()
			defer a.perf.mu.Unlock()
			for i, s := range a.perf.stops {
				if s == stop {
					a.perf.stops = append(a.perf.stops[:i:i], a.perf.stops[i+1:]...)
					close(stop)
					return
				}
			}
		})
	}
}

func (p *performanceMonitor) dispose() {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.disposed = true
	for _, s := range p.stops {
		close(s)
	}
	p.stops = nil
}
