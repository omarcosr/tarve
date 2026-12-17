package tarve

import (
	"errors"
	"fmt"
	"slices"
)

// Signals, computeds and effects (@tarve/core signal.ts): reactive state for the app's own logic.
// A Go view is not bound to signals node by node: it renders again on Update, so an effect that
// should show a change calls Update (or the view reads the signals when it renders). Like every
// other part of a view, they are used on the app's goroutine (Post from the others).

var (
	batchDepth int
	// pendingSignals changed during the running batch, each once, in the order they first changed.
	pendingSignals []notifier
	// tracking is the computed or effect running, which records each signal it reads.
	tracking *computation
	// changes is bumped by every change: a computed read again after none needs no check of its sources.
	changes uint64
	// currentOwner is what effects and OnCleanup register with now.
	currentOwner *owner
	effectQueue  []*effectNode
	flushing     bool
)

// effectRounds is how many rounds of effects one change may cause (effects whose writes queue more
// effects): more means effects that keep changing what they read, which would otherwise never end.
const effectRounds = 100

type notifier interface {
	notify()
	unqueue()
}

// source is what a computation reads: a Signal or a Computed.
type source interface {
	observe(c *computation)
	unobserve(c *computation)
	// current is what a computation compares with what it read: the value now (a computed's
	// brought up to date), or the failure of a computed whose computation panicked.
	current() any
}

// fewSources: up to this many sources a run's are told apart by searching them; past it, by a map.
const fewSources = 16

// Signal is @tarve/core signal(): a value that the computeds and effects reading it follow.
type Signal[T any] struct {
	value     T
	observers []*computation
	queued    bool
}

func NewSignal[T any](value T) *Signal[T] { return &Signal[T]{value: value} }

// Get returns the value; read by a running computed or effect, it becomes a dependency of it.
func (s *Signal[T]) Get() T {
	if tracking != nil {
		tracking.read(s, s.value)
	}
	return s.value
}

// Peek returns the value without making it a dependency.
func (s *Signal[T]) Peek() T { return s.value }

// Set changes the value (an equal one, as Object.is compares, changes nothing); the effects that
// read it run again once the change, or the Batch around it, ends.
func (s *Signal[T]) Set(value T) {
	if same(any(value), any(s.value)) {
		return
	}
	s.value = value
	changes++
	if batchDepth > 0 {
		if !s.queued {
			s.queued = true
			pendingSignals = append(pendingSignals, s)
		}
		return
	}
	s.notify()
	if len(effectQueue) > 0 {
		flushEffects()
	}
}

func (s *Signal[T]) notify() {
	s.queued = false
	for _, o := range s.observers {
		o.stale()
	}
}

func (s *Signal[T]) observe(c *computation) {
	if !slices.Contains(s.observers, c) {
		s.observers = append(s.observers, c)
	}
}

func (s *Signal[T]) unobserve(c *computation) {
	if i := slices.Index(s.observers, c); i >= 0 {
		s.observers = slices.Delete(s.observers, i, i+1)
	}
}

func (s *Signal[T]) current() any { return s.value }

// Batch runs fn, then tells each signal's readers it changed once; effects run after that.
func Batch(fn func()) {
	batchDepth++
	defer func() {
		batchDepth--
		if batchDepth == 0 {
			endBatch()
		}
	}()
	fn()
}

func endBatch() {
	changed := pendingSignals
	pendingSignals = nil
	defer func() {
		if len(effectQueue) > 0 {
			flushEffects()
		}
	}()
	for i, s := range changed {
		if r, panicked := capture(s.notify); panicked {
			for _, rest := range changed[i+1:] {
				rest.unqueue()
			}
			panic(r)
		}
	}
}

func (s *Signal[T]) unqueue() { s.queued = false }

// Untrack runs fn without making what it reads a dependency of the running computed or effect.
func Untrack[T any](fn func() T) T {
	outer := tracking
	tracking = nil
	defer func() { tracking = outer }()
	return fn()
}

