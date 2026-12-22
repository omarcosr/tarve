package tarve

import (
	"encoding/base64"
	"encoding/json"
	"io/fs"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"
)

// reply is a native answer to command: its type and requestId with fields.
func reply(command map[string]any, fields map[string]any) string {
	out := map[string]any{"type": command["type"], "requestId": command["requestId"]}
	for k, v := range fields {
		out[k] = v
	}
	raw, _ := json.Marshal(out)
	return string(raw)
}

func receive[T any](t *testing.T, ch <-chan T, what string) T {
	t.Helper()
	select {
	case v := <-ch:
		return v
	case <-time.After(5 * time.Second):
		t.Fatalf("no %s", what)
		panic("unreachable")
	}
}

// withoutRequestID is a command as the test compares it: its fresh requestId left out.
func withoutRequestID(command map[string]any) map[string]any {
	out := map[string]any{}
	for k, v := range command {
		if k != "requestId" {
			out[k] = v
		}
	}
	return out
}

// Notifications: a notify command as notifications.ts sends it (generated ids n1-<run>, n2-<run>…), the
// onClick a notificationClick runs once, a place unsupported on desktops, and a notification for
// later shown by a timer unless cancelled.
func TestNotifyCommandsClicksAndSchedules(t *testing.T) {
	notified := make(chan map[string]any, 8)
	answer := func(c map[string]any) string {
		if c["type"] == "notify" {
			notified <- c
		}
		return ""
	}
	clicked := make(chan string, 4)
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	var place NotifyResult
	onApp(t, a, func() {
		a.Notify("Hi", "there", func() { clicked <- "first" })
		a.NotifyWith(NotifyOptions{Title: "Named", ID: "mail-1", OnClick: func() { clicked <- "named" }})
		place = a.NotifyWith(NotifyOptions{Title: "Home", Place: &NotificationPlace{Latitude: 1, Longitude: 2}})
		a.NotifyWith(NotifyOptions{Title: "Later", ID: "later", At: time.Now().Add(time.Millisecond)})
		a.NotifyWith(NotifyOptions{Title: "Never", ID: "never", At: time.Now().Add(time.Hour)})
		a.CancelNotification("never")
	})
	if place.Supported {
		t.Error("a place notification was supported on a desktop")
	}
	var got []map[string]any
	for range 3 {
		select {
		case c := <-notified:
			got = append(got, c)
		case <-time.After(5 * time.Second):
			t.Fatalf("notify commands %v, want 3", got)
		}
	}
	madeUp, _ := got[0]["id"].(string)
	if !strings.HasPrefix(madeUp, "n1-") {
		t.Fatalf("the id made up is %q", madeUp)
	}
	want := []map[string]any{
		{"type": "notify", "title": "Hi", "body": "there", "id": madeUp},
		{"type": "notify", "title": "Named", "body": "", "id": "mail-1"},
		{"type": "notify", "title": "Later", "body": "", "id": "later"},
	}
	// What Windows runs for a click once the app has exited, as notifications.ts sends it.
	if runtime.GOOS == "windows" {
		exe, _ := os.Executable()
		for _, command := range want {
			command["launch"] = []any{exe}
		}
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("notify commands %v, want %v", got, want)
	}
	bridge.events <- `{"type":"notificationClick","id":"mail-1"}`
	bridge.events <- `{"type":"notificationClick","id":"mail-1"}`
	bridge.events <- `{"type":"notificationClick","id":"` + madeUp + `"}`
	for _, want := range []string{"named", "first"} {
		select {
		case got := <-clicked:
			if got != want {
				t.Fatalf("click ran %s, want %s", got, want)
			}
		case <-time.After(5 * time.Second):
			t.Fatalf("the %s click did not run", want)
		}
	}
	if !panics(func() { a.NotifyWith(NotifyOptions{}) }) {
		t.Error("a notification without a title did not panic")
	}
}

