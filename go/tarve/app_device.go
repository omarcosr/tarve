package tarve

import (
	"encoding/base64"
	"errors"
	"math"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode/utf16"
)

// NotifyOptions is a system notification (NotifyWith): a toast on Windows,
// org.freedesktop.Notifications on Linux, the notification shade on Android (which asks for
// POST_NOTIFICATIONS the first time on Android 13+). Clicking it brings the window forward and runs
// OnClick. ID names it (one is made up when empty): a later notification with the same ID replaces
// it, CancelNotification drops it. At shows it later (Android arms an alarm that fires with the app
// closed; desktops keep a timer while the app runs). Place (Android) shows it on entering, or with
// Leave leaving, a circle around a place, with the app closed too; desktops answer Supported false.
// Image is an absolute path of a picture shown with it; Silent shows it without a sound; a
// notification with the Tag (and Group, Windows) of one still shown replaces it, each 1-64 UTF-16
// units ("" for none); Args comes back with its click (OnNotificationClick), on Windows also when
// the click starts the app again after it exited.
type NotifyOptions struct {
	Title, Body string
	OnClick     func()
	ID          string
	At          time.Time
	Place       *NotificationPlace
	Image       string
	Silent      bool
	Tag, Group  string
	Args        string
}

// NotificationPlace is where a NotifyOptions.Place notification fires; Radius in metres (default 150).
type NotificationPlace struct {
	Latitude, Longitude, Radius float64
	Leave                       bool
}

// NotifyResult says whether the platform honours the notification (false for a Place on desktops).
type NotifyResult struct{ Supported bool }

// notifications are the onClick handlers notificationClick events run, and the desktop timers of
// notifications shown later.
type notifications struct {
	clicks map[string]func()
	order  []string
	last   func()
	count  int
	// run is part of the ids made up here: a click on a notification an ended run showed, or an
	// alarm it armed (Android), carries that run's id into a later one, whose count starts again.
	run       string
	scheduled map[string]*time.Timer
	// alarms (Android) are the alarms and proximity alerts waiting for their permission prompt, by
	// id: the number each was armed under.
	alarms map[string]int
	armed  int
}

// Notify shows a system notification now: NotifyWith(NotifyOptions{Title, Body, OnClick}).
func (a *App) Notify(title, body string, onClick func()) {
	a.NotifyWith(NotifyOptions{Title: title, Body: body, OnClick: onClick})
}

