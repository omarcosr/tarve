package tarve

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"testing/synctest"
)

const localeEvent = `{"type":"locale","supported":true,"languages":["pt-BR","en"],"formatLocale":"pt-BR","region":"BR","shortDate":"dd/MM/y","longDate":null,"shortTime":"HH:mm","longTime":"HH:mm:ss","hour12":false,"firstDayOfWeek":7,"decimalSeparator":",","groupSeparator":".","currency":"BRL","currencySymbol":"R$"}`

// sentOf is what the app sent native of one type, without request ids.
func sentOf(bridge *answeringBridge, kind string) []map[string]any {
	bridge.mu.Lock()
	defer bridge.mu.Unlock()
	var out []map[string]any
	for _, frame := range bridge.sent {
		var command map[string]any
		if json.Unmarshal([]byte(frame), &command) == nil && command["type"] == kind {
			delete(command, "requestId")
			out = append(out, command)
		}
	}
	return out
}

// The app follows only the topics with listeners, delivers their events (not answers to reads)
// and sends start at login and keep-awake requests as the TypeScript API does.
func TestSystemStateFollowsSubscribedTopicsAndSendsRequests(t *testing.T) {
	var powers []PowerChange
	var locales []SystemLocale
	var screens [][]ScreenInfo
	var battery BatteryStatus
	var login StartAtLoginResult
	var awake KeepAwakeResult
	bridge := &answeringBridge{events: make(chan string, 32), answer: func(c map[string]any) string {
		id, _ := c["requestId"].(string)
		switch c["type"] {
		case "startAtLogin":
			return `{"type":"startAtLogin","requestId":"` + id + `","supported":true,"enabled":true}`
		case "keepAwake":
			return `{"type":"keepAwake","requestId":"` + id + `","supported":true}`
		case "systemState":
			return `{"type":"battery","requestId":"` + id + `","supported":true,"present":true,"level":0.5,"charging":false,"chargingTime":null,"dischargingTime":600}`
		}
		return ""
	}}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	a.OnLocaleChange(func(l SystemLocale) { locales = append(locales, l) })
	stopScreens := a.OnScreensChange(func(s []ScreenInfo) { screens = append(screens, s) })
	var stopPower func()
	stopPower = a.OnPowerChange(func(p PowerChange) {
		powers = append(powers, p)
		if p.Event != "suspend" {
			return
		}
		stopPower()
		stopScreens()
		battery, _ = a.Battery()
		login, _ = a.SetStartAtLogin(true, StartAtLoginOptions{ID: "dev.acme.Notes", Args: []string{"--hidden"}})
		var hold *KeepAwakeHold
		hold, awake, _ = a.KeepAwake(KeepAwakeOptions{Display: true, Reason: "Playing"})
		hold.Release()
		a.Post(func() { bridge.events <- `{"type":"closed"}` })
	})
	bridge.events <- `{"type":"ready"}`
	bridge.events <- `{"type":"locale","supported":true,"languages":["pt-BR","en"],"formatLocale":"pt-BR","region":"BR","shortDate":"dd/MM/y","longDate":null,"shortTime":"HH:mm","longTime":"HH:mm:ss","hour12":false,"firstDayOfWeek":7,"decimalSeparator":",","groupSeparator":".","currency":"BRL","currencySymbol":"R$"}`
	bridge.events <- `{"type":"power","supported":true,"onBattery":true}`
	bridge.events <- `{"type":"screensChange","screens":[{"name":"A","x":0,"y":0,"width":1920,"height":1080,"workArea":{"x":0,"y":0,"width":1920,"height":1040},"scale":1.25,"primary":true}]}`
	// An answer to a read nobody waits for is no change.
	bridge.events <- `{"type":"power","requestId":"stray","supported":true,"onBattery":false}`
	bridge.events <- `{"type":"power","supported":true,"onBattery":true,"event":"suspend"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}

	onBattery := true
	if want := []PowerChange{{PowerState: PowerState{Supported: true, OnBattery: &onBattery}}, {PowerState: PowerState{Supported: true, OnBattery: &onBattery}, Event: "suspend"}}; !reflect.DeepEqual(powers, want) {
		t.Fatalf("power changes %+v", powers)
	}
	if len(locales) != 1 || locales[0].FormatLocale != "pt-BR" || locales[0].FirstDayOfWeek != 7 || locales[0].LongDate != "" || !reflect.DeepEqual(locales[0].Languages, []string{"pt-BR", "en"}) {
		t.Fatalf("locales %+v", locales)
	}
	if len(screens) != 1 || len(screens[0]) != 1 || screens[0][0].Scale != 1.25 || screens[0][0].WorkArea.Height != 1040 || !screens[0][0].Primary {
		t.Fatalf("screens %+v", screens)
	}
	if !battery.Supported || !battery.Present || battery.Level == nil || *battery.Level != 0.5 || battery.ChargingTime != nil || battery.DischargingTime == nil || *battery.DischargingTime != 600 {
		t.Fatalf("battery %+v", battery)
	}
	if login != (StartAtLoginResult{Supported: true, Enabled: true}) || awake != (KeepAwakeResult{Supported: true}) {
		t.Fatalf("login %+v, awake %+v", login, awake)
	}

	var watches [][]any
	var commands []map[string]any
	for _, frame := range bridge.sent {
		var command map[string]any
		if json.Unmarshal([]byte(frame), &command) != nil {
			continue
		}
		if command["type"] == "systemWatch" {
			watches = append(watches, command["topics"].([]any))
		}
		if command["type"] == "startAtLogin" || command["type"] == "keepAwake" || command["type"] == "systemState" {
			delete(command, "requestId")
			commands = append(commands, command)
		}
	}
	if want := [][]any{{"locale", "power", "screens"}, {"locale"}}; !reflect.DeepEqual(watches, want) {
		t.Fatalf("systemWatch %v, want %v", watches, want)
	}
	exe, _ := os.Executable()
	want := []map[string]any{
		{"type": "systemState", "topic": "battery"},
		{"type": "startAtLogin", "id": "dev.acme.Notes", "name": "dev.acme.Notes", "enabled": true, "command": []any{exe, "--hidden"}},
		{"type": "keepAwake", "system": true, "display": true, "name": "", "reason": "Playing"},
		{"type": "keepAwake", "system": false, "display": false, "name": "", "reason": ""},
	}
	if !reflect.DeepEqual(commands, want) {
		t.Fatalf("commands %v", commands)
	}
	if slices.ContainsFunc(watches, func(topics []any) bool { return slices.Contains(topics, any("memory")) }) {
		t.Fatal("memory pressure was followed without a listener")
	}
}

// A listener that replaces the last one in the same turn gets the state at once: native keeps
// following (the topics did not change) and reports again only on a change.
func TestSystemListenerAddedBackInOneTurnGetsTheStateAtOnce(t *testing.T) {
	var first, second []SystemLocale
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(map[string]any) string { return "" }}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	var stop func()
	stop = a.OnLocaleChange(func(l SystemLocale) {
		first = append(first, l)
		stop()
		a.OnLocaleChange(func(l SystemLocale) { second = append(second, l) })
		a.Post(func() { bridge.events <- `{"type":"closed"}` })
	})
	bridge.events <- `{"type":"ready"}`
	bridge.events <- localeEvent
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if len(first) != 1 || !reflect.DeepEqual(second, first) {
		t.Fatalf("first %+v, second %+v", first, second)
	}
	if watches := sentOf(bridge, "systemWatch"); len(watches) != 1 || !reflect.DeepEqual(watches[0]["topics"], []any{"locale"}) {
		t.Fatalf("systemWatch %v", watches)
	}
}

// Without an id, start at login names the entry as the setup names the Run value (the app id, else
// the setup's id for the identity's name; the executable's name on Linux), and options are checked as
// the TypeScript API checks them.
func TestStartAtLoginDefaultsToTheSetupsNameAndChecksOptionsAsTypeScript(t *testing.T) {
	// The ids packages/core/src/install-record.ts setupAppId gives these names.
	for name, want := range map[string]string{"Acme Notes": "AcmeNotes", "1Password 8": "Password8", "Über App!": "berApp", "...": "TarveApp", "dev.acme.Notes": "dev.acme.Notes", "3.14 Pi": "Pi"} {
		if got := setupAppID(name); got != want {
			t.Errorf("setupAppID(%q) = %q, want %q", name, got, want)
		}
	}
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(c map[string]any) string {
		if c["type"] != "startAtLogin" {
			return ""
		}
		return `{"type":"startAtLogin","requestId":"` + c["requestId"].(string) + `","supported":true,"enabled":false}`
	}}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{AppIdentity: &AppIdentity{Name: "Acme Notes"}}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { bridge.events <- `{"type":"closed"}` }()
	if _, err := a.StartAtLogin(); err != nil {
		t.Fatal(err)
	}
	want := "AcmeNotes"
	if runtime.GOOS != "windows" {
		exe, _ := os.Executable()
		want = filepath.Base(exe)
	}
	if sent := sentOf(bridge, "startAtLogin"); len(sent) != 1 || sent[0]["id"] != want || sent[0]["name"] != "Acme Notes" {
		t.Fatalf("startAtLogin %v, want id %q", sent, want)
	}
	if _, err := a.SetStartAtLogin(true, StartAtLoginOptions{Command: []string{}}); err == nil {
		t.Fatal("an empty command was accepted")
	}
	// 128 UTF-16 units: 128 é (256 bytes) are an id, 64 emoji and a letter (129 units) are not.
	if _, err := a.StartAtLogin(StartAtLoginOptions{ID: strings.Repeat("é", 128)}); err != nil {
		t.Fatal(err)
	}
	if _, err := a.StartAtLogin(StartAtLoginOptions{ID: strings.Repeat("\U0001F600", 64) + "a"}); err == nil {
		t.Fatal("an id of 129 UTF-16 units was accepted")
	}
	if sent := sentOf(bridge, "startAtLogin"); len(sent) != 2 {
		t.Fatalf("startAtLogin sent %v", sent)
	}
}

// Without an AppIdentity the id is the one the setup gives an app package.json does not name: on
// Windows its executable's name through setupAppId (acme-notes.exe: Run\acmenotes), so the app
// finds the setup's value instead of adding a second one; on Linux the executable's name.
func TestStartAtLoginWithoutAnIdentityFindsTheSetupsRunValue(t *testing.T) {
	exe, want := filepath.Join("opt", "acme-notes", "acme-notes"), "acme-notes"
	if runtime.GOOS == "windows" {
		exe, want = filepath.Join(`C:\`, "Program Files", "Acme Notes", "acme-notes.exe"), "acmenotes"
	}
	for _, identity := range []*AppIdentity{nil, {Icon: "icon.png"}} {
		if got := defaultLoginID(identity, exe); got != want {
			t.Errorf("defaultLoginID(%+v, %q) = %q, want %q", identity, exe, got, want)
		}
	}
	if got := defaultLoginID(&AppIdentity{ID: "dev.acme.Notes", Name: "Acme Notes"}, exe); got != "dev.acme.Notes" {
		t.Errorf("with an identity id: %q", got)
	}
}

// A hold released after the app closed returns nil, as the TypeScript API resolves: closing
// released every hold, and nothing more goes to native.
func TestKeepAwakeReleasedAfterTheAppClosedReturnsNil(t *testing.T) {
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(c map[string]any) string {
		if c["type"] != "keepAwake" {
			return ""
		}
		return `{"type":"keepAwake","requestId":"` + c["requestId"].(string) + `","supported":true}`
	}}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	hold, _, err := a.KeepAwake()
	if err != nil {
		t.Fatal(err)
	}
	bridge.events <- `{"type":"ready"}`
	bridge.events <- `{"type":"closed"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if err := hold.Release(); err != nil {
		t.Fatalf("release after close: %v", err)
	}
	if sent := sentOf(bridge, "keepAwake"); len(sent) != 1 {
		t.Fatalf("keepAwake sent %v", sent)
	}
}

// gatedBridge holds the next keepAwake command back (until gate closes) before native gets it.
type gatedBridge struct {
	answeringBridge
	gate     chan struct{}
	gateNext atomic.Bool
}

func (b *gatedBridge) send(frame []byte) error {
	if bytes.Contains(frame, []byte(`"keepAwake"`)) && b.gateNext.CompareAndSwap(true, false) {
		<-b.gate
	}
	return b.answeringBridge.send(frame)
}

// A release and a new hold from two goroutines at once: native gets the union computed last
// last, so the older release can not arrive after the new hold and let the system sleep.
func TestKeepAwakeTheUnionComputedLastReachesNativeLast(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		bridge := &gatedBridge{gate: make(chan struct{}), answeringBridge: answeringBridge{events: make(chan string, 32), answer: func(c map[string]any) string {
			if c["type"] != "keepAwake" {
				return ""
			}
			return `{"type":"keepAwake","requestId":"` + c["requestId"].(string) + `","supported":true}`
		}}}
		a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
		if err != nil {
			t.Fatal(err)
		}
		download, _, err := a.KeepAwake()
		if err != nil {
			t.Fatal(err)
		}
		bridge.gateNext.Store(true)
		released := make(chan error)
		go func() { released <- download.Release() }()
		// The release computed "no hold" and is on its way to native.
		synctest.Wait()
		held := make(chan error)
		go func() {
			_, _, err := a.KeepAwake(KeepAwakeOptions{Display: true})
			held <- err
		}()
		synctest.Wait()
		close(bridge.gate)
		if err := <-released; err != nil {
			t.Fatal(err)
		}
		if err := <-held; err != nil {
			t.Fatal(err)
		}
		bridge.events <- `{"type":"closed"}`
		sent := sentOf(&bridge.answeringBridge, "keepAwake")
		if len(sent) != 3 || sent[2]["system"] != true || sent[2]["display"] != true {
			t.Fatalf("keepAwake sent %v", sent)
		}
	})
}

// A topic event before anyone listens to it reaches no one, and an unsupported source says why.
func TestSystemValuesSayWhenUnsupported(t *testing.T) {
	topic, value := systemValue(map[string]any{"type": "battery", "supported": false, "error": "not supported on darwin"})
	if topic != "battery" || value != (BatteryStatus{Error: "not supported on darwin"}) {
		t.Fatalf("%s %+v", topic, value)
	}
	topic, value = systemValue(map[string]any{"type": "memoryPressure", "supported": true, "low": true})
	if topic != "memory" || value != (MemoryPressure{Supported: true, Low: true}) {
		t.Fatalf("%s %+v", topic, value)
	}
	if topic, _ := systemValue(map[string]any{"type": "click"}); topic != "" {
		t.Fatalf("click read as %s", topic)
	}
}
