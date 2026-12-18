package tarve

import (
	"errors"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"sort"
	"strings"
	"sync"
	"time"
	"unicode/utf16"
)

// The system's state an app follows (power, battery, network, memory pressure, the locale, the
// monitors) and what it asks of the system (start at login, keeping it awake), as in the
// TypeScript API (app.onPowerChange, app.setStartAtLogin, app.keepAwake…). Native follows a topic
// only while a listener is subscribed: an app that listens to none has no watch running for it.

// PowerState is on battery or on AC: OnBattery nil where the system does not tell. Supported is
// false (with Error) where the platform has no such source.
type PowerState struct {
	Supported bool
	OnBattery *bool
	Error     string
}

// PowerChange is a power state change; Event is "suspend" when the system is about to suspend and
// "resume" once it resumed, "" for a change of power source.
type PowerChange struct {
	PowerState
	Event string
}

// BatteryStatus is the battery as the DOM Battery Status API has it: Level 0–1, Charging while on
// external power, ChargingTime seconds until full (0 when full), DischargingTime seconds until
// empty; nil where the system has no estimate. Present is false without a battery.
type BatteryStatus struct {
	Supported, Present            bool
	Level                         *float64
	Charging                      bool
	ChargingTime, DischargingTime *float64
	Error                         string
}

// NetworkStatus says whether the system reports internet access, and whether the connection costs
// by use (Metered nil where the system does not tell).
type NetworkStatus struct {
	Supported, Online bool
	Metered           *bool
	Error             string
}

// MemoryPressure says whether memory is low now.
type MemoryPressure struct {
	Supported, Low bool
	Error          string
}

// SystemLocale is the user's languages (preferred first) and regional formats, as BCP 47 tags:
// FormatLocale is the locale the formats follow, Region the user's country ("" where unknown).
// The patterns are the system's, with the user's own changes, in Unicode (CLDR) date pattern
// syntax; LongDate is "" where the system has none (Linux). FirstDayOfWeek: 1 Monday … 7 Sunday.
type SystemLocale struct {
	Supported                                bool
	Languages                                []string
	FormatLocale, Region                     string
	ShortDate, LongDate, ShortTime, LongTime string
	Hour12                                   bool
	FirstDayOfWeek                           int
	DecimalSeparator, GroupSeparator         string
	Currency, CurrencySymbol                 string
	Error                                    string
}

// ScreenInfo is a monitor in physical screen px; WorkArea leaves out the taskbar and docked bars.
type ScreenInfo struct {
	Name                string
	X, Y, Width, Height float64
	WorkArea            struct{ X, Y, Width, Height float64 }
	Scale               float64
	Primary             bool
}

// StartAtLoginOptions names the entry and what it runs. ID is the Windows Run value (the one the
// setup writes, named by the app id) or the Linux autostart file <ID>.desktop (the name the
// packages give the desktop entry); default Options.AppIdentity.ID, else on Windows what the setup
// derives from AppIdentity.Name or, without one, from the executable's name (acme-notes.exe:
// acmenotes), else the executable's name. The setup names the Run value after package.json's
// appId, else its name: an app whose package.json sets either needs an AppIdentity with the same
// ID (appId) or Name (name) to find that value. Args are what the app starts with; Command, when
// not nil, replaces the executable and must name what runs.
type StartAtLoginOptions struct {
	ID      string
	Args    []string
	Command []string
}

// StartAtLoginResult says whether the system starts the app at sign-in now; Error when the
// change asked for could not be made. Supported is false on macOS.
type StartAtLoginResult struct {
	Supported, Enabled bool
	Error              string
}

// KeepAwakeOptions: Display keeps the screen on too; Reason is shown where the system lists what
// keeps it awake (Linux inhibitors).
type KeepAwakeOptions struct {
	Display bool
	Reason  string
}

// KeepAwakeResult is native's answer to a change of the holds.
type KeepAwakeResult struct {
	Supported bool
	Error     string
}

// KeepAwakeHold is a hold on the system staying awake; every hold counts until its Release.
type KeepAwakeHold struct {
	app      *App
	options  KeepAwakeOptions
	released bool
}

// systemState is an App's follows and keep-awake holds.
type systemState struct {
	mu        sync.Mutex
	listeners map[string][]*systemListener
	// last is the state of each topic native follows (with or without listeners: native reports a
	// state only when it changes, so a listener added back before native stops gets it from here).
	last    map[string]any
	screens []*systemListener
	watched []string
	queued  bool
	holds   []*KeepAwakeHold
	// awakeTurn lets one keep-awake sync at a time compute the holds' union and send it, so the
	// union computed last reaches native last.
	awakeTurn chan struct{}
}