// NotifyWith shows a system notification, now, at a time or at a place (see NotifyOptions).
func (a *App) NotifyWith(o NotifyOptions) NotifyResult {
	if o.Title == "" {
		panic("tarve: notify requires a title")
	}
	if p := o.Place; p != nil {
		if math.IsNaN(p.Latitude) || math.IsNaN(p.Longitude) || math.Abs(p.Latitude) > 90 || math.Abs(p.Longitude) > 180 {
			panic("tarve: notify place needs a latitude and longitude")
		}
		if p.Radius == 0 {
			p = &NotificationPlace{Latitude: p.Latitude, Longitude: p.Longitude, Radius: 150, Leave: p.Leave}
			o.Place = p
		}
		if !(p.Radius > 0) || math.IsInf(p.Radius, 0) {
			panic("tarve: notify place radius must be a positive number of metres")
		}
	}
	n := &a.notes
	id := o.ID
	if id == "" {
		n.count++
		if n.run == "" {
			n.run = requestID()[:8]
		}
		id = "n" + strconv.Itoa(n.count) + "-" + n.run
	}
	show := notifyCommand(id, o)
	n.last = o.OnClick
	if o.OnClick != nil {
		if n.clicks == nil {
			n.clicks = map[string]func(){}
		}
		if _, ok := n.clicks[id]; !ok {
			n.order = append(n.order, id)
		}
		n.clicks[id] = o.OnClick
		// Unclicked notifications are dismissed eventually: keep the newest 100 handlers.
		for len(n.clicks) > 100 && len(n.order) > 0 {
			delete(n.clicks, n.order[0])
			n.order = n.order[1:]
		}
	} else if n.clicks[id] != nil {
		delete(n.clicks, id)
		n.order = slices.DeleteFunc(n.order, func(other string) bool { return other == id })
	}
	n.unschedule(id)
	// An alarm outlives the run that armed it, and stays armed while a permission prompt is open;
	// ids made up here name their run, so only an id the app named can have one.
	if androidBack && o.ID != "" && !a.ended {
		a.sendPublic(S{"type": "scheduleNotification", "action": "cancel", "id": id})
	}
	if o.At.IsZero() && o.Place == nil {
		if !a.ended {
			a.sendPublic(show)
		}
		return NotifyResult{Supported: true}
	}
	if androidBack {
		command := S{"type": "scheduleNotification", "action": "set", "id": id, "title": o.Title, "body": o.Body}
		if !o.At.IsZero() {
			command["at"] = float64(o.At.UnixMilli())
		}
		names := []string{"POST_NOTIFICATIONS"}
		if p := o.Place; p != nil {
			command["place"] = S{"latitude": p.Latitude, "longitude": p.Longitude, "radius": p.Radius, "leave": p.Leave}
			names = append(names, "ACCESS_FINE_LOCATION", "ACCESS_BACKGROUND_LOCATION")
		}
		if n.alarms == nil {
			n.alarms = map[string]int{}
		}
		n.armed++
		armed := n.armed
		n.alarms[id] = armed
		// Ask first; the alarm or proximity alert is armed either way and shows once allowed,
		// unless a later notification or cancel of the id came while the prompt was open.
		go func() {
			a.permissions("request", names)
			a.Post(func() {
				if n.alarms[id] != armed {
					return
				}
				delete(n.alarms, id)
				if !a.ended {
					a.sendPublic(command)
				}
			})
		}()
		return NotifyResult{Supported: true}
	}
	if o.Place != nil {
		return NotifyResult{Supported: false}
	}
	// Desktops: a timer while the app runs.
	if n.scheduled == nil {
		n.scheduled = map[string]*time.Timer{}
	}
	var timer *time.Timer
	timer = time.AfterFunc(max(0, time.Until(o.At)), func() {
		a.Post(func() {
			if n.scheduled[id] != timer {
				return
			}
			delete(n.scheduled, id)
			if !a.ended {
				a.sendPublic(show)
			}
		})
	})
	n.scheduled[id] = timer
	return NotifyResult{Supported: true}
}

// notifyCommand is the notify command for o, validated as native validates it (notifications.ts
// notifyCommand): it panics on an Image that is not an absolute path and a Tag or Group over 64
// UTF-16 units.
func notifyCommand(id string, o NotifyOptions) S {
	if o.Image != "" && !filepath.IsAbs(o.Image) {
		panic("tarve: notify image must be an absolute path")
	}
	for _, field := range [][2]string{{"tag", o.Tag}, {"group", o.Group}} {
		// UTF-16 units, as native counts them.
		if len(utf16.Encode([]rune(field[1]))) > 64 {
			panic("tarve: notify " + field[0] + " must be 1-64 characters")
		}
	}
	command := S{"type": "notify", "title": o.Title, "body": o.Body, "id": id}
	for key, value := range map[string]string{"image": o.Image, "tag": o.Tag, "group": o.Group, "args": o.Args} {
		if value != "" {
			command[key] = value
		}
	}
	if o.Silent {
		command["silent"] = true
	}
	// What Windows runs for a click once the app has exited: the app's executable.
	if runtime.GOOS == "windows" {
		if exe, err := os.Executable(); err == nil {
			command["launch"] = []any{exe}
		}
	}
	return command
}

// CancelNotification drops a notification NotifyWith armed (At or Place) that has not shown yet.
func (a *App) CancelNotification(id string) {
	n := &a.notes
	n.unschedule(id)
	delete(n.clicks, id)
	if androidBack && !a.ended {
		a.sendPublic(S{"type": "scheduleNotification", "action": "cancel", "id": id})
	}
}

// unschedule drops what notification id waits for: its desktop timer, or its Android alarm's prompt.
func (n *notifications) unschedule(id string) {
	if t := n.scheduled[id]; t != nil {
		t.Stop()
		delete(n.scheduled, id)
	}
	delete(n.alarms, id)
}

