package tarve

import (
	"errors"
	"slices"
	"strconv"
	"sync"
	"sync/atomic"
)

// Component instances (@tarve/core lifecycle.ts): NewComponent's setup runs once per instance (its
// signals, computeds, effects and lifecycle callbacks) and the Component it returns renders it on
// every render, and ErrorBoundary shows a fallback for the subtree that panicked. An instance is
// identified as a node is: by its place in the tree (keyed items by key) and its component. It
// mounts after the render that first shows it is on screen, and is removed after the render that
// no longer shows it, or shows another component in its place, and when the app closes.

const (
	ownerNew = iota
	ownerMounted
	ownerRemoving
	ownerDisposed
)

// ComponentType is a component with an instance: E(counter, props) with counter from NewComponent.
type ComponentType struct {
	setup func(props Props) Component
}

// NewComponent is @tarve/core component(): setup runs once, when an instance is created, with its
// first props; there it makes its signals, computeds and effects, and registers OnMount and
// OnCleanup. The Component it returns renders the instance, with the current props, on every
// render. Effects and cleanups it registers end when the instance is removed.
func NewComponent(setup func(props Props) Component) *ComponentType {
	return &ComponentType{setup: setup}
}

type boundaryType struct{}

var errorBoundaryType = &boundaryType{}

// ErrorBoundary catches a panic while its children render (a component, its setup), and of their
// effects, OnMount callbacks and ref callbacks after: their subtree is removed (its instances
// disposed) and the "fallback" prop shows in its place, with instances of its own, while the rest
// of the app keeps running. "fallback" is a Child, or a func(err error, reset func()) Child whose
// reset renders the children again; "onError" (func(error)) hears each error it catches. The panics
// the failing subtree raises after the first are absorbed, and what of it has not mounted yet never
// mounts; a panic of the fallback goes to the boundary around it. Panics in event handlers are not
// caught: the tree is unchanged by them, they go to Options.OnError as "event-handler:<event>".
func ErrorBoundary(p Props, kids ...Child) *VNode { return E(errorBoundaryType, p, kids...) }

// componentOwner is one instance (a NewComponent's or an ErrorBoundary) in one render scope.
type componentOwner struct {
	owner
	registry *ownerRegistry
	typ      any
	boundary bool
	key      string
	path     string
	depth    int
	state    int
	mounts   []func() func()
	render   Component
	// start and end are its place in the last compile that held it: its number in tree order, and
	// the last number inside it; live is the commit that last found it rendered.
	start, end, live int
	// failed: an ErrorBoundary showing failure; failures counts what it caught, fallbackOf is the
	// count its last compile rendered the fallback for, and showsFallback is set once a commit put
	// that fallback on screen (its failed children are gone).
	failed        bool
	failure       error
	failures      int
	fallbackOf    int
	showsFallback bool
	props         Props
	// refresh is refreshAsked once Rerender asked it to render again, until it does (no memoized
	// subtree holding it is reused meanwhile), and refreshGone once it is removed. Rerender's func
	// sets it from any goroutine.
	refresh atomic.Int32
}

const (
	refreshNone = iota
	refreshAsked
	refreshGone
)

// reset renders an ErrorBoundary's children again.
func (o *componentOwner) reset() {
	if !o.failed || o.state >= ownerRemoving {
		return
	}
	o.failed, o.failure, o.showsFallback = false, nil, false
	o.registry.forgetMemos(o)
	if o.registry.host != nil {
		o.registry.host.Update()
	}
}

func (o *componentOwner) fail(err any) {
	o.failed, o.failure = true, asError(err)
	o.failures++
}

func (o *componentOwner) catchError(err any) bool {
	if o.state != ownerMounted {
		return false
	}
	// Until its fallback replaces them, its failing children's panics are its own: one is shown, the
	// next ones go nowhere. Once the fallback shows, a panic is the fallback's: it goes up.
	if o.failed {
		return !o.showsFallback
	}
	o.fail(err)
	o.registry.forgetMemos(o)
	o.tellCaught(o.failure)
	if o.registry.host != nil {
		o.registry.host.Update()
	}
	return true
}