type systemListener struct{ fn func(any) }

func boolPtr(v any) *bool {
	b, ok := v.(bool)
	if !ok {
		return nil
	}
	return &b
}

func numPtr(v any) *float64 {
	f, ok := num(v)
	if !ok {
		return nil
	}
	return &f
}

func errorText(ev map[string]any) string {
	if !truthy(ev["supported"]) {
		if s, _ := ev["error"].(string); s != "" {
			return s
		}
		return "not supported"
	}
	return ""
}

func strs(v any) []string {
	list, _ := v.([]any)
	out := make([]string, 0, len(list))
	for _, item := range list {
		if s, ok := item.(string); ok {
			out = append(out, s)
		}
	}
	return out
}

// systemValue is a topic event's public value, with its topic; "" for an event of no topic.
func systemValue(ev map[string]any) (string, any) {
	supported := ev["supported"] == true
	str := func(k string) string { s, _ := ev[k].(string); return s }
	switch ev["type"] {
	case "power":
		state := PowerState{Supported: supported, Error: errorText(ev)}
		if supported {
			state.OnBattery = boolPtr(ev["onBattery"])
		}
		return "power", state
	case "battery":
		state := BatteryStatus{Supported: supported, Error: errorText(ev)}
		if supported {
			state.Present, state.Charging = ev["present"] == true, ev["charging"] == true
			state.Level, state.ChargingTime, state.DischargingTime = numPtr(ev["level"]), numPtr(ev["chargingTime"]), numPtr(ev["dischargingTime"])
		}
		return "battery", state
	case "network":
		state := NetworkStatus{Supported: supported, Error: errorText(ev)}
		if supported {
			state.Online, state.Metered = ev["online"] == true, boolPtr(ev["metered"])
		}
		return "network", state
	case "memoryPressure":
		return "memory", MemoryPressure{Supported: supported, Low: supported && ev["low"] == true, Error: errorText(ev)}
	case "locale":
		state := SystemLocale{Supported: supported, Error: errorText(ev)}
		if supported {
			state.Languages, state.FormatLocale, state.Region = strs(ev["languages"]), str("formatLocale"), str("region")
			state.ShortDate, state.LongDate, state.ShortTime, state.LongTime = str("shortDate"), str("longDate"), str("shortTime"), str("longTime")
			state.Hour12, state.FirstDayOfWeek = ev["hour12"] == true, int(fnum(ev["firstDayOfWeek"]))
			state.DecimalSeparator, state.GroupSeparator = str("decimalSeparator"), str("groupSeparator")
			state.Currency, state.CurrencySymbol = str("currency"), str("currencySymbol")
		}
		return "locale", state
	}
	return "", nil
}

func screenList(v any) []ScreenInfo {
	list, _ := v.([]any)
	out := make([]ScreenInfo, 0, len(list))
	for _, item := range list {
		m, _ := asMap(item)
		s := ScreenInfo{X: fnum(m["x"]), Y: fnum(m["y"]), Width: fnum(m["width"]), Height: fnum(m["height"]), Scale: fnum(m["scale"]), Primary: m["primary"] == true}
		s.Name, _ = m["name"].(string)
		if w, ok := asMap(m["workArea"]); ok {
			s.WorkArea.X, s.WorkArea.Y, s.WorkArea.Width, s.WorkArea.Height = fnum(w["x"]), fnum(w["y"]), fnum(w["width"]), fnum(w["height"])
		}
		out = append(out, s)
	}
	return out
}

// subscribe adds a topic listener; a new one of a topic already followed gets its last state.
func (a *App) subscribe(topic string, fn func(any)) func() {
	s := &a.system
	entry := &systemListener{fn: fn}
	s.mu.Lock()
	if s.listeners == nil {
		s.listeners, s.last = map[string][]*systemListener{}, map[string]any{}
	}
	if topic == "screens" {
		s.screens = append(s.screens, entry)
	} else {
		s.listeners[topic] = append(s.listeners[topic], entry)
	}
	last, known := s.last[topic]
	s.mu.Unlock()
	if known {
		a.Post(func() {
			if a.systemListening(topic, entry) {
				fn(last)
			}
		})
	}
	a.syncSystemWatch()
	return func() {
		s.mu.Lock()
		remove := func(list []*systemListener) []*systemListener {
			for i, l := range list {
				if l == entry {
					return append(list[:i:i], list[i+1:]...)
				}
			}
			return list
		}
		if topic == "screens" {
			s.screens = remove(s.screens)
		} else {
			s.listeners[topic] = remove(s.listeners[topic])
		}
		s.mu.Unlock()
		a.syncSystemWatch()
	}
}