// click is the handler a notificationClick runs (forgotten once taken); a click without an id
// (the Windows tray balloon) runs the newest notification's.
func (n *notifications) click(id string, named bool) func() {
	if !named {
		return n.last
	}
	h := n.clicks[id]
	delete(n.clicks, id)
	return h
}

// dispose stops the desktop timers: they die with the app (Android alarms stay armed).
func (n *notifications) dispose() {
	for id, t := range n.scheduled {
		t.Stop()
		delete(n.scheduled, id)
	}
}

// deviceRequests hold what the device APIs keep between calls: position watches, dictation
// sessions and keep-alive holds.
type deviceRequests struct {
	mu       sync.Mutex
	watches  map[string]func(PositionResult)
	sessions map[string]*SpeechSession
	holds    []*KeepAliveHold
	asked    bool
}

func (a *App) devices() *deviceRequests { return a.device }

func newDeviceRequests() *deviceRequests {
	return &deviceRequests{watches: map[string]func(PositionResult){}, sessions: map[string]*SpeechSession{}}
}

// ShareOptions is what the system share sheet shares: Files are paths (relative ones resolve
// against the working directory).
type ShareOptions struct {
	Title, Text, URL string
	Files            []string
}

// ShareResult: Supported is false where the OS has no share sheet (Linux); Error when it could not open.
type ShareResult struct {
	Supported bool
	Error     string
}

// Share opens the system share sheet (Android chooser, Windows share UI) and returns once it is
// shown. It blocks until then: call it from a goroutine.
func (a *App) Share(o ShareOptions) (ShareResult, error) {
	if o.Text == "" && o.URL == "" && len(o.Files) == 0 {
		return ShareResult{}, errors.New("tarve: share needs text, a url or files")
	}
	command := S{"type": "share"}
	if o.Title != "" {
		command["title"] = o.Title
	}
	if o.Text != "" {
		command["text"] = o.Text
	}
	if o.URL != "" {
		command["url"] = o.URL
	}
	if len(o.Files) > 0 {
		files := make([]any, len(o.Files))
		for i, f := range o.Files {
			if f == "" {
				return ShareResult{}, errors.New("tarve: share files must be paths")
			}
			abs, err := filepath.Abs(f)
			if err != nil {
				return ShareResult{}, err
			}
			files[i] = abs
		}
		command["files"] = files
	}
	// The Windows share UI asks for its data after it opens: no timeout on the user.
	ev, err := a.deviceRequest(command, 0)
	if err != nil {
		return ShareResult{}, err
	}
	r := ShareResult{Supported: ev["supported"] == true}
	r.Error, _ = ev["error"].(string)
	return r, nil
}

// deviceRequest is Request with the answer's type checked.
func (a *App) deviceRequest(command S, timeout time.Duration) (map[string]any, error) {
	ev, err := a.Request(command, timeout)
	if err != nil {
		return nil, err
	}
	if ev["type"] != command["type"] {
		return nil, errors.New("tarve: unexpected native " + command["type"].(string) + " response")
	}
	return ev, nil
}

// GeoPosition is a location fix, like DOM GeolocationCoordinates plus its time; a nil pointer is
// what the source does not know.
type GeoPosition struct {
	Latitude, Longitude, Accuracy              float64
	Altitude, AltitudeAccuracy, Heading, Speed *float64
	Timestamp                                  time.Time
}

// PositionOptions: HighAccuracy asks for GPS-grade accuracy; Timeout (default 30 s) and MaximumAge
// (accept a cached fix this recent, default 0).
type PositionOptions struct {
	HighAccuracy        bool
	Timeout, MaximumAge time.Duration
}

// PositionResult is a fix (Position) or why not (Code: "unsupported" with Supported false on
// Linux, "denied", "unavailable" or "timeout").
type PositionResult struct {
	Supported bool
	Position  *GeoPosition
	Code      string
	Error     string
}

// locationPermissions are asked for before the first fix; desktops answer "granted" at once.
var locationPermissions = []string{"ACCESS_FINE_LOCATION", "ACCESS_COARSE_LOCATION"}

