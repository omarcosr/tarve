//go:build darwin

package tarve

import (
	"errors"
	"fmt"
	"runtime"

	"github.com/ebitengine/purego"
)

// AppKit runs only on the process main thread, which Go gives the main goroutine once an init
// locks it there: CreateApp, called from main, builds the window on that thread, and Run gives
// the thread to the native loop while the app's goroutine handles its events.
func init() { runtime.LockOSThread() }

// claimMainThread makes the calling thread, the main goroutine's, the one the window runs on,
// before tarve_start builds it there.
func (l *library) claimMainThread() error {
	if l.mainClaim == 0 || l.mainLoop == 0 || l.mainQuit == 0 {
		return errors.New("tarve: the native library has no main-thread loop (tarve_main_claim)")
	}
	if r, _, _ := purego.SyscallN(l.mainClaim, 0); status(r) != 0 {
		return fmt.Errorf("tarve: on macOS call CreateApp and Run from the main goroutine: %w", l.err())
	}
	return nil
}

// runOnMainThread runs run on a goroutine of its own while the calling goroutine, the main one,
// runs the native loop (the window) until run returned.
func runOnMainThread(l *library, run func() error) error {
	done := make(chan error, 1)
	go func() {
		err := run()
		purego.SyscallN(l.mainQuit, 0)
		done <- err
	}()
	if r, _, _ := purego.SyscallN(l.mainLoop); status(r) < 0 {
		return fmt.Errorf("tarve: on macOS call CreateApp and Run from the main goroutine: %w", l.err())
	}
	return <-done
}