// owner is what owns effects and cleanups: a component instance (lifecycle.go), an effect's run,
// or an app's root. Its cleanups run last first when it is disposed.
type owner struct {
	parent   *owner
	cleanups []func()
	// catch takes an error of this owner or one below it: true when it handled it.
	catch func(err any) bool
	// component is the instance this owner is, if it is one.
	component *componentOwner
}

func (o *owner) addCleanup(fn func()) { o.cleanups = append(o.cleanups, fn) }

// runCleanups runs the cleanups last first; one that panics goes to failed and the rest still run.
func (o *owner) runCleanups(failed func(any)) {
	cleanups := o.cleanups
	o.cleanups = nil
	for i := len(cleanups) - 1; i >= 0; i-- {
		if r, panicked := capture(cleanups[i]); panicked {
			failed(r)
		}
	}
}

// capture runs fn and returns what it panicked with.
func capture(fn func()) (recovered any, panicked bool) {
	defer func() {
		if r := recover(); r != nil {
			recovered, panicked = r, true
		}
	}()
	fn()
	return nil, false
}

// runWithOwner runs fn with o current and nothing tracking its reads.
func runWithOwner[T any](o *owner, fn func() T) T {
	outerOwner, outerTracking := currentOwner, tracking
	currentOwner, tracking = o, nil
	defer func() { currentOwner, tracking = outerOwner, outerTracking }()
	return fn()
}

// handleError passes err to the nearest owner from o up that handles it; it panics with err when none does.
func handleError(o *owner, err any) {
	for at := o; at != nil; at = at.parent {
		if at.catch != nil && at.catch(err) {
			return
		}
	}
	panic(err)
}

// asError is what an ErrorBoundary and the app's OnError get for a recovered panic.
func asError(r any) error {
	if err, ok := r.(error); ok {
		return err
	}
	return fmt.Errorf("%v", r)
}

// OnCleanup registers fn with the running effect (it runs before the effect runs again and when it
// is disposed) or the component setting up (it runs when the component is removed).
func OnCleanup(fn func()) {
	if currentOwner == nil {
		panic(errors.New("tarve: OnCleanup must be called while an effect runs or a component sets up"))
	}
	currentOwner.addCleanup(fn)
}

// computation is what a computed or effect read last time, with the values it read, in order: it
// is stale only when one of them now holds another value, so a change that comes back, or a
// computed that recomputes to the same value, runs nothing downstream.
type computation struct {
	sources    []source
	values     []any
	next       []source
	nextValues []any
	// nextSet is next once it holds more than a few.
	nextSet    map[source]struct{}
	subscribed bool
	stale      func()
}

func (c *computation) read(s source, value any) {
	// A source read twice keeps its first value: what the run saw first decides.
	if c.nextSet != nil {
		if _, seen := c.nextSet[s]; seen {
			return
		}
		c.nextSet[s] = struct{}{}
	} else if slices.Contains(c.next, s) {
		return
	} else if len(c.next) == fewSources {
		c.nextSet = make(map[source]struct{}, 2*fewSources)
		for _, seen := range c.next {
			c.nextSet[seen] = struct{}{}
		}
		c.nextSet[s] = struct{}{}
	}
	c.next = append(c.next, s)
	c.nextValues = append(c.nextValues, value)
}

func (c *computation) sourcesChanged() bool {
	for i, s := range c.sources {
		if !same(s.current(), c.values[i]) {
			return true
		}
	}
	return false
}

// track runs fn recording what it reads, then subscribes to the new sources and drops the old.
func (c *computation) track(fn func(), o *owner) {
	outerTracking, outerOwner := tracking, currentOwner
	c.next, c.nextValues = []source{}, []any{}
	tracking, currentOwner = c, o
	defer func() {
		tracking, currentOwner = outerTracking, outerOwner
		previous, next, seen := c.sources, c.next, c.nextSet
		c.sources, c.values = next, c.nextValues
		c.next, c.nextValues, c.nextSet = nil, nil, nil
		if !c.subscribed {
			return
		}
		if seen == nil && len(previous) <= fewSources {
			for _, s := range previous {
				if !slices.Contains(next, s) {
					s.unobserve(c)
				}
			}
			for _, s := range next {
				if !slices.Contains(previous, s) {
					s.observe(c)
				}
			}
			return
		}
		if seen == nil {
			seen = make(map[source]struct{}, len(next))
			for _, s := range next {
				seen[s] = struct{}{}
			}
		}
		had := make(map[source]struct{}, len(previous))
		for _, s := range previous {
			had[s] = struct{}{}
			if _, kept := seen[s]; !kept {
				s.unobserve(c)
			}
		}
		for _, s := range next {
			if _, ok := had[s]; !ok {
				s.observe(c)
			}
		}
	}()
	fn()
}