func (a *App) locationDenied() *PositionResult {
	states, err := a.permissions("request", locationPermissions)
	if err != nil {
		return &PositionResult{Supported: true, Code: "unavailable", Error: err.Error()}
	}
	for _, s := range states {
		if s == "granted" {
			return nil
		}
	}
	return &PositionResult{Supported: true, Code: "denied", Error: "Location permission denied (Android: declare ACCESS_FINE_LOCATION or ACCESS_COARSE_LOCATION in package.json tarve.android.permissions)"}
}

func optionalNumber(v any) *float64 {
	if f, ok := num(v); ok {
		return &f
	}
	return nil
}

func positionOf(ev map[string]any) PositionResult {
	r := PositionResult{Supported: ev["supported"] == true}
	r.Code, _ = ev["code"].(string)
	r.Error, _ = ev["error"].(string)
	if p, ok := ev["position"].(map[string]any); ok {
		r.Position = &GeoPosition{Latitude: fnum(p["latitude"]), Longitude: fnum(p["longitude"]), Accuracy: fnum(p["accuracy"]),
			Altitude: optionalNumber(p["altitude"]), AltitudeAccuracy: optionalNumber(p["altitudeAccuracy"]), Heading: optionalNumber(p["heading"]),
			Speed: optionalNumber(p["speed"]), Timestamp: time.UnixMilli(int64(fnum(p["timestamp"])))}
	}
	return r
}

func milliseconds(d time.Duration, fallback time.Duration) float64 {
	if d <= 0 {
		d = fallback
	}
	return float64(min(d, time.Hour)) / float64(time.Millisecond)
}

// GetCurrentPosition gets one location fix (Android LocationManager, Windows Geolocator), asking
// for the location permission first; Supported false on Linux. It blocks until the fix: call it
// from a goroutine.
func (a *App) GetCurrentPosition(o PositionOptions) (PositionResult, error) {
	timeout := milliseconds(o.Timeout, 30*time.Second)
	maximumAge := 0.0
	if o.MaximumAge > 0 {
		maximumAge = milliseconds(o.MaximumAge, 0)
	}
	if denied := a.locationDenied(); denied != nil {
		return *denied, nil
	}
	ev, err := a.deviceRequest(S{"type": "location", "action": "get", "highAccuracy": o.HighAccuracy, "timeoutMs": timeout, "maximumAgeMs": maximumAge},
		time.Duration(timeout)*time.Millisecond+10*time.Second)
	if err != nil {
		return PositionResult{}, err
	}
	return positionOf(ev), nil
}

// WatchPosition calls callback with a location fix about every second, on the app goroutine,
// until the returned func is called; errors come to callback too.
func (a *App) WatchPosition(callback func(PositionResult), highAccuracy bool) func() {
	if callback == nil {
		panic("tarve: WatchPosition needs a callback")
	}
	d := a.devices()
	id := requestID()
	var mu sync.Mutex
	stopped, started := false, false
	d.mu.Lock()
	d.watches[id] = callback
	d.mu.Unlock()
	go func() {
		denied := a.locationDenied()
		a.Post(func() {
			mu.Lock()
			if stopped {
				mu.Unlock()
				return
			}
			if denied == nil {
				started = true
				if !a.ended {
					a.sendPublic(S{"type": "location", "action": "watch", "requestId": id, "highAccuracy": highAccuracy})
				}
				mu.Unlock()
				return
			}
			// The watch ends here; the callback may call the stop func, which takes mu.
			mu.Unlock()
			d.mu.Lock()
			delete(d.watches, id)
			d.mu.Unlock()
			a.invoke("position", "", func() { callback(*denied) })
		})
	}()
	return func() {
		mu.Lock()
		defer mu.Unlock()
		if stopped {
			return
		}
		stopped = true
		d.mu.Lock()
		delete(d.watches, id)
		d.mu.Unlock()
		if started && !a.ended {
			a.sendPublic(S{"type": "location", "action": "clear", "requestId": id})
		}
	}
}

func (d *deviceRequests) position(a *App, ev map[string]any) {
	if d == nil || a.ended {
		return
	}
	id, _ := ev["watchId"].(string)
	d.mu.Lock()
	callback := d.watches[id]
	if callback != nil && ev["position"] == nil && (ev["code"] == "unsupported" || ev["code"] == "denied") {
		// A watch that cannot start ends there.
		delete(d.watches, id)
	}
	d.mu.Unlock()
	if callback != nil {
		r := positionOf(ev)
		a.invoke("position", "", func() { callback(r) })
	}
}