func (o *componentOwner) tellCaught(err error) {
	onError, _ := o.props["onError"].(func(error))
	if onError == nil {
		return
	}
	if r, panicked := capture(func() { onError(err) }); panicked {
		handleError(o.owner.parent, r)
	}
}

// failingAbove: a boundary around it caught a panic its fallback does not show yet; its subtree is
// going, it does not mount.
func (o *componentOwner) failingAbove() bool {
	for at := o.owner.parent; at != nil && at.component != nil; at = at.parent {
		if b := at.component; b.failed && !b.showsFallback {
			return true
		}
	}
	return false
}

func (o *componentOwner) mount() {
	mounts := o.mounts
	o.mounts = nil
	for _, fn := range mounts {
		if o.state != ownerMounted || o.failingAbove() {
			return
		}
		var cleanup func()
		if r, panicked := capture(func() { cleanup = runWithOwner(&o.owner, fn) }); panicked {
			handleError(&o.owner, r)
			continue
		}
		if cleanup != nil {
			o.owner.addCleanup(cleanup)
		}
	}
}

type caughtError struct {
	owner *componentOwner
	err   error
}

// ownerRegistry holds the instances of one render scope.
type ownerRegistry struct {
	// owners are keyed by path, and how many instances sit above at the same path (a component
	// rendering another as its root).
	owners map[string]*componentOwner
	// live are the instances not yet disposed.
	live []*componentOwner
	// log are the instances the running compile rendered or reused, in tree order.
	log     []*componentOwner
	counter int
	commits int
	current *componentOwner
	// caught are the errors boundaries caught while rendering, told to their onError at commit.
	caught []caughtError
	root   *owner
	host   *App
	// scope is the render scope they live in: its memos hold subtrees with them.
	scope *renderScope
	// app is host for Rerender's func, read from any goroutine; compiling: a compile began that
	// has not committed or been abandoned; stale counts the instances refreshAsked.
	app       atomic.Pointer[App]
	compiling atomic.Bool
	stale     atomic.Int32
	// refreshed are the instances refreshAsked a compile since the last commit rendered: an
	// abandoned render leaves them refreshAsked again.
	refreshed []*componentOwner
}

// forgetMemos drops the memoized subtrees holding o: an ErrorBoundary that caught or was reset
// renders again.
func (r *ownerRegistry) forgetMemos(o *componentOwner) {
	for path, e := range r.scope.memos {
		if slices.Contains(e.owners, o) {
			delete(r.scope.memos, path)
		}
	}
}

func newOwnerRegistry() *ownerRegistry {
	r := &ownerRegistry{owners: map[string]*componentOwner{}}
	r.root = &owner{catch: func(err any) bool {
		if r.host == nil {
			return false
		}
		r.host.reportError("lifecycle", asError(err))
		return true
	}}
	return r
}

func (s *renderScope) ownerRegistry() *ownerRegistry {
	if s.owners == nil {
		s.owners = newOwnerRegistry()
		s.owners.scope = s
	}
	return s.owners
}

// begin clears what the last compile logged, for one that starts.
func (r *ownerRegistry) begin() {
	r.log = r.log[:0]
	r.counter = 0
	r.caught = r.caught[:0]
	r.current = nil
	r.compiling.Store(true)
}

// renderSet holds the compiles in progress, with component instances or not: apps on different
// goroutines render at once, and ClosestProps reads its own goroutine's compile. One compiling
// alone is sole. One that begins beside another takes its goroutine's id, which costs 2 to 40 µs
// with the stack's depth (runtime.Stack), so only the one that began alone has none.
type renderSet struct {
	mu     sync.Mutex
	active []*compiler
	sole   atomic.Pointer[compiler]
}

var renders renderSet

