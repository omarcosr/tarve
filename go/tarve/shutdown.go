package tarve

import (
	"os"
	"os/signal"
	"syscall"
	"time"
)

// signalCopyWindow: a stop sent to the whole process group and also passed on by a process in it
// (npm) arrives more than once, the copies within milliseconds; a person cannot press Ctrl+C twice
// within 100 ms (finger tapping peaks near 7 a second). A signal this soon after the first is a copy of it.
const signalCopyWindow = 100 * time.Millisecond

// quitOnSignal makes Ctrl+C and SIGTERM ask the app to quit as Quit does (reason "signal";
// OnQuitRequest may keep it) instead of killing the process (on Windows Ctrl+C and Ctrl+Break
// arrive as os.Interrupt, the console's close as SIGTERM); a second one exits at once with
// 128 + its number. stop restores the default.
func (a *App) quitOnSignal() (stop func()) {
	signals := make(chan os.Signal, 1)
	signal.Notify(signals, os.Interrupt, syscall.SIGTERM)
	done := make(chan struct{})
	go func() {
		select {
		case <-signals:
			a.stopSignal()
		case <-done:
			return
		}
		first := time.Now()
		for {
			select {
			case sig := <-signals:
				if time.Since(first) >= signalCopyWindow {
					os.Exit(signalExitCode(sig))
				}
			case <-done:
				return
			}
		}
	}()
	return func() {
		signal.Stop(signals)
		close(done)
	}
}

func signalExitCode(sig os.Signal) int {
	if s, ok := sig.(syscall.Signal); ok {
		return 128 + int(s)
	}
	return 1
}