// AuthenticateResult: Success, or Code "unsupported" (Supported false), "not-enrolled",
// "canceled", "failed", "lockout" or "busy".
type AuthenticateResult struct {
	Supported, Success bool
	Code, Error        string
}

// Authenticate asks for a biometric (or device PIN) check: Android BiometricPrompt, Windows Hello;
// Supported false on Linux. reason is the prompt's title or message. It blocks until the user
// answers: call it from a goroutine.
func (a *App) Authenticate(reason string) (AuthenticateResult, error) {
	if strings.TrimSpace(reason) == "" {
		return AuthenticateResult{}, errors.New("tarve: authenticate needs a reason")
	}
	ev, err := a.deviceRequest(S{"type": "authenticate", "reason": reason}, 0)
	if err != nil {
		return AuthenticateResult{}, err
	}
	r := AuthenticateResult{Supported: ev["supported"] == true, Success: ev["success"] == true}
	r.Code, _ = ev["code"].(string)
	r.Error, _ = ev["error"].(string)
	return r, nil
}

// SpeechOptions: Language is a BCP 47 tag (the system's when empty); OnPartial gets the words so
// far (and turns on partial results), OnLevel the microphone level 0..1, OnReady and OnEnd mark
// listening and the end of speech. They run on the app goroutine.
type SpeechOptions struct {
	Language  string
	OnPartial func(text string)
	OnLevel   func(level float64)
	OnReady   func()
	OnEnd     func()
}

// SpeechResult is the recognised Text, or why there is none (Code: "unsupported" with Supported
// false, "denied", "no-speech", "network", "busy", "audio", "unavailable" or "canceled").
type SpeechResult struct {
	Supported   bool
	Text        string
	Code, Error string
}

// SpeechSession is a running dictation (RecognizeSpeech): Result gets the outcome once; Stop ends
// listening and lets the result come, Cancel ends it with Code "canceled" at once.
type SpeechSession struct {
	app      *App
	id       string
	options  SpeechOptions
	result   chan SpeechResult
	mu       sync.Mutex
	started  bool
	stopped  bool
	finished bool
}

// Result is the channel the outcome arrives on (once).
func (s *SpeechSession) Result() <-chan SpeechResult { return s.result }

func (s *SpeechSession) finish(r SpeechResult) {
	s.mu.Lock()
	if s.finished {
		s.mu.Unlock()
		return
	}
	s.finished = true
	s.mu.Unlock()
	d := s.app.devices()
	d.mu.Lock()
	delete(d.sessions, s.id)
	d.mu.Unlock()
	s.result <- r
}

// Stop ends listening; the result follows (with Code "no-speech" when Android's microphone prompt
// is still open: the microphone then stays off).
func (s *SpeechSession) Stop() {
	s.mu.Lock()
	send := !s.finished && s.started
	// Android's start turns the microphone on; elsewhere only the answer to a start tells whether
	// there is a recogniser, so it goes out with the stop.
	unstarted := !s.finished && !s.started
	s.stopped = s.stopped || unstarted
	s.mu.Unlock()
	switch {
	case unstarted && androidBack:
		s.finish(SpeechResult{Supported: true, Code: "no-speech", Error: "Stopped before the microphone started"})
	case send && !s.app.ended:
		s.app.sendPublic(S{"type": "speech", "action": "stop", "sessionId": s.id})
	}
}

// Cancel ends the dictation with Code "canceled".
func (s *SpeechSession) Cancel() {
	s.mu.Lock()
	if s.finished {
		s.mu.Unlock()
		return
	}
	send := s.started
	s.mu.Unlock()
	if send && !s.app.ended {
		s.app.sendPublic(S{"type": "speech", "action": "cancel", "sessionId": s.id})
	}
	s.finish(SpeechResult{Supported: true, Code: "canceled"})
}

