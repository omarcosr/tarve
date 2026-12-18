package tarve

import (
	"fmt"
	"os"
	"runtime"
	"sync/atomic"
)

// launchDirectory is the directory the program was started in, noted as the package loads: a
// relaunch starts from it.
var launchDirectory, launchDirectoryErr = os.Getwd()

// QuitRequest is OnQuitRequest's event: PreventDefault keeps the app running.
type QuitRequest struct {
	// Reason is what asked: "app" (Quit), "signal" (Ctrl+C, SIGTERM) or "relaunch" (Relaunch).
	Reason    string
	prevented bool
}

func (r *QuitRequest) PreventDefault()        { r.prevented = true }
func (r *QuitRequest) DefaultPrevented() bool { return r.prevented }

// SessionEnd is OnSessionEnd's event: why the OS ends the session, "logoff", "shutdown" (also a
// reboot) or "close" (Windows' Restart Manager, an installer, closes the app).
type SessionEnd struct {
	Reason string
	// Expired is closed once the session stopped waiting for the handlers (the hold ran out): the
	// app quits and the session goes on ending, so a handler still saving may be cut short.
	Expired <-chan struct{}
}

// RelaunchOptions mirror @tarve/core RelaunchOptions.
type RelaunchOptions struct {
	// Cleanup runs once the app closed, before the program starts again. One that panics is
	// reported to OnError, and the program starts again all the same, unless a stop signal
	// (Ctrl+C, SIGTERM) quit the app before the relaunch or came during it, or the app ended with
	// an error (Run returns it): then nothing starts. Closed closes after it: a Cleanup that waits
	// for it never returns.
	Cleanup func()
}

// relaunchState values: a relaunch asked for, and one a stop signal came during.
const (
	relaunchUnderWay int32 = 1 + iota
	relaunchStopped
)

type handlerEntry[F any] struct {
	id int
	fn F
}

// appLifecycle is the app's life beyond its window, as @tarve/core's app/quit.ts.
type appLifecycle struct {
	nextID     int
	quit       []handlerEntry[func(*QuitRequest)]
	lastWindow []handlerEntry[func()]
	sessionEnd []handlerEntry[func(SessionEnd)]
	quitting   bool
	// stopped: a stop signal quit the app; a relaunch asked for later starts nothing.
	stopped     bool
	relaunching *RelaunchOptions
	// relaunchState is 0, relaunchUnderWay or relaunchStopped; the signals' goroutine stops it.
	relaunchState atomic.Int32
	// closesSent counts the close commands sent: under KeepRunning the app is not closing after one.
	closesSent int
}

func addHandler[F any](list *[]handlerEntry[F], next *int, fn F) func() {
	*next++
	id := *next
	*list = append(*list, handlerEntry[F]{id, fn})
	return func() {
		for i, entry := range *list {
			if entry.id == id {
				*list = append((*list)[:i:i], (*list)[i+1:]...)
				return
			}
		}
	}
}

func (a *App) noteCloseSent() {
	a.lifecycle.closesSent++
	if !a.options.KeepRunning {
		a.closing = true
	}
}

// Quit asks the app to quit: every OnQuitRequest handler runs, and unless one calls PreventDefault
// (or panics) the app and its window close, also under KeepRunning. It reports whether the app quits;
// one already closing (Close, a quit under way) or closed quits without asking. Call it on the app's
// goroutine (from a handler, or through Post).
func (a *App) Quit() bool { return a.quit("app") }

func (a *App) quit(reason string) bool {
	if a.lifecycle.quitting || a.closing || a.ended {
		return true
	}
	request := &QuitRequest{Reason: reason}
	for _, entry := range append([]handlerEntry[func(*QuitRequest)]{}, a.lifecycle.quit...) {
		// A handler that cannot decide keeps the app, as a failed onCloseRequest keeps the window.
		if !a.invoke("quitRequest", "", func() { entry.fn(request) }) {
			request.prevented = true
		}
	}
	if request.prevented {
		a.Update()
		return false
	}
	a.lifecycle.quitting = true
	if a.sendInternal(S{"type": "quit"}) {
		a.closing = true
	}
	return true
}

// OnQuitRequest hears every request to quit the app: Quit (Reason "app"), Ctrl+C or SIGTERM
// ("signal"; a second signal exits at once), Relaunch ("relaunch"). PreventDefault keeps the app
// running. Closing the window asks its onCloseRequest instead. The returned function removes it.
func (a *App) OnQuitRequest(handler func(*QuitRequest)) func() {
	return addHandler(&a.lifecycle.quit, &a.lifecycle.nextID, handler)
}

// OnLastWindowClosed hears, under KeepRunning, the window closing: the app keeps running.
func (a *App) OnLastWindowClosed(listener func()) func() {
	return addHandler(&a.lifecycle.lastWindow, &a.lifecycle.nextID, listener)
}