func (s *renderSet) begin(c *compiler) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if len(s.active) > 0 {
		c.goroutine = goroutineID()
	}
	s.active = append(s.active, c)
	s.settle()
}

func (s *renderSet) end(c *compiler) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.active = slices.DeleteFunc(s.active, func(other *compiler) bool { return other == c })
	s.settle()
}

// settle sets sole after active changed (mu held).
func (s *renderSet) settle() {
	if len(s.active) == 1 {
		s.sole.Store(s.active[0])
	} else {
		s.sole.Store(nil)
	}
}

// rendering is the compile the calling goroutine runs, nil outside any.
func (s *renderSet) rendering() *compiler {
	if c := s.sole.Load(); c != nil {
		return c
	}
	s.mu.Lock()
	compiling := len(s.active) > 0
	s.mu.Unlock()
	if !compiling {
		return nil
	}
	me := goroutineID()
	s.mu.Lock()
	defer s.mu.Unlock()
	var first *compiler
	for _, c := range s.active {
		if c.goroutine == me {
			return c
		}
		if c.goroutine == 0 {
			first = c
		}
	}
	return first
}

// ClosestProps is @tarve/core closestProps: read while a component renders, the props the nearest
// instance of t around it renders with now, the instance rendering included (as DOM closest), or
// nil outside any (in an app with no instance too). It hands a value down a subtree (a context):
// the subtree is the instance's while it renders, so what a panic cuts short, an ErrorBoundary
// recovering it, leaves nothing open. It is a plain read, not a dependency: a Memo reused as it is
// does not read it again, so it sees neither new props nor an instance put around it or taken
// away at its place. An instance whose value changes passes a *Signal (followed by an effect
// calling Rerender's func), and one that comes and goes stays rendered, a prop turning it off.
func ClosestProps(t *ComponentType) Props {
	c := renders.rendering()
	if c == nil || c.owners == nil {
		return nil
	}
	for o := c.owners.current; o != nil; o = o.owner.parent.component {
		if o.typ == t {
			return o.props
		}
	}
	return nil
}

// Rerender is @tarve/core rerender(): called while a component sets up, a func that renders the
// instance again in the app's next render, a Memo holding it included (it compiles again; the
// other memoized subtrees stay as they are). For a render that reads what its props do not carry:
// an effect, or another goroutine, calls it when that changes. Calls before the next render render
// once; after the instance is removed, a call does nothing. A render that panics past every
// boundary leaves the call for the render after it, as do the calls undoing it makes (they start
// no render). Safe from any goroutine.
func Rerender() func() {
	o := currentOwner
	if o == nil || o.component == nil || o.component.state != ownerNew || o.component.boundary {
		panic(errors.New("tarve: Rerender must be called while a component sets up"))
	}
	return o.component.rerender
}

func (o *componentOwner) rerender() {
	r := o.registry
	if o.refresh.CompareAndSwap(refreshNone, refreshAsked) {
		r.stale.Add(1)
	} else if o.refresh.Load() == refreshGone {
		return
	}
	// A compile in progress renders it if it has not reached it yet; else its commit asks again
	// (commit clears compiling before it reads stale).
	if !r.compiling.Load() {
		if a := r.app.Load(); a != nil {
			a.Update()
		}
	}
}

// fresh: o renders; it is no longer refreshAsked.
func (r *ownerRegistry) fresh(o *componentOwner) {
	if r.stale.Load() > 0 && o.refresh.CompareAndSwap(refreshAsked, refreshNone) {
		r.stale.Add(-1)
		r.refreshed = append(r.refreshed, o)
	}
}

func (r *ownerRegistry) currentOwner() *owner {
	if r.current != nil {
		return &r.current.owner
	}
	return r.root
}