// RecognizeSpeech starts a dictation (Android SpeechRecognizer), asking for the microphone
// permission first; desktops answer Supported false.
func (a *App) RecognizeSpeech(o SpeechOptions) *SpeechSession {
	if o.Language != "" && strings.TrimSpace(o.Language) == "" {
		panic("tarve: RecognizeSpeech language must be a BCP 47 tag")
	}
	s := &SpeechSession{app: a, id: requestID(), options: o, result: make(chan SpeechResult, 1)}
	d := a.devices()
	d.mu.Lock()
	d.sessions[s.id] = s
	d.mu.Unlock()
	go func() {
		states, err := a.permissions("request", []string{"RECORD_AUDIO"})
		if err != nil {
			s.finish(SpeechResult{Supported: true, Code: "unavailable", Error: err.Error()})
			return
		}
		granted := false
		for _, state := range states {
			granted = granted || state == "granted"
		}
		if !granted {
			s.finish(SpeechResult{Supported: true, Code: "denied", Error: "Microphone permission denied (Android: declare RECORD_AUDIO in package.json tarve.android.permissions)"})
			return
		}
		a.Post(func() {
			s.mu.Lock()
			if s.finished {
				s.mu.Unlock()
				return
			}
			s.started = true
			stopped := s.stopped
			s.mu.Unlock()
			command := S{"type": "speech", "action": "start", "sessionId": s.id, "partialResults": o.OnPartial != nil}
			if o.Language != "" {
				command["language"] = o.Language
			}
			if !a.ended {
				a.sendPublic(command)
				if stopped {
					a.sendPublic(S{"type": "speech", "action": "stop", "sessionId": s.id})
				}
			}
		})
	}()
	return s
}

func (d *deviceRequests) speech(a *App, ev map[string]any) {
	if d == nil || a.ended {
		return
	}
	id, _ := ev["sessionId"].(string)
	d.mu.Lock()
	s := d.sessions[id]
	d.mu.Unlock()
	if s == nil {
		return
	}
	o := s.options
	text, _ := ev["text"].(string)
	switch ev["phase"] {
	case "ready":
		if o.OnReady != nil {
			a.invoke("speechReady", "", o.OnReady)
		}
	case "partial":
		if o.OnPartial != nil && text != "" {
			a.invoke("speechPartial", "", func() { o.OnPartial(text) })
		}
	case "level":
		if level, ok := num(ev["level"]); ok && o.OnLevel != nil {
			a.invoke("speechLevel", "", func() { o.OnLevel(level) })
		}
	case "end":
		if o.OnEnd != nil {
			a.invoke("speechEnd", "", o.OnEnd)
		}
	case "result":
		r := SpeechResult{Supported: ev["supported"] != false, Text: text}
		r.Code, _ = ev["code"].(string)
		r.Error, _ = ev["error"].(string)
		s.finish(r)
	}
}

// KeepAliveOptions are the ongoing notification's title (the app's name when empty) and text.
type KeepAliveOptions struct{ Title, Text string }

// KeepAliveResult: Supported is false where nothing is needed (desktops never suspend a running
// app); Error when Android could not start the service (declare FOREGROUND_SERVICE and
// FOREGROUND_SERVICE_SPECIAL_USE).
type KeepAliveResult struct {
	Supported bool
	Error     string
}

// KeepAliveHold is a hold on the app running in the background (KeepAlive).
type KeepAliveHold struct {
	app      *App
	options  KeepAliveOptions
	released bool
}

// KeepAlive keeps the app running in the background while held: on Android a foreground service
// with an ongoing notification (the latest Update's title and text) until the last Release;
// Supported false on desktops. It blocks until native answers: call it from a goroutine.
func (a *App) KeepAlive(o KeepAliveOptions) (*KeepAliveHold, KeepAliveResult, error) {
	h := &KeepAliveHold{app: a, options: o}
	d := a.devices()
	d.mu.Lock()
	d.holds = append(d.holds, h)
	d.mu.Unlock()
	r, err := a.syncKeepAlive()
	return h, r, err
}

// Update shows o in the notification and makes this hold the one it shows.
func (h *KeepAliveHold) Update(o KeepAliveOptions) (KeepAliveResult, error) {
	d := h.app.devices()
	d.mu.Lock()
	if h.released {
		d.mu.Unlock()
		return KeepAliveResult{}, errors.New("tarve: keepAlive was released")
	}
	h.options = o
	for i, other := range d.holds {
		if other == h {
			d.holds = append(append(d.holds[:i:i], d.holds[i+1:]...), h)
			break
		}
	}
	d.mu.Unlock()
	return h.app.syncKeepAlive()
}

