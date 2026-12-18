package tarve

import (
	"encoding/json"
	"fmt"
	"os"
	"runtime"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"
)

// quitBridge stands in for native: it records what happens in order (each command's type, join),
// ends the app on quit and after sessionEndReady as native does, and hands out the test's events.
// With holdRunsOut, the session's hold runs out before native answers a request: it tells the app
// and quits instead. With closeAfter, native closes once that is closed.
type quitBridge struct {
	mu          sync.Mutex
	log         []string
	sent        []map[string]any
	document    string
	events      chan string
	holdRunsOut bool
	closeAfter  chan struct{}
}

func newQuitBridge() *quitBridge { return &quitBridge{events: make(chan string, 16)} }

func (b *quitBridge) start(doc, _ []byte) error {
	b.document = string(doc)
	return nil
}
func (b *quitBridge) send(frame []byte) error {
	var command map[string]any
	if json.Unmarshal(frame, &command) != nil {
		return nil
	}
	b.mu.Lock()
	b.sent = append(b.sent, command)
	b.log = append(b.log, fmt.Sprint(command["type"]))
	b.mu.Unlock()
	if kind := command["type"]; kind == "quit" || kind == "sessionEndReady" {
		go func() {
			if b.closeAfter != nil {
				<-b.closeAfter
			}
			b.events <- `{"type":"closed"}`
		}()
	}
	// Native answers a request on its own.
	if id, ok := command["requestId"].(string); ok && command["type"] == "layout" {
		if b.holdRunsOut {
			go func() {
				b.events <- `{"type":"sessionEndExpired"}`
				b.events <- `{"type":"closed"}`
			}()
		} else {
			go func() { b.events <- fmt.Sprintf(`{"type":"layout","requestId":%q,"boxes":{}}`, id) }()
		}
	}
	return nil
}
func (b *quitBridge) join() error {
	b.note("join")
	return nil
}
func (b *quitBridge) note(entry string) {
	b.mu.Lock()
	b.log = append(b.log, entry)
	b.mu.Unlock()
}
func (b *quitBridge) wait(buf []byte) ([]byte, []byte, error) { return buf, []byte(<-b.events), nil }
func (b *quitBridge) putBytes([]byte) (uint32, error)         { return 1, nil }
func (b *quitBridge) releaseBytes(uint32)                     {}

// lifecycle is the log without the renders' commands.
func (b *quitBridge) lifecycle() []string {
	b.mu.Lock()
	defer b.mu.Unlock()
	var out []string
	for _, entry := range b.log {
		switch entry {
		case "patch", "setNodes", "mutate", "update", "frameRate":
		default:
			out = append(out, entry)
		}
	}
	return out
}

func quitView() Child { return Window(Props{"title": "t"}, Text(nil, "hi")) }