func (c *computation) subscribe() {
	if c.subscribed {
		return
	}
	c.subscribed = true
	for _, s := range c.sources {
		s.observe(c)
	}
}

func (c *computation) unsubscribe() {
	if !c.subscribed {
		return
	}
	c.subscribed = false
	for _, s := range c.sources {
		s.unobserve(c)
	}
}

// Computed is @tarve/core computed(): a value derived from signals, computed on first read and
// cached until a signal it read holds another value; its dependencies are what its last
// computation read. Computeds and effects read it as they read a signal.
type Computed[T any] struct {
	computation
	compute func() T
	value   T
	has     bool
	// failure is what the last computation panicked with: the same until it computes again, so
	// readers see no change.
	failure *computedFailure
	// checked is `changes` when the value was last known current.
	checked uint64
	running bool
	// told: its observers were told it may have changed, and none read it since.
	told      bool
	observers []*computation
	// own owns what a computation makes (effects, OnCleanup), cleaned up before the next; adopted:
	// its cleanups run when the owner it was made under is disposed too.
	own     owner
	adopted bool
}

type computedFailure struct{ recovered any }

func NewComputed[T any](compute func() T) *Computed[T] {
	c := &Computed[T]{compute: compute}
	c.stale = c.markStale
	c.own.parent = currentOwner
	return c
}

// Get returns the value, computed again first if a signal it read changed; a panic of the
// computation is panicked again to each reader until one changes.
func (c *Computed[T]) Get() T {
	c.refresh()
	if tracking != nil {
		tracking.read(c, c.state())
	}
	if c.failure != nil {
		panic(c.failure.recovered)
	}
	return c.value
}

// Peek returns the value, brought up to date, without making it a dependency.
func (c *Computed[T]) Peek() T {
	c.refresh()
	if c.failure != nil {
		panic(c.failure.recovered)
	}
	return c.value
}

func (c *Computed[T]) state() any {
	if c.failure != nil {
		return c.failure
	}
	return any(c.value)
}

func (c *Computed[T]) markStale() {
	if c.told {
		return
	}
	c.told = true
	for _, o := range c.observers {
		o.stale()
	}
}

func (c *Computed[T]) refresh() {
	if c.running {
		panic(errors.New("tarve: a computed read itself while computing"))
	}
	c.told = false
	if c.has && c.checked == changes {
		return
	}
	if c.has && !c.sourcesChanged() {
		c.checked = changes
		return
	}
	c.checked = changes
	c.running = true
	defer func() { c.running = false }()
	var value T
	r, panicked := capture(func() {
		// What the last computation made ends before the next.
		cleanUp(&c.own)
		c.track(func() { value = c.compute() }, &c.own)
	})
	if !c.adopted && c.own.parent != nil && len(c.own.cleanups) > 0 {
		c.adopted = true
		c.own.parent.addCleanup(func() { cleanUp(&c.own) })
	}
	c.has = true
	c.value, c.failure = value, nil
	if panicked {
		c.failure = &computedFailure{r}
	}
}

func (c *Computed[T]) observe(o *computation) {
	first := len(c.observers) == 0
	if !slices.Contains(c.observers, o) {
		c.observers = append(c.observers, o)
	}
	if !first {
		return
	}
	c.refresh()
	c.subscribe()
}

func (c *Computed[T]) unobserve(o *computation) {
	i := slices.Index(c.observers, o)
	if i < 0 {
		return
	}
	c.observers = slices.Delete(c.observers, i, i+1)
	if len(c.observers) == 0 {
		c.unsubscribe()
	}
}

func (c *Computed[T]) current() any {
	c.refresh()
	return c.state()
}