// Share, Authenticate and KeepAlive send device.ts's requests and read their answers.
func TestShareAuthenticateAndKeepAliveRequests(t *testing.T) {
	var mu sync.Mutex
	var asked []map[string]any
	answer := func(c map[string]any) string {
		id, _ := c["requestId"].(string)
		if id == "" {
			return ""
		}
		if c["type"] == "permissions" {
			return `{"type":"permissions","requestId":"` + id + `","results":{"POST_NOTIFICATIONS":"granted"}}`
		}
		mu.Lock()
		asked = append(asked, withoutRequestID(c))
		mu.Unlock()
		switch c["type"] {
		case "share":
			return `{"type":"share","requestId":"` + id + `","supported":false,"error":"no share sheet"}`
		case "authenticate":
			return `{"type":"authenticate","requestId":"` + id + `","supported":true,"success":false,"code":"canceled"}`
		case "keepAlive":
			return `{"type":"keepAlive","requestId":"` + id + `","supported":false}`
		}
		return ""
	}
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	shared, err := a.Share(ShareOptions{Title: "T", URL: "https://example.com", Files: []string{"a.txt"}})
	if err != nil || shared != (ShareResult{Supported: false, Error: "no share sheet"}) {
		t.Fatalf("Share() = %+v, %v", shared, err)
	}
	auth, err := a.Authenticate("Unlock")
	if err != nil || auth != (AuthenticateResult{Supported: true, Code: "canceled"}) {
		t.Fatalf("Authenticate() = %+v, %v", auth, err)
	}
	hold, kept, err := a.KeepAlive(KeepAliveOptions{Title: "Sync", Text: "Uploading"})
	if err != nil || kept.Supported {
		t.Fatalf("KeepAlive() = %+v, %v", kept, err)
	}
	if err := hold.Release(); err != nil {
		t.Fatal(err)
	}
	if _, err := hold.Update(KeepAliveOptions{}); err == nil {
		t.Error("Update after Release succeeded")
	}
	if _, err := a.Share(ShareOptions{Title: "only"}); err == nil || !strings.Contains(err.Error(), "share needs text, a url or files") {
		t.Errorf("Share without content: %v", err)
	}
	if _, err := a.Authenticate(" "); err == nil {
		t.Error("Authenticate without a reason succeeded")
	}
	file, _ := filepath.Abs("a.txt")
	want := []map[string]any{
		{"type": "share", "title": "T", "url": "https://example.com", "files": []any{file}},
		{"type": "authenticate", "reason": "Unlock"},
		{"type": "keepAlive", "active": true, "title": "Sync", "text": "Uploading"},
		{"type": "keepAlive", "active": false, "title": "", "text": ""},
	}
	mu.Lock()
	defer mu.Unlock()
	if !reflect.DeepEqual(asked, want) {
		t.Fatalf("requests %v, want %v", asked, want)
	}
}

// GetCurrentPosition and WatchPosition ask for the location permission, then send device.ts's
// location commands and read the fix's optional fields; a denied permission answers without
// asking native for a fix.
func TestLocationFixesWatchesAndDenial(t *testing.T) {
	var mu sync.Mutex
	grant := "granted"
	located := make(chan map[string]any, 8)
	answer := func(c map[string]any) string {
		switch c["type"] {
		case "permissions":
			mu.Lock()
			defer mu.Unlock()
			return reply(c, map[string]any{"results": map[string]any{"ACCESS_FINE_LOCATION": grant, "ACCESS_COARSE_LOCATION": "denied"}})
		case "location":
			located <- c
			if c["action"] == "get" {
				return reply(c, map[string]any{"supported": true, "position": map[string]any{"latitude": 1.5, "longitude": -2.5, "accuracy": 12, "altitude": nil, "heading": 90, "timestamp": 1000}})
			}
		}
		return ""
	}
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	fix, err := a.GetCurrentPosition(PositionOptions{HighAccuracy: true, MaximumAge: 5 * time.Second})
	if err != nil || !fix.Supported || fix.Position == nil {
		t.Fatalf("GetCurrentPosition() = %+v, %v", fix, err)
	}
	if p := fix.Position; p.Latitude != 1.5 || p.Longitude != -2.5 || p.Accuracy != 12 || p.Altitude != nil || p.Heading == nil || *p.Heading != 90 || p.Speed != nil || p.Timestamp.UnixMilli() != 1000 {
		t.Fatalf("position %+v", p)
	}
	if got := withoutRequestID(<-located); !reflect.DeepEqual(got, map[string]any{"type": "location", "action": "get", "highAccuracy": true, "timeoutMs": 30000.0, "maximumAgeMs": 5000.0}) {
		t.Fatalf("get command %v", got)
	}

	fixes := make(chan PositionResult, 4)
	var stop func()
	onApp(t, a, func() { stop = a.WatchPosition(func(r PositionResult) { fixes <- r }, false) })
	watch := receive(t, located, "watch command")
	id, _ := watch["requestId"].(string)
	if watch["action"] != "watch" || watch["highAccuracy"] != false || id == "" {
		t.Fatalf("watch command %v", watch)
	}
	bridge.events <- `{"type":"position","watchId":"` + id + `","supported":true,"position":{"latitude":3,"longitude":4,"accuracy":5,"timestamp":2000}}`
	if r := receive(t, fixes, "watched fix"); r.Position == nil || r.Position.Latitude != 3 || r.Position.Longitude != 4 {
		t.Fatalf("watched fix %+v", r)
	}
	onApp(t, a, stop)
	if clear := receive(t, located, "clear command"); clear["action"] != "clear" || clear["requestId"] != id {
		t.Fatalf("clear command %v", clear)
	}

	mu.Lock()
	grant = "denied"
	mu.Unlock()
	denied, err := a.GetCurrentPosition(PositionOptions{})
	if err != nil || denied.Code != "denied" || !denied.Supported || denied.Position != nil {
		t.Fatalf("denied GetCurrentPosition() = %+v, %v", denied, err)
	}
	if len(located) != 0 {
		t.Fatalf("a denied fix still asked native: %v", <-located)
	}
}