func (a *App) systemListening(topic string, entry *systemListener) bool {
	a.system.mu.Lock()
	defer a.system.mu.Unlock()
	list := a.system.listeners[topic]
	if topic == "screens" {
		list = a.system.screens
	}
	for _, l := range list {
		if l == entry {
			return true
		}
	}
	return false
}

// syncSystemWatch tells native the topics with listeners, once per burst of changes, from the
// app's goroutine (the native window has started by then).
func (a *App) syncSystemWatch() {
	s := &a.system
	s.mu.Lock()
	if s.queued {
		s.mu.Unlock()
		return
	}
	s.queued = true
	s.mu.Unlock()
	a.Post(func() {
		s.mu.Lock()
		s.queued = false
		topics := []string{}
		for topic, list := range s.listeners {
			if len(list) > 0 {
				topics = append(topics, topic)
			}
		}
		if len(s.screens) > 0 {
			topics = append(topics, "screens")
		}
		sort.Strings(topics)
		changed := !slices.Equal(topics, s.watched)
		if changed {
			s.watched = topics
			// A topic native stops following reports afresh once followed again.
			for topic := range s.last {
				if !slices.Contains(topics, topic) {
					delete(s.last, topic)
				}
			}
		}
		s.mu.Unlock()
		if changed {
			list := make([]any, len(topics))
			for i, t := range topics {
				list[i] = t
			}
			a.sendInternal(S{"type": "systemWatch", "topics": list})
		}
	})
}

// systemEvent delivers a followed topic's event (not an answer to a read) to its listeners.
func (a *App) systemEvent(ev map[string]any) {
	if _, answer := ev["requestId"]; answer {
		return
	}
	s := &a.system
	if ev["type"] == "screensChange" {
		s.mu.Lock()
		list := append([]*systemListener{}, s.screens...)
		s.mu.Unlock()
		screens := screenList(ev["screens"])
		for _, l := range list {
			a.invoke("screensChange", "", func() { l.fn(screens) })
		}
		return
	}
	topic, value := systemValue(ev)
	if topic == "" {
		return
	}
	s.mu.Lock()
	list := append([]*systemListener{}, s.listeners[topic]...)
	if len(list) == 0 && !slices.Contains(s.watched, topic) {
		s.mu.Unlock()
		return
	}
	s.last[topic] = value
	s.mu.Unlock()
	if topic == "power" {
		event, _ := ev["event"].(string)
		value = PowerChange{PowerState: value.(PowerState), Event: event}
	}
	for _, l := range list {
		a.invoke(topic+"Change", "", func() { l.fn(value) })
	}
}

func (a *App) readSystem(topic string) (any, error) {
	ev, err := a.Request(S{"type": "systemState", "topic": topic}, 15*time.Second)
	if err != nil {
		return nil, err
	}
	got, value := systemValue(ev)
	if got != topic {
		return nil, errors.New("tarve: unexpected native " + topic + " response")
	}
	return value, nil
}

// PowerState reads whether the system runs on battery now. It waits for native: call it from a
// goroutine or a handler that may wait.
func (a *App) PowerState() (PowerState, error) {
	v, err := a.readSystem("power")
	state, _ := v.(PowerState)
	return state, err
}

// OnPowerChange calls fn with the power state now, then whenever it changes (AC plugged or
// unplugged) and when the system is about to suspend (Event "suspend") or resumed ("resume").
// Call it on the app's goroutine; the returned func unsubscribes.
func (a *App) OnPowerChange(fn func(PowerChange)) func() {
	return a.subscribe("power", func(v any) {
		if change, ok := v.(PowerChange); ok {
			fn(change)
		} else if state, ok := v.(PowerState); ok {
			fn(PowerChange{PowerState: state})
		}
	})
}

// Battery reads the battery now.
func (a *App) Battery() (BatteryStatus, error) {
	v, err := a.readSystem("battery")
	state, _ := v.(BatteryStatus)
	return state, err
}

// OnBatteryChange calls fn with the battery now, then on its changes: on Linux every change UPower
// reports (level, charging, estimates); on Windows when the power source (AC or battery) or the
// percentage changes, the only battery changes Windows tells of, so DischargingTime is as of the
// last of those. The returned func unsubscribes.
func (a *App) OnBatteryChange(fn func(BatteryStatus)) func() {
	return a.subscribe("battery", func(v any) { fn(v.(BatteryStatus)) })
}