type effectNode struct {
	computation
	fn       func() func()
	ran      bool
	queued   bool
	disposed bool
	running  bool
	// run owns what a run registers: its returned cleanup, OnCleanup calls and nested effects.
	run *owner
}

func (e *effectNode) markStale() {
	if e.queued || e.disposed {
		return
	}
	e.queued = true
	effectQueue = append(effectQueue, e)
}

// execute runs the effect when a source changed, and again right after a run that changed what it
// read (its own writes, or what it called wrote), the first run as every later one.
func (e *effectNode) execute() {
	if e.disposed || e.running || (e.ran && !e.sourcesChanged()) {
		return
	}
	for run := 1; ; run++ {
		cleanUp(e.run)
		e.ran = true
		if e.runOnce() {
			return
		}
		e.subscribe()
		if !e.sourcesChanged() {
			return
		}
		if run == effectRounds {
			// Disposed, its own last write (which queued it again) runs nothing more.
			e.dispose()
			panic(fmt.Errorf("tarve: an effect kept changing the signals it reads for %d runs", effectRounds))
		}
	}
}

// runOnce runs fn once; true when the effect was disposed while it ran, and what the run
// registered after that has ended.
func (e *effectNode) runOnce() (disposed bool) {
	e.running = true
	defer func() {
		e.running = false
		if e.disposed {
			cleanUp(e.run)
		}
	}()
	var cleanup func()
	e.track(func() { cleanup = e.fn() }, e.run)
	if cleanup != nil {
		e.run.addCleanup(cleanup)
	}
	return e.disposed
}

func (e *effectNode) dispose() {
	if e.disposed {
		return
	}
	e.disposed = true
	e.unsubscribe()
	cleanUp(e.run)
}

// cleanUp runs o's cleanups; one that panics goes to the owners above, and panics again to the
// caller once all ran when none handles it.
func cleanUp(o *owner) {
	var unhandled any
	failed := false
	o.runCleanups(func(err any) {
		if r, panicked := capture(func() { handleError(o.parent, err) }); panicked && !failed {
			failed, unhandled = true, r
		}
	})
	if failed {
		panic(unhandled)
	}
}

func flushEffects() {
	if flushing {
		return
	}
	flushing = true
	var unhandled any
	failed := false
	func() {
		defer func() { flushing = false }()
		for round := 0; len(effectQueue) > 0; round++ {
			queue := effectQueue
			effectQueue = nil
			if round == effectRounds {
				for _, e := range queue {
					e.queued = false
				}
				panic(fmt.Errorf("tarve: effects kept changing the signals they read for %d rounds", effectRounds))
			}
			for _, e := range queue {
				e.queued = false
				if r, panicked := capture(e.execute); panicked {
					if passed, unhandledPanic := capture(func() { handleError(e.run.parent, r) }); unhandledPanic && !failed {
						failed, unhandled = true, passed
					}
				}
			}
		}
	}()
	if failed {
		panic(unhandled)
	}
}

// Effect runs fn now and again each time a signal it read holds another value (once per change or
// Batch, after computeds settle). What it reads this run is what it depends on next; a run that
// changes a signal it read (it sets it) runs it again right after, until what it read holds still,
// at most 100 runs (as Preact and Solid), then it is disposed and panics like a run that panics. A
// function it returns, and OnCleanup inside it, run before the next run and on dispose. Created
// while a component sets up, inside another effect or while a computed computes, it is disposed
// with that (the computed's next computation); the returned function disposes it sooner.
//
// A panic of a later run goes to the nearest ErrorBoundary around its component, else to the
// app's OnError; one of the first run panics here (in the component's setup).
func Effect(fn func() func()) (dispose func()) {
	return createEffect(fn, currentOwner)
}

func createEffect(fn func() func(), parent *owner) func() {
	e := &effectNode{fn: fn, run: &owner{parent: parent}}
	e.stale = e.markStale
	if r, panicked := capture(e.execute); panicked {
		e.dispose()
		panic(r)
	}
	if parent != nil {
		parent.addCleanup(e.dispose)
	}
	return e.dispose
}