// A watch's callback can stop the watch when it hears it was denied: the app goroutine goes on.
func TestWatchPositionStopsFromItsDeniedCallback(t *testing.T) {
	answer := func(c map[string]any) string {
		if c["type"] == "permissions" {
			return reply(c, map[string]any{"results": map[string]any{"ACCESS_FINE_LOCATION": "denied", "ACCESS_COARSE_LOCATION": "denied"}})
		}
		return ""
	}
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	got := make(chan PositionResult, 1)
	onApp(t, a, func() {
		var stop func()
		stop = a.WatchPosition(func(r PositionResult) { got <- r; stop() }, false)
	})
	if r := receive(t, got, "denied result"); r.Code != "denied" {
		t.Fatalf("watch result %+v, want denied", r)
	}
	onApp(t, a, func() {})
}

// RecognizeSpeech asks for the microphone, starts a session as device.ts does, runs the phase
// callbacks in order and ends with the result; Cancel sends cancel and ends with "canceled".
func TestSpeechSessionPhasesResultAndCancel(t *testing.T) {
	speech := make(chan map[string]any, 8)
	answer := func(c map[string]any) string {
		switch c["type"] {
		case "permissions":
			return reply(c, map[string]any{"results": map[string]any{"RECORD_AUDIO": "granted"}})
		case "speech":
			speech <- c
		}
		return ""
	}
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	heard := make(chan string, 8)
	session := a.RecognizeSpeech(SpeechOptions{Language: "pt-BR",
		OnReady:   func() { heard <- "ready" },
		OnPartial: func(text string) { heard <- "partial " + text },
		OnLevel:   func(level float64) { heard <- "level " + strconv.FormatFloat(level, 'f', -1, 64) },
		OnEnd:     func() { heard <- "end" }})
	start := receive(t, speech, "speech start")
	id, _ := start["sessionId"].(string)
	if !reflect.DeepEqual(start, map[string]any{"type": "speech", "action": "start", "sessionId": id, "language": "pt-BR", "partialResults": true}) || id == "" {
		t.Fatalf("start command %v", start)
	}
	for _, phase := range []string{`"phase":"ready"`, `"phase":"partial","text":"olá"`, `"phase":"level","level":0.5`, `"phase":"end"`, `"phase":"result","supported":true,"text":"olá mundo"`} {
		bridge.events <- `{"type":"speech","sessionId":"` + id + `",` + phase + `}`
	}
	for _, want := range []string{"ready", "partial olá", "level 0.5", "end"} {
		if got := receive(t, heard, want); got != want {
			t.Fatalf("callback %q, want %q", got, want)
		}
	}
	if r := receive(t, session.Result(), "speech result"); r != (SpeechResult{Supported: true, Text: "olá mundo"}) {
		t.Fatalf("result %+v", r)
	}

	canceled := a.RecognizeSpeech(SpeechOptions{})
	second := receive(t, speech, "second speech start")
	if second["partialResults"] != false || second["language"] != nil {
		t.Fatalf("second start command %v", second)
	}
	onApp(t, a, canceled.Cancel)
	if cancel := receive(t, speech, "speech cancel"); cancel["action"] != "cancel" || cancel["sessionId"] != second["sessionId"] {
		t.Fatalf("cancel command %v", cancel)
	}
	if r := receive(t, canceled.Result(), "canceled result"); r != (SpeechResult{Supported: true, Code: "canceled"}) {
		t.Fatalf("canceled result %+v", r)
	}
}