// Release ends this hold; the last one ends the service.
func (h *KeepAliveHold) Release() error {
	d := h.app.devices()
	d.mu.Lock()
	if h.released {
		d.mu.Unlock()
		return nil
	}
	h.released = true
	for i, other := range d.holds {
		if other == h {
			d.holds = append(d.holds[:i:i], d.holds[i+1:]...)
			break
		}
	}
	d.mu.Unlock()
	_, err := h.app.syncKeepAlive()
	if err != nil {
		h.app.reportError("listener:keepAlive", err)
	}
	return nil
}

func (a *App) syncKeepAlive() (KeepAliveResult, error) {
	d := a.devices()
	d.mu.Lock()
	var shown *KeepAliveHold
	if len(d.holds) > 0 {
		shown = d.holds[len(d.holds)-1]
	}
	ask := shown != nil && !d.asked
	if ask {
		d.asked = true
	}
	command := S{"type": "keepAlive", "active": shown != nil, "title": "", "text": ""}
	if shown != nil {
		command["title"], command["text"] = shown.options.Title, shown.options.Text
	}
	d.mu.Unlock()
	// Android 13+ shows the notification only with POST_NOTIFICATIONS; the service runs either way.
	if ask {
		a.permissions("request", []string{"POST_NOTIFICATIONS"})
	}
	ev, err := a.deviceRequest(command, 10*time.Second)
	if err != nil {
		return KeepAliveResult{}, err
	}
	r := KeepAliveResult{Supported: ev["supported"] == true}
	r.Error, _ = ev["error"].(string)
	return r, nil
}

// dispose stops every watch, dictation and keep-alive hold: the app closed.
func (d *deviceRequests) dispose(a *App) {
	if d == nil {
		return
	}
	d.mu.Lock()
	d.watches = map[string]func(PositionResult){}
	held := len(d.holds) > 0
	d.holds = nil
	sessions := make([]*SpeechSession, 0, len(d.sessions))
	for _, s := range d.sessions {
		sessions = append(sessions, s)
	}
	d.mu.Unlock()
	if held {
		a.bridge.send(appendValue(nil, S{"type": "keepAlive", "requestId": requestID(), "active": false}))
	}
	for _, s := range sessions {
		s.finish(SpeechResult{Supported: true, Code: "unavailable", Error: "The app closed"})
	}
}

// SecureStoreResult: Supported is false where the platform has no secure storage (macOS and
// Linux for now); Error when it failed.
type SecureStoreResult struct {
	Supported bool
	Error     string
}

// SecureStore keeps secrets sealed with a key only this app on this device can use (Android
// Keystore, Windows DPAPI): a copied data folder cannot be opened elsewhere. Aliases are 1-64
// letters, digits, '.', '_' or '-'. Its calls block until native answers: call them from a goroutine.
type SecureStore struct {
	app       *App
	directory string
}

var secureAlias = regexp.MustCompile(`^[A-Za-z0-9._-]{1,64}$`)

func checkAlias(alias string) error {
	if !secureAlias.MatchString(alias) {
		return errors.New("tarve: secureStore alias must be 1-64 letters, digits, '.', '_' or '-'")
	}
	return nil
}

// SecureStore is the app's secure store, keeping the sealed bytes in <config>/secure-store.
func (a *App) SecureStore() *SecureStore {
	return &SecureStore{app: a, directory: filepath.Join(AppConfigDirectory(""), "secure-store")}
}

func (s *SecureStore) path(alias string) string { return filepath.Join(s.directory, alias+".sealed") }

func (s *SecureStore) request(action, alias string, data []byte) (map[string]any, error) {
	command := S{"type": "secureStore", "action": action, "alias": alias}
	if data != nil {
		command["data"] = base64.StdEncoding.EncodeToString(data)
	}
	return s.app.deviceRequest(command, 30*time.Second)
}