func TestQuitAsksEveryHandlerAndAPreventedQuitKeepsTheApp(t *testing.T) {
	bridge := newQuitBridge()
	a, err := startApp(quitView, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	keep := true
	var asked []string
	a.OnQuitRequest(func(r *QuitRequest) {
		asked = append(asked, "first "+r.Reason)
		if keep {
			r.PreventDefault()
		}
	})
	a.OnQuitRequest(func(r *QuitRequest) { asked = append(asked, fmt.Sprint("second ", r.DefaultPrevented())) })
	var answers []bool
	a.Post(func() {
		answers = append(answers, a.Quit())
		keep = false
		answers = append(answers, a.Quit(), a.Quit())
	})
	bridge.events <- `{"type":"ready"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(answers, []bool{false, true, true}) {
		t.Fatalf("Quit answered %v; want false, then true twice", answers)
	}
	if want := []string{"first app", "second true", "first app", "second false"}; !slices.Equal(asked, want) {
		t.Fatalf("handlers heard %q; want %q", asked, want)
	}
	if got, want := bridge.lifecycle(), []string{"quit", "join"}; !slices.Equal(got, want) {
		t.Fatalf("native heard %q; want %q", got, want)
	}
}

func TestAPanickingQuitHandlerKeepsTheApp(t *testing.T) {
	bridge := newQuitBridge()
	var reported []string
	a, err := startApp(quitView, Options{OnError: func(source string, err error) { reported = append(reported, source) }}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	stop := a.OnQuitRequest(func(*QuitRequest) { panic("cannot decide") })
	var answers []bool
	a.Post(func() {
		answers = append(answers, a.Quit())
		stop()
		answers = append(answers, a.Quit())
	})
	bridge.events <- `{"type":"ready"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(answers, []bool{false, true}) || !slices.Equal(reported, []string{"event-handler:quitRequest"}) {
		t.Fatalf("Quit answered %v, reported %q; want false then true, and the panic reported", answers, reported)
	}
}

func TestAQuitWhileTheAppClosesAsksNoHandler(t *testing.T) {
	bridge := newQuitBridge()
	a, err := startApp(quitView, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	var asked []string
	a.OnQuitRequest(func(r *QuitRequest) {
		asked = append(asked, r.Reason)
		r.PreventDefault()
	})
	var answers []bool
	a.Post(func() {
		a.Close()
		answers = append(answers, a.Quit())
		bridge.events <- `{"type":"closed"}`
	})
	bridge.events <- `{"type":"ready"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	// Closed, a stop signal's quit is answered the same.
	answers = append(answers, a.Quit())
	if !slices.Equal(answers, []bool{true, true}) || len(asked) != 0 {
		t.Fatalf("Quit answered %v and asked %q; want true twice, no handler asked", answers, asked)
	}
	if got, want := bridge.lifecycle(), []string{"close", "join"}; !slices.Equal(got, want) {
		t.Fatalf("native heard %q; want %q", got, want)
	}
}

func TestKeepRunningCloseLeavesTheAppRunningUntilQuit(t *testing.T) {
	bridge := newQuitBridge()
	a, err := startApp(quitView, Options{KeepRunning: true}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(bridge.document, `"keepRunning":true`) {
		t.Fatalf("the document does not ask to keep running: %s", bridge.document)
	}
	var heard []string
	a.OnLastWindowClosed(func() {
		heard = append(heard, "last window closed")
		// Not closing: a programmatic close is the window's too, and Quit ends the app.
		a.Close()
		heard = append(heard, fmt.Sprint("quit ", a.Quit()))
	})
	bridge.events <- `{"type":"ready"}`
	// The OS close button with no onCloseRequest: native closes the window itself (no
	// closeRequest) and tells the app once no window is left.
	bridge.events <- `{"type":"lastWindowClosed"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if want := []string{"last window closed", "quit true"}; !slices.Equal(heard, want) {
		t.Fatalf("heard %q; want %q", heard, want)
	}
	if got, want := bridge.lifecycle(), []string{"close", "quit", "join"}; !slices.Equal(got, want) {
		t.Fatalf("native heard %q; want %q", got, want)
	}
}

func TestWithoutKeepRunningTheDocumentDoesNotAskForIt(t *testing.T) {
	bridge := newQuitBridge()
	if _, err := startApp(quitView, Options{}, bridge); err != nil {
		t.Fatal(err)
	}
	if strings.Contains(bridge.document, "keepRunning") {
		t.Fatalf("the document asks to keep running: %s", bridge.document)
	}
}

func TestSessionEndIsFollowedWhileAHandlerListensAndAnsweredAfterIt(t *testing.T) {
	bridge := newQuitBridge()
	a, err := startApp(quitView, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	stopFirst := a.OnSessionEnd(func(e SessionEnd) { bridge.note("saved " + e.Reason) })
	stopSecond := a.OnSessionEnd(func(e SessionEnd) { bridge.note("second " + e.Reason) })
	stopSecond()
	stopFirst()
	a.OnSessionEnd(func(e SessionEnd) { bridge.note("saved again " + e.Reason) })
	bridge.events <- `{"type":"ready"}`
	bridge.events <- `{"type":"sessionEnd","reason":"logoff"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	want := []string{"sessionEnd", "sessionEnd", "sessionEnd", "saved again logoff", "sessionEndReady", "join"}
	if got := bridge.lifecycle(); !slices.Equal(got, want) {
		t.Fatalf("native heard %q; want %q", got, want)
	}
	var watches []any
	for _, command := range bridge.sent {
		if command["type"] == "sessionEnd" {
			watches = append(watches, command["watch"])
		}
	}
	if !slices.Equal(watches, []any{true, false, true}) {
		t.Fatalf("sessionEnd watch went %v; want true, false, true", watches)
	}
}

func TestASessionEndHandlerCanWaitForNativeRequests(t *testing.T) {
	bridge := newQuitBridge()
	a, err := startApp(func() Child { return Window(Props{"title": "t"}, Text(Props{"id": "label"}, "hi")) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	a.OnSessionEnd(func(SessionEnd) {
		// A timeout fails the test instead of hanging it.
		if _, err := a.Request(S{"type": "layout", "ids": []any{"label"}}, 10*time.Second); err != nil {
			t.Errorf("the request in the handler: %v", err)
		}
		bridge.note("saved")
	})
	bridge.events <- `{"type":"ready"}`
	bridge.events <- `{"type":"sessionEnd","reason":"shutdown"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	want := []string{"sessionEnd", "layout", "saved", "sessionEndReady", "join"}
	if got := bridge.lifecycle(); !slices.Equal(got, want) {
		t.Fatalf("native heard %q; want %q", got, want)
	}
}

// runWithin runs the app, failing the test at once when Run has not returned within 10 s.
func runWithin(t *testing.T, a *App) error {
	t.Helper()
	ran := make(chan error, 1)
	go func() { ran <- a.Run() }()
	select {
	case err := <-ran:
		return err
	case <-time.After(10 * time.Second):
		t.Fatal("Run did not return")
		return nil
	}
}

func TestARequestNativeLeftUnansweredFailsOnceItQuitsWhileAHandlerHoldsTheApp(t *testing.T) {
	bridge := newQuitBridge()
	bridge.holdRunsOut = true
	a, err := startApp(func() Child { return Window(Props{"title": "t"}, Text(Props{"id": "label"}, "hi")) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	var heard []string
	a.OnSessionEnd(func(e SessionEnd) {
		_, err := a.Request(S{"type": "layout", "ids": []any{"label"}}, 0)
		heard = append(heard, fmt.Sprint("request failed: ", err != nil))
		select {
		case <-e.Expired:
			heard = append(heard, "expired")
		default:
		}
		// Native is gone: a later request fails at once too.
		_, err = a.Request(S{"type": "layout", "ids": []any{"label"}}, 0)
		heard = append(heard, fmt.Sprint("later request failed: ", err != nil))
	})
	bridge.events <- `{"type":"ready"}`
	bridge.events <- `{"type":"sessionEnd","reason":"close"}`
	if err := runWithin(t, a); err != nil {
		t.Fatal(err)
	}
	if want := []string{"request failed: true", "expired", "later request failed: true"}; !slices.Equal(heard, want) {
		t.Fatalf("the handler heard %q; want %q", heard, want)
	}
}

func TestAStopSignalDuringARelaunchLetsTheCleanupFinishAndStartsNothing(t *testing.T) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		t.Skip("relaunch is Windows' and Linux's")
	}
	for _, timing := range []string{"before the app finished", "while the cleanup runs"} {
		t.Run(timing, func(t *testing.T) {
			bridge := newQuitBridge()
			a, err := startApp(quitView, Options{}, bridge)
			if err != nil {
				t.Fatal(err)
			}
			a.Post(func() {
				ok, err := a.Relaunch(RelaunchOptions{Cleanup: func() {
					if timing == "while the cleanup runs" {
						a.stopSignal()
					}
					bridge.note("cleanup")
				}})
				if !ok || err != nil {
					t.Errorf("relaunch answered %v, %v", ok, err)
				}
				if timing == "before the app finished" {
					a.stopSignal()
				}
			})
			bridge.events <- `{"type":"ready"}`
			if err := runWithin(t, a); err != nil {
				t.Fatal(err)
			}
			if got, want := bridge.lifecycle(), []string{"quit", "join", "cleanup"}; !slices.Equal(got, want) {
				t.Fatalf("native heard %q; want %q", got, want)
			}
		})
	}
}

func TestAStopSignalBeforeTheRelaunchDoesNotStopIt(t *testing.T) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		t.Skip("relaunch is Windows' and Linux's")
	}
	bridge := newQuitBridge()
	a, err := startApp(quitView, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	// A handler keeps the app through the stop; it relaunches later.
	a.OnQuitRequest(func(r *QuitRequest) {
		bridge.note("asked " + r.Reason)
		if r.Reason == "signal" {
			r.PreventDefault()
		}
	})
	a.Post(a.stopSignal)
	// Posted after the stop's quit request.
	a.Post(func() {
		a.Post(func() {
			if ok, err := a.Relaunch(RelaunchOptions{}); !ok || err != nil {
				t.Errorf("relaunch answered %v, %v", ok, err)
			}
		})
	})
	bridge.events <- `{"type":"ready"}`
	if err := runWithin(t, a); err != nil {
		t.Fatal(err)
	}
	if got, want := bridge.lifecycle(), []string{"asked signal", "asked relaunch", "quit", "join", "relaunch"}; !slices.Equal(got, want) {
		t.Fatalf("native heard %q; want %q", got, want)
	}
}

func TestAStopSignalThatQuitTheAppBeforeTheRelaunchWins(t *testing.T) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		t.Skip("relaunch is Windows' and Linux's")
	}
	bridge := newQuitBridge()
	// Native closes once the app asked for the relaunch.
	bridge.closeAfter = make(chan struct{})
	a, err := startApp(quitView, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	a.Post(a.stopSignal)
	// Posted after the stop's quit request.
	a.Post(func() {
		a.Post(func() {
			ok, err := a.Relaunch(RelaunchOptions{Cleanup: func() { bridge.note("cleanup") }})
			bridge.note(fmt.Sprint("relaunch answered ", ok, " ", err))
			close(bridge.closeAfter)
		})
	})
	bridge.events <- `{"type":"ready"}`
	if err := runWithin(t, a); err != nil {
		t.Fatal(err)
	}
	if got, want := bridge.lifecycle(), []string{"quit", "relaunch answered false <nil>", "join", "cleanup"}; !slices.Equal(got, want) {
		t.Fatalf("native heard %q; want %q", got, want)
	}
}

func TestAnAppThatEndedWithAnErrorDuringARelaunchCleansUpAndStartsNothing(t *testing.T) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		t.Skip("relaunch is Windows' and Linux's")
	}
	bridge := newQuitBridge()
	a, err := startApp(quitView, Options{OnError: func(string, error) {}}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	a.Post(func() {
		bridge.events <- `{"type":"error","message":"GPU device lost","fatal":true}`
		if ok, err := a.Relaunch(RelaunchOptions{Cleanup: func() { bridge.note("cleanup") }}); !ok || err != nil {
			t.Errorf("relaunch answered %v, %v", ok, err)
		}
	})
	bridge.events <- `{"type":"ready"}`
	if err := runWithin(t, a); err == nil || err.Error() != "GPU device lost" {
		t.Fatalf("Run returned %v; want the error that ended the app", err)
	}
	if got, want := bridge.lifecycle(), []string{"quit", "join", "cleanup"}; !slices.Equal(got, want) {
		t.Fatalf("native heard %q; want %q", got, want)
	}
}

func TestClosedClosesOnceTheRelaunchStartedTheProgram(t *testing.T) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		t.Skip("relaunch is Windows' and Linux's")
	}
	bridge := newQuitBridge()
	a, err := startApp(quitView, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	a.Post(func() {
		a.Relaunch(RelaunchOptions{Cleanup: func() {
			// An app that exits once Closed closes would end before the program started again.
			select {
			case <-a.Closed():
				bridge.note("closed before the relaunch")
			default:
			}
		}})
	})
	bridge.events <- `{"type":"ready"}`
	if err := runWithin(t, a); err != nil {
		t.Fatal(err)
	}
	select {
	case <-a.Closed():
	default:
		t.Fatal("Closed is still open after Run returned")
	}
	if got, want := bridge.lifecycle(), []string{"quit", "join", "relaunch"}; !slices.Equal(got, want) {
		t.Fatalf("native heard %q; want %q", got, want)
	}
}

func TestRelaunchCleanupThatPanicsIsReportedAndTheProgramStartsAgain(t *testing.T) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		t.Skip("relaunch is Windows' and Linux's")
	}
	bridge := newQuitBridge()
	var reported []string
	a, err := startApp(quitView, Options{OnError: func(source string, err error) { reported = append(reported, source) }}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	a.Post(func() {
		if ok, err := a.Relaunch(RelaunchOptions{Cleanup: func() { panic("disk full") }}); !ok || err != nil {
			t.Errorf("relaunch answered %v, %v", ok, err)
		}
	})
	bridge.events <- `{"type":"ready"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(reported, []string{"event-handler:relaunch:cleanup"}) {
		t.Fatalf("reported %q; want the cleanup's panic", reported)
	}
	if got, want := bridge.lifecycle(), []string{"quit", "join", "relaunch"}; !slices.Equal(got, want) {
		t.Fatalf("native heard %q; want %q", got, want)
	}
}

func TestRelaunchQuitsThenStartsAgainOnceTheAppFinishedAndCleanedUp(t *testing.T) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		t.Skip("relaunch is Windows' and Linux's")
	}
	id := fmt.Sprintf("tarve-relaunch-test-%d-%d", os.Getpid(), time.Now().UnixNano())
	instance, err := RequestSingleInstance(SingleInstanceOptions{ID: id})
	if err != nil || !instance.Primary {
		t.Fatalf("first instance: %v, primary %v", err, instance != nil && instance.Primary)
	}
	defer instance.Release()
	started, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	// The directory the app runs in changes meanwhile.
	t.Chdir(t.TempDir())
	bridge := newQuitBridge()
	a, err := startApp(quitView, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	keep := true
	a.OnQuitRequest(func(r *QuitRequest) {
		bridge.note("asked " + r.Reason)
		if keep {
			r.PreventDefault()
		}
	})
	a.Post(func() {
		if ok, err := a.Relaunch(RelaunchOptions{}); ok || err != nil {
			t.Errorf("a kept relaunch answered %v, %v", ok, err)
		}
		keep = false
		if ok, err := a.Relaunch(RelaunchOptions{Cleanup: func() { bridge.note("cleanup") }}); !ok || err != nil {
			t.Errorf("relaunch answered %v, %v", ok, err)
		}
	})
	bridge.events <- `{"type":"ready"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	want := []string{"asked relaunch", "asked relaunch", "quit", "join", "cleanup", "relaunch"}
	if got := bridge.lifecycle(); !slices.Equal(got, want) {
		t.Fatalf("native heard %q; want %q", got, want)
	}
	if relaunch := bridge.sent[len(bridge.sent)-1]; relaunch["cwd"] != started {
		t.Fatalf("relaunched from %v; want %q, where the program started", relaunch["cwd"], started)
	}
	// The new process becomes the first instance: this one let go before starting it.
	again, err := RequestSingleInstance(SingleInstanceOptions{ID: id})
	if err != nil || !again.Primary {
		t.Fatalf("after relaunch: %v, primary %v", err, again != nil && again.Primary)
	}
	again.Release()
}