// onAndroid takes the package's Android paths until the test ends; call it before liveApp, whose
// app then ends first.
func onAndroid(t *testing.T) {
	t.Helper()
	before := androidBack
	androidBack = true
	t.Cleanup(func() { androidBack = before })
}

// A notification shown now takes the place of one of its id still scheduled, and without OnClick
// it does not keep the OnClick of the one it replaced.
func TestANotificationReplacesTheScheduledOneOfItsID(t *testing.T) {
	notified := make(chan any, 8)
	answer := func(c map[string]any) string {
		if c["type"] == "notify" {
			notified <- c["title"]
		}
		return ""
	}
	clicked := make(chan string, 4)
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	onApp(t, a, func() {
		a.NotifyWith(NotifyOptions{Title: "old", ID: "mail", At: time.Now().Add(50 * time.Millisecond), OnClick: func() { clicked <- "old" }})
		a.NotifyWith(NotifyOptions{Title: "new", ID: "mail"})
		a.NotifyWith(NotifyOptions{Title: "after", ID: "after", At: time.Now().Add(100 * time.Millisecond), OnClick: func() { clicked <- "after" }})
	})
	for _, want := range []string{"new", "after"} {
		if got := receive(t, notified, want); got != want {
			t.Fatalf("notified %v, want %v", got, want)
		}
	}
	bridge.events <- `{"type":"notificationClick","id":"mail"}`
	bridge.events <- `{"type":"notificationClick","id":"after"}`
	if got := receive(t, clicked, "click"); got != "after" {
		t.Fatalf("a click on the new notification ran the OnClick of the %s one", got)
	}
}

// Ids made up in one run are not another run's: on Android a notification scheduled without an ID
// stays armed after the app ended, and the next run's first one must not take its place.
func TestMadeUpNotificationIDsNameTheirRun(t *testing.T) {
	ids := map[any]bool{}
	for range 2 {
		notified := make(chan any, 1)
		a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, func(c map[string]any) string {
			if c["type"] == "notify" {
				notified <- c["id"]
			}
			return ""
		})
		onApp(t, a, func() { a.Notify("reminder", "", nil) })
		ids[receive(t, notified, "notification")] = true
	}
	if len(ids) != 2 {
		t.Fatalf("two runs made up the same id: %v", ids)
	}
}

// On Android a notification cancelled or replaced while the permission prompt is open is not armed
// once the prompt is answered.
func TestAnAlarmCancelledDuringThePermissionPromptIsNotArmed(t *testing.T) {
	onAndroid(t)
	asked := make(chan map[string]any, 8)
	scheduled := make(chan [2]any, 8)
	answer := func(c map[string]any) string {
		switch c["type"] {
		case "permissions":
			asked <- c
		case "scheduleNotification":
			scheduled <- [2]any{c["action"], c["title"]}
		}
		return ""
	}
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	later := time.Now().Add(time.Hour)
	onApp(t, a, func() {
		a.NotifyWith(NotifyOptions{Title: "cancelled", ID: "a", At: later})
		a.CancelNotification("a")
		a.NotifyWith(NotifyOptions{Title: "replaced", ID: "b", At: later})
		a.NotifyWith(NotifyOptions{Title: "kept", ID: "b", At: later})
	})
	for range 3 {
		bridge.events <- reply(receive(t, asked, "permission prompt"), map[string]any{"results": map[string]any{"POST_NOTIFICATIONS": "granted"}})
	}
	for {
		if got := receive(t, scheduled, "the kept alarm"); got[0] == "set" {
			if got[1] != "kept" {
				t.Fatalf("armed %v", got[1])
			}
			break
		}
	}
	onApp(t, a, func() {})
	for len(scheduled) > 0 {
		if got := <-scheduled; got[0] == "set" {
			t.Fatalf("also armed %v", got[1])
		}
	}
}