// enter returns the instance of typ at path as the compile reaches it: the one it had, or a new one
// in place of none or of another component's (whose setup runs now). It is the current instance
// until exit.
func (r *ownerRegistry) enter(typ any, boundary bool, path string, props Props) (o, above *componentOwner) {
	above = r.current
	parent := r.currentOwner()
	depth := 0
	if above != nil && above.path == path {
		depth = above.depth + 1
	}
	key := path
	if depth > 0 {
		key = path + "\x01" + strconv.Itoa(depth)
	}
	o = r.owners[key]
	created := false
	if o == nil || o.typ != typ || o.state >= ownerRemoving {
		o = &componentOwner{registry: r, typ: typ, boundary: boundary, key: key, path: path, depth: depth, props: props}
		o.owner.parent, o.owner.component = parent, o
		if boundary {
			o.owner.catch = o.catchError
		}
		r.owners[key] = o
		r.live = append(r.live, o)
		created = true
	} else {
		o.owner.parent = parent
		o.props = props
	}
	r.counter++
	o.start, o.end = r.counter, r.counter
	r.log = append(r.log, o)
	r.current = o
	if created && !boundary {
		setup := typ.(*ComponentType).setup
		made := o
		if rec, panicked := capture(func() { made.render = runWithOwner(&made.owner, func() Component { return setup(props) }) }); panicked {
			r.current = above
			panic(rec)
		}
		if made.render == nil {
			r.current = above
			panic(errors.New("tarve: a component's setup must return its render function"))
		}
	}
	// It renders now, as it is.
	r.fresh(o)
	return o, above
}

// exit: o's subtree compiled, the compile is back in the instance around it.
func (r *ownerRegistry) exit(o, above *componentOwner) {
	o.end = r.counter
	r.current = above
}

type ownersMark struct{ log, counter, caught int }

func (r *ownerRegistry) mark() ownersMark { return ownersMark{len(r.log), r.counter, len(r.caught)} }

// rollback forgets the instances a failed subtree rendered: the ones it made are disposed now (their
// panics are the failure's, the boundary's to absorb), the ones it had before are removed at commit
// (or stay if the render fails).
func (r *ownerRegistry) rollback(m ownersMark) {
	var made []*componentOwner
	for _, o := range r.log[m.log:] {
		if o.state == ownerNew {
			made = append(made, o)
		}
	}
	r.log, r.counter, r.caught = r.log[:m.log], m.counter, r.caught[:m.caught]
	if made != nil {
		r.dispose(made, true)
	}
}

func (r *ownerRegistry) caughtWhileRendering(o *componentOwner, err any) {
	o.fail(err)
	r.caught = append(r.caught, caughtError{o, o.failure})
}

// reuse renders a memoized subtree's instances again where it is, hung from the instance around it
// now (under was the one around it before), which it returns.
func (r *ownerRegistry) reuse(owners []*componentOwner, under *owner) *owner {
	parent := r.currentOwner()
	delta := r.counter + 1 - owners[0].start
	for _, o := range owners {
		if o.owner.parent == under {
			o.owner.parent = parent
		}
		o.start += delta
		o.end += delta
		r.log = append(r.log, o)
	}
	r.counter += len(owners)
	return parent
}

// ownersAlive: a memoized subtree may be reused as it is; its instances are all still alive and
// none asked to render again (Rerender).
func ownersAlive(owners []*componentOwner) bool {
	stale := owners[0].registry.stale.Load() > 0
	for _, o := range owners {
		if o.state >= ownerRemoving || stale && o.refresh.Load() == refreshAsked {
			return false
		}
	}
	return true
}

// postOrder: children before their parent, siblings in tree order.
func postOrder(a, b *componentOwner) int {
	if a.end != b.end {
		return a.end - b.end
	}
	return b.start - a.start
}