// Network reads whether the system is online, and whether the connection is metered, now.
func (a *App) Network() (NetworkStatus, error) {
	v, err := a.readSystem("network")
	state, _ := v.(NetworkStatus)
	return state, err
}

// OnNetworkChange calls fn with the network now, then whenever it goes online or offline or its
// cost changes; the returned func unsubscribes.
func (a *App) OnNetworkChange(fn func(NetworkStatus)) func() {
	return a.subscribe("network", func(v any) { fn(v.(NetworkStatus)) })
}

// OnMemoryPressure calls fn with whether memory is low now, then when that changes; the returned
// func unsubscribes.
func (a *App) OnMemoryPressure(fn func(MemoryPressure)) func() {
	return a.subscribe("memory", func(v any) { fn(v.(MemoryPressure)) })
}

// Locale reads the user's languages and regional formats.
func (a *App) Locale() (SystemLocale, error) {
	v, err := a.readSystem("locale")
	state, _ := v.(SystemLocale)
	return state, err
}

// OnLocaleChange calls fn with the locale now, then when the user changes their regional settings
// (Windows; Linux sessions set it at sign-in); the returned func unsubscribes.
func (a *App) OnLocaleChange(fn func(SystemLocale)) func() {
	return a.subscribe("locale", func(v any) { fn(v.(SystemLocale)) })
}

// OnScreensChange calls fn with every monitor when they change: one added or removed, a
// resolution or scale change, a work area (Windows). Linux follows RandR (X11) or the
// compositor's outputs (Wayland) only while a listener is subscribed; macOS never calls it.
func (a *App) OnScreensChange(fn func([]ScreenInfo)) func() {
	return a.subscribe("screens", func(v any) { fn(v.([]ScreenInfo)) })
}

// Screens reads every monitor.
func (a *App) Screens() ([]ScreenInfo, error) {
	ev, err := a.Request(S{"type": "screens"}, 10*time.Second)
	if err != nil {
		return nil, err
	}
	return screenList(ev["screens"]), nil
}

// setupAppID is the id the Windows setup registers an app named name under (its Run value) when
// the app names no id: the name's ASCII letters, digits and dots, from the first letter on
// (setupAppId in packages/core/src/install-record.ts).
func setupAppID(name string) string {
	kept := strings.Map(func(r rune) rune {
		if r == '.' || r >= '0' && r <= '9' || r >= 'A' && r <= 'Z' || r >= 'a' && r <= 'z' {
			return r
		}
		return -1
	}, name)
	if id := strings.TrimLeft(kept, ".0123456789"); id != "" {
		return id
	}
	return "TarveApp"
}

// loginID is StartAtLoginOptions.ID's default, the name the packages give the entry.
func (a *App) loginID() string {
	exe, _ := os.Executable()
	return defaultLoginID(a.options.AppIdentity, exe)
}

// defaultLoginID is the app identity's id, else on Windows the setup's id for the identity's name
// or, without one, for the executable's name (the name the setup gives an app package.json does
// not name), else the executable's name.
func defaultLoginID(identity *AppIdentity, exe string) string {
	if identity != nil && identity.ID != "" {
		return identity.ID
	}
	name := filepath.Base(exe)
	if runtime.GOOS != "windows" {
		return name
	}
	if identity != nil && identity.Name != "" {
		return setupAppID(identity.Name)
	}
	return setupAppID(strings.TrimSuffix(name, filepath.Ext(name)))
}

func (a *App) startAtLogin(enabled *bool, options []StartAtLoginOptions) (StartAtLoginResult, error) {
	var o StartAtLoginOptions
	if len(options) > 0 {
		o = options[0]
	}
	id := o.ID
	if id == "" {
		id = a.loginID()
	}
	// 128 UTF-16 units, as the TypeScript API counts them.
	if len(utf16.Encode([]rune(id))) > 128 || strings.ContainsAny(id, "\\/\x00") {
		return StartAtLoginResult{}, errors.New("tarve: startAtLogin id must be 1-128 characters without slashes")
	}
	if o.Command != nil && len(o.Command) == 0 {
		return StartAtLoginResult{}, errors.New("tarve: startAtLogin command must name what runs")
	}
	name := id
	if a.options.AppIdentity != nil && a.options.AppIdentity.Name != "" {
		name = a.options.AppIdentity.Name
	}
	command := S{"type": "startAtLogin", "id": id, "name": name}
	if enabled != nil {
		parts := o.Command
		if len(parts) == 0 {
			exe, err := os.Executable()
			if err != nil {
				return StartAtLoginResult{}, err
			}
			parts = []string{exe}
		}
		list := []any{}
		for _, part := range append(append([]string{}, parts...), o.Args...) {
			list = append(list, part)
		}
		command["enabled"], command["command"] = *enabled, list
	}
	ev, err := a.Request(command, 30*time.Second)
	if err != nil {
		return StartAtLoginResult{}, err
	}
	if ev["type"] != "startAtLogin" {
		return StartAtLoginResult{}, errors.New("tarve: unexpected native startAtLogin response")
	}
	result := StartAtLoginResult{Supported: ev["supported"] == true, Enabled: ev["enabled"] == true}
	result.Error, _ = ev["error"].(string)
	return result, nil
}