// A dictation stopped while the microphone prompt is open: on Android it ends with "no-speech" and
// never starts; elsewhere it starts and stops, so that native tells whether it has a recogniser.
func TestADictationStoppedDuringThePermissionPrompt(t *testing.T) {
	for _, android := range []bool{true, false} {
		t.Run("android="+strconv.FormatBool(android), func(t *testing.T) {
			if android {
				onAndroid(t)
			}
			asked := make(chan map[string]any, 1)
			speech := make(chan any, 8)
			answer := func(c map[string]any) string {
				switch c["type"] {
				case "permissions":
					asked <- c
				case "speech":
					speech <- c["action"]
				}
				return ""
			}
			a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
			session := a.RecognizeSpeech(SpeechOptions{})
			prompt := receive(t, asked, "microphone prompt")
			onApp(t, a, session.Stop)
			granted := reply(prompt, map[string]any{"results": map[string]any{"RECORD_AUDIO": "granted"}})
			if !android {
				bridge.events <- granted
				for _, want := range []string{"start", "stop"} {
					if got := receive(t, speech, want); got != want {
						t.Fatalf("speech action %v, want %v", got, want)
					}
				}
				return
			}
			if r := receive(t, session.Result(), "result"); r.Code != "no-speech" || !r.Supported {
				t.Fatalf("result %+v", r)
			}
			bridge.events <- granted
			select {
			case got := <-speech:
				t.Fatalf("the microphone got %v after Stop", got)
			case <-time.After(100 * time.Millisecond):
			}
		})
	}
}

// SecureStore seals through native and keeps the sealed bytes under the config directory; Open
// hands them back to native, Delete forgets both, and a bad alias fails before native is asked.
func TestSecureStoreSealsOpensAndDeletes(t *testing.T) {
	config := t.TempDir()
	t.Setenv("APPDATA", config)
	t.Setenv("XDG_CONFIG_HOME", config)
	t.Setenv("HOME", config)
	var mu sync.Mutex
	var asked []map[string]any
	answer := func(c map[string]any) string {
		if c["type"] != "secureStore" {
			return ""
		}
		mu.Lock()
		asked = append(asked, withoutRequestID(c))
		mu.Unlock()
		fields := map[string]any{"supported": true}
		if data, ok := c["data"].(string); ok {
			raw, _ := base64.StdEncoding.DecodeString(data)
			slices.Reverse(raw)
			fields["data"] = base64.StdEncoding.EncodeToString(raw)
		}
		return reply(c, fields)
	}
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	store := a.SecureStore()
	if store.Has("token") {
		t.Fatal("an empty store has a token")
	}
	if r, err := store.Seal("token", []byte("secret")); err != nil || r != (SecureStoreResult{Supported: true}) {
		t.Fatalf("Seal() = %+v, %v", r, err)
	}
	if !store.Has("token") {
		t.Fatal("a sealed token is missing")
	}
	var sealedPath string
	filepath.WalkDir(config, func(path string, d fs.DirEntry, err error) error {
		if d != nil && d.Name() == "token.sealed" {
			sealedPath = path
		}
		return nil
	})
	if sealed, err := os.ReadFile(sealedPath); err != nil || string(sealed) != "terces" || filepath.Base(filepath.Dir(sealedPath)) != "secure-store" {
		t.Fatalf("sealed file %q: %q, %v", sealedPath, sealed, err)
	}
	if r, data, err := store.Open("token"); err != nil || r != (SecureStoreResult{Supported: true}) || string(data) != "secret" {
		t.Fatalf("Open() = %+v, %q, %v", r, data, err)
	}
	if r, err := store.Delete("token"); err != nil || !r.Supported {
		t.Fatalf("Delete() = %+v, %v", r, err)
	}
	if store.Has("token") {
		t.Fatal("a deleted token is still there")
	}
	if r, data, err := store.Open("token"); err != nil || data != nil || !r.Supported {
		t.Fatalf("Open() after Delete = %+v, %q, %v", r, data, err)
	}
	if _, err := store.Seal("bad/alias", nil); err == nil {
		t.Fatal("a bad alias sealed")
	}
	encode := base64.StdEncoding.EncodeToString
	want := []map[string]any{
		{"type": "secureStore", "action": "seal", "alias": "token", "data": encode([]byte("secret"))},
		{"type": "secureStore", "action": "open", "alias": "token", "data": encode([]byte("terces"))},
		{"type": "secureStore", "action": "delete", "alias": "token"},
	}
	mu.Lock()
	defer mu.Unlock()
	if !reflect.DeepEqual(asked, want) {
		t.Fatalf("requests %v, want %v", asked, want)
	}
}