func storeResult(ev map[string]any) SecureStoreResult {
	r := SecureStoreResult{Supported: ev["supported"] == true}
	r.Error, _ = ev["error"].(string)
	return r
}

// eventBytes decodes an event's bytes (base64).
func eventBytes(v any) ([]byte, bool) {
	s, ok := v.(string)
	if !ok {
		return nil, false
	}
	b, err := base64.StdEncoding.DecodeString(s)
	return b, err == nil
}

// Seal seals data under alias.
func (s *SecureStore) Seal(alias string, data []byte) (SecureStoreResult, error) {
	if err := checkAlias(alias); err != nil {
		return SecureStoreResult{}, err
	}
	if data == nil {
		data = []byte{}
	}
	ev, err := s.request("seal", alias, data)
	if err != nil {
		return SecureStoreResult{}, err
	}
	sealed, ok := eventBytes(ev["data"])
	if !ok || ev["error"] != nil {
		return storeResult(ev), nil
	}
	path := s.path(alias)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return SecureStoreResult{}, err
	}
	if err := os.WriteFile(path+".tmp", sealed, 0o600); err != nil {
		return SecureStoreResult{}, err
	}
	if err := os.Rename(path+".tmp", path); err != nil {
		return SecureStoreResult{}, err
	}
	return storeResult(ev), nil
}

// Open returns what Seal stored under alias; data is nil when nothing is (or on Error).
func (s *SecureStore) Open(alias string) (SecureStoreResult, []byte, error) {
	if err := checkAlias(alias); err != nil {
		return SecureStoreResult{}, nil, err
	}
	sealed, err := os.ReadFile(s.path(alias))
	if errors.Is(err, os.ErrNotExist) {
		return SecureStoreResult{Supported: true}, nil, nil
	} else if err != nil {
		return SecureStoreResult{}, nil, err
	}
	ev, err := s.request("open", alias, sealed)
	if err != nil {
		return SecureStoreResult{}, nil, err
	}
	r := storeResult(ev)
	if data, ok := eventBytes(ev["data"]); ok && r.Error == "" {
		return r, data, nil
	}
	return r, nil, nil
}

// Has reports whether something is sealed under alias.
func (s *SecureStore) Has(alias string) bool {
	if checkAlias(alias) != nil {
		panic("tarve: secureStore alias must be 1-64 letters, digits, '.', '_' or '-'")
	}
	_, err := os.Stat(s.path(alias))
	return err == nil
}

// Delete forgets alias: the sealed bytes and, on Android, the key.
func (s *SecureStore) Delete(alias string) (SecureStoreResult, error) {
	if err := checkAlias(alias); err != nil {
		return SecureStoreResult{}, err
	}
	os.Remove(s.path(alias))
	ev, err := s.request("delete", alias, nil)
	if err != nil {
		return SecureStoreResult{}, err
	}
	return storeResult(ev), nil
}

// WebSignInOptions: URL is the sign-in page, CookieURL whose cookies to return, Cookies the names
// any of which marks the sign-in done.
type WebSignInOptions struct {
	URL, CookieURL string
	Cookies        []string
}

// WebSignIn (Android) opens URL in the system WebView inside the app, from an empty cookie jar,
// and returns the Cookie header of CookieURL once one of Cookies is set there; ok is false when the
// user backs out. Other platforms fail. It blocks until then: call it from a goroutine.
func (a *App) WebSignIn(o WebSignInOptions) (cookie string, ok bool, err error) {
	if !strings.HasPrefix(o.URL, "https://") || !strings.HasPrefix(o.CookieURL, "https://") || len(o.Cookies) == 0 {
		return "", false, errors.New("tarve: webSignIn needs https url and cookieUrl and at least one cookie name")
	}
	ev, err := a.Request(S{"type": "webSignIn", "url": o.URL, "cookieUrl": o.CookieURL, "cookies": stringList(o.Cookies)}, 0)
	if err != nil {
		return "", false, err
	}
	if ev["type"] != "webSignIn" {
		return "", false, errors.New("tarve: unexpected native sign-in response")
	}
	if msg, _ := ev["error"].(string); msg != "" {
		return "", false, errors.New(msg)
	}
	cookie, ok = ev["cookie"].(string)
	return cookie, ok, nil
}