// StartAtLogin reads whether the system starts the app when the user signs in: the Run value the
// Windows setup writes (off when the user turned it off in Task Manager), a packaged app's
// StartupTask, a Linux XDG autostart entry.
func (a *App) StartAtLogin(options ...StartAtLoginOptions) (StartAtLoginResult, error) {
	return a.startAtLogin(nil, options)
}

// SetStartAtLogin turns starting at sign-in on or off (this executable, with options' Args).
// Turning it on clears the user's earlier "off" in Task Manager.
func (a *App) SetStartAtLogin(enabled bool, options ...StartAtLoginOptions) (StartAtLoginResult, error) {
	return a.startAtLogin(&enabled, options)
}

// syncAwake sends the union of the holds to native and waits for its answer.
func (a *App) syncAwake() (KeepAwakeResult, error) {
	s := &a.system
	s.mu.Lock()
	if s.awakeTurn == nil {
		s.awakeTurn = make(chan struct{}, 1)
	}
	turn := s.awakeTurn
	s.mu.Unlock()
	turn <- struct{}{}
	s.mu.Lock()
	display, reason := false, ""
	for _, h := range s.holds {
		display = display || h.options.Display
		if h.options.Reason != "" {
			reason = h.options.Reason
		}
	}
	system := len(s.holds) > 0
	s.mu.Unlock()
	name := ""
	if a.options.AppIdentity != nil {
		name = a.options.AppIdentity.Name
	}
	answer, err := a.sendRequest(S{"type": "keepAwake", "system": system, "display": display, "name": name, "reason": reason})
	<-turn
	if err != nil {
		return KeepAwakeResult{}, err
	}
	ev, err := answer(15 * time.Second)
	if err != nil {
		return KeepAwakeResult{}, err
	}
	result := KeepAwakeResult{Supported: ev["supported"] == true}
	result.Error, _ = ev["error"].(string)
	return result, nil
}

// KeepAwake keeps the system from sleeping, and the screen on too with Display, until the hold's
// Release (or the window closes): the window thread's execution state on Windows. On Linux a logind
// sleep:idle block inhibitor, and what the desktop honours: GNOME's session manager (and MATE's,
// Cinnamon's, Budgie's) for suspend and, with Display, idle; org.freedesktop.PowerManagement (KDE
// Plasma, Xfce) for suspend; org.freedesktop.ScreenSaver for Display elsewhere. A desktop with none
// of these that suspends through logind as the user honours the inhibitor only from systemd 257
// on. Supported is false with Error when nothing could hold the system; Error names any of these
// that failed. On Windows devices with Modern
// Standby a hold without Display may not keep the system out of standby once the display turns
// off; a Display hold keeps the screen on, and so the system awake. Sleep the user asks for (power
// button, lid, Start > Sleep) ends every hold. Supported is false on macOS.
func (a *App) KeepAwake(options ...KeepAwakeOptions) (*KeepAwakeHold, KeepAwakeResult, error) {
	hold := &KeepAwakeHold{app: a}
	if len(options) > 0 {
		hold.options = options[0]
	}
	a.system.mu.Lock()
	a.system.holds = append(a.system.holds, hold)
	a.system.mu.Unlock()
	result, err := a.syncAwake()
	return hold, result, err
}

// Release ends the hold; the system may sleep once no other hold of the app keeps it awake. After
// the app closed it returns nil: closing released every hold.
func (h *KeepAwakeHold) Release() error {
	s := &h.app.system
	s.mu.Lock()
	if h.released {
		s.mu.Unlock()
		return nil
	}
	h.released = true
	for i, held := range s.holds {
		if held == h {
			s.holds = append(s.holds[:i:i], s.holds[i+1:]...)
			break
		}
	}
	s.mu.Unlock()
	_, err := h.app.syncAwake()
	if h.app.ended {
		// Closing the app released every hold already.
		return nil
	}
	return err
}