// The clipboard reads and writes text through app.ts's clipboard requests and fails as it does
// when native cannot reach the clipboard.
func TestClipboardReadsWritesAndFails(t *testing.T) {
	written := make(chan map[string]any, 4)
	answer := func(c map[string]any) string {
		if c["type"] != "clipboard" {
			return ""
		}
		switch {
		case c["action"] == "read":
			return reply(c, map[string]any{"supported": true, "text": "copied"})
		case c["text"] == "fail":
			return reply(c, map[string]any{"supported": true, "error": "no display"})
		}
		written <- withoutRequestID(c)
		return reply(c, map[string]any{"supported": true})
	}
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	if text, ok, err := a.Clipboard().ReadText(); text != "copied" || !ok || err != nil {
		t.Fatalf("ReadText() = %q, %v, %v", text, ok, err)
	}
	if err := a.Clipboard().WriteText("hello"); err != nil {
		t.Fatal(err)
	}
	if got := receive(t, written, "write request"); !reflect.DeepEqual(got, map[string]any{"type": "clipboard", "action": "write", "format": "text", "text": "hello"}) {
		t.Fatalf("write request %v", got)
	}
	if err := a.Clipboard().WriteText("fail"); err == nil || err.Error() != "tarve: clipboard write text: no display" {
		t.Fatalf("failed write: %v", err)
	}
}

// WebSignIn sends requests.ts's webSignIn request and returns the cookie, nothing when the user
// backed out, or native's error; options without https URLs or cookie names fail at once.
func TestWebSignInCookieBackOutAndErrors(t *testing.T) {
	asked := make(chan map[string]any, 4)
	answer := func(c map[string]any) string {
		if c["type"] != "webSignIn" {
			return ""
		}
		asked <- withoutRequestID(c)
		switch c["url"] {
		case "https://example.com/login":
			return reply(c, map[string]any{"cookie": "sid=1"})
		case "https://example.com/broken":
			return reply(c, map[string]any{"error": "webview unavailable"})
		}
		return reply(c, map[string]any{"cookie": nil})
	}
	a, _ := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{}, answer)
	options := WebSignInOptions{URL: "https://example.com/login", CookieURL: "https://example.com", Cookies: []string{"sid"}}
	if cookie, ok, err := a.WebSignIn(options); cookie != "sid=1" || !ok || err != nil {
		t.Fatalf("WebSignIn() = %q, %v, %v", cookie, ok, err)
	}
	if got := receive(t, asked, "webSignIn request"); !reflect.DeepEqual(got, map[string]any{"type": "webSignIn", "url": "https://example.com/login", "cookieUrl": "https://example.com", "cookies": []any{"sid"}}) {
		t.Fatalf("webSignIn request %v", got)
	}
	options.URL = "https://example.com/other"
	if cookie, ok, err := a.WebSignIn(options); cookie != "" || ok || err != nil {
		t.Fatalf("backed-out WebSignIn() = %q, %v, %v", cookie, ok, err)
	}
	options.URL = "https://example.com/broken"
	if _, _, err := a.WebSignIn(options); err == nil || err.Error() != "webview unavailable" {
		t.Fatalf("failed WebSignIn: %v", err)
	}
	for _, bad := range []WebSignInOptions{{URL: "http://example.com", CookieURL: "https://example.com", Cookies: []string{"sid"}}, {URL: "https://example.com", CookieURL: "https://example.com"}} {
		if _, _, err := a.WebSignIn(bad); err == nil {
			t.Errorf("WebSignIn(%+v) succeeded", bad)
		}
	}
}