// dispose removes owners, children before their parents: each one's cleanups run, last registered
// first (what they panic with is dropped when absorbed).
func (r *ownerRegistry) dispose(owners []*componentOwner, absorbed bool) {
	for _, o := range owners {
		o.state = ownerRemoving
	}
	slices.SortStableFunc(owners, postOrder)
	var unhandled any
	failed := false
	for _, o := range owners {
		if r.owners[o.key] == o {
			delete(r.owners, o.key)
		}
		o.mounts, o.render = nil, nil
		if o.refresh.Swap(refreshGone) == refreshAsked {
			r.stale.Add(-1)
		}
		parent := o.owner.parent
		o.owner.runCleanups(func(err any) {
			if absorbed {
				return
			}
			if rec, panicked := capture(func() { handleError(parent, err) }); panicked && !failed {
				failed, unhandled = true, rec
			}
		})
		o.state = ownerDisposed
	}
	r.live = slices.DeleteFunc(r.live, func(o *componentOwner) bool { return o.state == ownerDisposed })
	if failed {
		panic(unhandled)
	}
}

// commit: the render is on screen. The instances it no longer holds are removed (children first),
// between runs (the app attaches its new refs), the errors its boundaries caught reach their
// onError, and the new instances mount (children first, siblings in order).
func (r *ownerRegistry) commit(host *App, between func()) {
	r.host = host
	if host != nil {
		r.app.Store(host)
	}
	r.compiling.Store(false)
	r.refreshed = r.refreshed[:0]
	r.commits++
	commit := r.commits
	var created, removed, fallbacks []*componentOwner
	for _, o := range r.log {
		o.live = commit
		if o.state == ownerNew {
			o.state = ownerMounted
			created = append(created, o)
		}
		if o.failed && o.fallbackOf == o.failures {
			fallbacks = append(fallbacks, o)
		}
	}
	for _, o := range r.live {
		if o.live != commit {
			removed = append(removed, o)
		}
	}
	defer func() {
		for _, o := range fallbacks {
			o.showsFallback = true
		}
		if between != nil {
			between()
		}
		caught := r.caught
		r.caught = nil
		for _, c := range caught {
			c.owner.tellCaught(c.err)
		}
		slices.SortStableFunc(created, postOrder)
		for _, o := range created {
			o.mount()
		}
		// Asked to render again after this render rendered them.
		if host != nil && r.stale.Load() > 0 {
			host.Update()
		}
	}()
	if removed != nil {
		r.dispose(removed, false)
	}
}

// abandon: a render failed; the instances it made go (their setups' cleanups run), the others stay.
func (r *ownerRegistry) abandon() {
	var made []*componentOwner
	for _, o := range r.live {
		if o.state == ownerNew {
			made = append(made, o)
		}
	}
	// What a boundary caught in it never showed: the next render tries its children again.
	for _, c := range r.caught {
		c.owner.failed, c.owner.failure = false, nil
		r.forgetMemos(c.owner)
	}
	// What it rendered for Rerender never showed: the next render renders them again.
	for _, o := range r.refreshed {
		if o.state == ownerMounted && o.refresh.CompareAndSwap(refreshNone, refreshAsked) {
			r.stale.Add(1)
		}
	}
	r.refreshed = r.refreshed[:0]
	r.log, r.caught, r.current = r.log[:0], nil, nil
	if made == nil {
		r.compiling.Store(false)
		return
	}
	defer func() {
		// While it is compiling, what their cleanups ask Rerender for waits for the next render:
		// they undo the failed render, which asking for one now would render, and fail, again.
		r.compiling.Store(false)
		// An instance the failed render replaced is the one at its place again.
		for _, o := range r.live {
			if _, ok := r.owners[o.key]; !ok {
				r.owners[o.key] = o
			}
		}
	}()
	r.dispose(made, false)
}

// disposeOwners: the app closed; every instance of the scope is removed, children first.
func (s *renderScope) disposeOwners() {
	r := s.owners
	if r == nil {
		return
	}
	s.owners = nil
	r.log = nil
	if len(r.live) > 0 {
		r.dispose(slices.Clone(r.live), false)
	}
}