// OnSessionEnd hears the OS ending the session (Windows: logoff, shutdown, an installer's Restart
// Manager; Linux: shutdown and reboot through logind, which holds a delay inhibitor while a handler
// is registered; a logout is none, and sends SIGTERM only with logind's KillUserProcesses=yes). The
// session waits until every handler returned, for at most 4 s on Windows and logind's
// InhibitDelayMaxSec on Linux (5 s by default), then closes SessionEnd.Expired and the app quits
// without asking OnQuitRequest: save in the handler, where native requests (Request) are answered
// meanwhile (on Windows ahead of input that came before them: input waits for the hold's end); one
// still waiting when the app quits fails. Elsewhere registering reports an error. The returned
// function removes it.
func (a *App) OnSessionEnd(handler func(SessionEnd)) func() {
	remove := addHandler(&a.lifecycle.sessionEnd, &a.lifecycle.nextID, handler)
	if len(a.lifecycle.sessionEnd) == 1 {
		a.sendPublic(S{"type": "sessionEnd", "watch": true})
	}
	return func() {
		before := len(a.lifecycle.sessionEnd)
		remove()
		if before == 1 && len(a.lifecycle.sessionEnd) == 0 {
			a.sendPublic(S{"type": "sessionEnd", "watch": false})
		}
	}
}

// Relaunch (Windows, Linux) quits the app (OnQuitRequest with Reason "relaunch" may keep it) and,
// once it closed, runs Cleanup, releases the single-instance lock and starts the program again with
// the arguments it was started with, from the directory it was started in, on its own; Closed
// closes then. Run then returns, nil once the new process started (return from main: the old
// process ends), or the error that kept it from starting. A stop signal during the relaunch, or an
// error that ended the app, lets Cleanup run and starts nothing. False when a handler kept the
// app, or when a stop signal quit it already (Cleanup still runs, and nothing starts); an error,
// before anything quits, where it is not supported (macOS, Android).
func (a *App) Relaunch(options RelaunchOptions) (bool, error) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		return false, fmt.Errorf("tarve: relaunch is not supported on %s", runtime.GOOS)
	}
	if launchDirectoryErr != nil {
		return false, fmt.Errorf("tarve: relaunch: the directory the program started in: %w", launchDirectoryErr)
	}
	if a.lifecycle.relaunching != nil {
		return a.lifecycle.relaunchState.Load() != relaunchStopped, nil
	}
	if !a.quit("relaunch") {
		return false, nil
	}
	a.lifecycle.relaunching = &options
	if a.lifecycle.stopped {
		a.lifecycle.relaunchState.Store(relaunchStopped)
		return false, nil
	}
	a.lifecycle.relaunchState.Store(relaunchUnderWay)
	return true, nil
}

// stopSignal is the first stop signal: a relaunch under way still cleans up, then starts nothing;
// the app is asked to quit as Quit does, and once that quit it, a relaunch asked for later starts
// nothing either. Safe from any goroutine.
func (a *App) stopSignal() {
	a.lifecycle.relaunchState.CompareAndSwap(relaunchUnderWay, relaunchStopped)
	a.Post(func() {
		if a.quit("signal") {
			a.lifecycle.stopped = true
			a.lifecycle.relaunchState.CompareAndSwap(relaunchUnderWay, relaunchStopped)
		}
	})
}

// relaunchAfterRun starts the program again after Relaunch, once Run's app finished.
func (a *App) relaunchAfterRun() error {
	options := a.lifecycle.relaunching
	if options == nil {
		return nil
	}
	// Closed with the relaunch: an app that exits once Closed closes leaves the new process running.
	defer close(a.closed)
	if options.Cleanup != nil {
		a.invoke("relaunch:cleanup", "", options.Cleanup)
	}
	if a.lifecycle.relaunchState.Load() == relaunchStopped || a.fatal != nil {
		return nil
	}
	releaseInstances()
	return a.bridge.send(appendValue(nil, S{"type": "relaunch", "cwd": launchDirectory}))
}

func (a *App) lastWindowClosed() {
	for _, entry := range append([]handlerEntry[func()]{}, a.lifecycle.lastWindow...) {
		a.invoke("lastWindowClosed", "", entry.fn)
	}
	a.Update()
}

func (a *App) sessionEnd(reason string, expired <-chan struct{}) {
	for _, entry := range append([]handlerEntry[func(SessionEnd)]{}, a.lifecycle.sessionEnd...) {
		a.invoke("sessionEnd", "", func() { entry.fn(SessionEnd{Reason: reason, Expired: expired}) })
	}
	a.sendInternal(S{"type": "sessionEndReady"})
}