// OnMount registers fn to run once the instance setting up is on screen: after the render that
// first shows it, once its children mounted and its refs are set. A function it returns runs when
// the instance is removed.
func OnMount(fn func() func()) {
	o := currentOwner
	if o == nil || o.component == nil || o.component.state != ownerNew || o.component.boundary {
		panic(errors.New("tarve: OnMount must be called while a component sets up"))
	}
	o.component.mounts = append(o.component.mounts, fn)
}

// Expose hands handle to ref (a *Ref or a func taking it) while the instance setting up is mounted:
// a component handing over its own handle through its "ref" prop.
func Expose(ref any, handle any) {
	if ref == nil {
		return
	}
	OnMount(func() func() {
		attachRef(ref, handle)
		return func() { detachRef(ref, handle) }
	})
}

func (c *compiler) ownerRegistry() *ownerRegistry {
	if c.owners == nil {
		c.owners = c.scope.ownerRegistry()
		c.owners.begin()
	}
	return c.owners
}

func (c *compiler) visitOwned(t *ComponentType, props Props, path, group string, out []*NNode) []*NNode {
	r := c.ownerRegistry()
	o, above := r.enter(t, false, path, props)
	defer r.exit(o, above)
	return c.visit(o.render(props), path, group, out)
}

func (c *compiler) visitBoundary(props Props, path, group string, out []*NNode) []*NNode {
	r := c.ownerRegistry()
	o, above := r.enter(errorBoundaryType, true, path, props)
	defer r.exit(o, above)
	if !o.failed {
		if kids, ok := c.boundaryChildren(r, o, props["children"], path, group); ok {
			return append(out, kids...)
		}
	}
	var fallback Child
	switch f := props["fallback"].(type) {
	case func(error, func()) Child:
		fallback = f(o.failure, o.reset)
	case func(error, func()) *VNode:
		fallback = f(o.failure, o.reset)
	case func(error) Child:
		fallback = f(o.failure)
	case func(error) *VNode:
		fallback = f(o.failure)
	default:
		fallback = f
	}
	o.fallbackOf = o.failures
	// The fallback has a place of its own: its instances and nodes are never the children's.
	return c.visit(fallback, path+"/fallback", group, out)
}

// compileMark is what an ErrorBoundary's children may register before they panic.
type compileMark struct {
	idLog, order, fresh, memoSeen int
	window                        S
	theme                         *Theme
	t                             *tables
	font                          *interned
	focusRing                     S
	initialFont                   map[string]any
	pos                           *position
}

func (c *compiler) boundaryChildren(r *ownerRegistry, o *componentOwner, children Child, path, group string) (kids []*NNode, ok bool) {
	m := compileMark{len(c.idLog), len(c.order), len(c.fresh), len(c.memoSeenLog), c.window, c.theme, c.t, c.font, c.focusRing, c.initialFont, c.pos}
	owners := r.mark()
	// The id log lists what the children claimed, as it does for a memo.
	c.memoDepth++
	defer func() {
		c.memoDepth--
		if rec := recover(); rec != nil {
			c.rollback(m)
			r.rollback(owners)
			r.caughtWhileRendering(o, rec)
			kids, ok = nil, false
		}
	}()
	return c.visit(children, path, group, nil), true
}

// rollback forgets what compiling since m registered: ids, nodes, handlers and media.
func (c *compiler) rollback(m compileMark) {
	for _, id := range c.idLog[m.idLog:] {
		delete(c.nodes, id)
		delete(c.handlers, id)
		delete(c.media, id)
	}
	c.idLog = c.idLog[:m.idLog]
	c.order = c.order[:m.order]
	c.fresh = c.fresh[:m.fresh]
	for _, p := range c.memoSeenLog[m.memoSeen:] {
		delete(c.memoSeen, p)
	}
	c.memoSeenLog = c.memoSeenLog[:m.memoSeen]
	c.window, c.theme, c.t, c.font, c.focusRing, c.initialFont, c.pos = m.window, m.theme, m.t, m.font, m.focusRing, m.initialFont, m.pos
}
