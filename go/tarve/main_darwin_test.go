//go:build darwin

package tarve

import (
	"fmt"
	"os"
	"os/exec"
	"strings"
	"syscall"
	"testing"
	"time"
)

// TestMain runs the tests, or the app TestRequestsBeforeRunOnMacOS starts: only TestMain runs on
// the main goroutine, whose thread the window takes (main_darwin.go).
func TestMain(m *testing.M) {
	if os.Getenv("TARVE_GO_BEFORE_RUN_APP") != "" {
		os.Exit(requestsBeforeRun())
	}
	if os.Getenv("TARVE_GO_CHILD_SIGTERM_APP") != "" {
		os.Exit(childSIGTERM())
	}
	os.Exit(m.Run())
}

// childSIGTERM starts /bin/sleep once Run gave native the main thread, sends it SIGTERM, prints
// whether that ended it, then closes the app.
func childSIGTERM() int {
	app, err := CreateApp(func() Child { return Window(Props{"title": "child"}, Text(nil, "body")) }, Options{Renderer: "cpu", LowPower: true})
	if err != nil {
		fmt.Println("CreateApp:", err)
		return 1
	}
	app.Post(func() {
		go func() {
			defer app.Post(app.Close)
			cmd := exec.Command("/bin/sleep", "30")
			if err := cmd.Start(); err != nil {
				fmt.Println("start:", err)
				return
			}
			if err := cmd.Process.Signal(syscall.SIGTERM); err != nil {
				fmt.Println("signal:", err)
				return
			}
			_ = cmd.Wait()
			status, _ := cmd.ProcessState.Sys().(syscall.WaitStatus)
			fmt.Println("child ended by SIGTERM:", status.Signaled() && status.Signal() == syscall.SIGTERM)
		}()
	})
	if err := app.Run(); err != nil {
		fmt.Println("Run:", err)
		return 1
	}
	return 0
}

// requestsBeforeRun asks native for Stats before Run from the main goroutine and from another one,
// prints what each returned, then closes the app.
func requestsBeforeRun() int {
	app, err := CreateApp(func() Child { return Window(Props{"title": "before Run"}, Text(nil, "body")) }, Options{Renderer: "cpu", LowPower: true})
	if err != nil {
		fmt.Println("CreateApp:", err)
		return 1
	}
	asked := time.Now()
	_, err = app.Stats(false)
	fmt.Printf("main: %v; at once: %v\n", err, time.Since(asked) < 5*time.Second)
	answered := make(chan error, 1)
	go func() {
		_, err := app.Stats(false)
		answered <- err
	}()
	go func() {
		fmt.Println("goroutine:", <-answered)
		app.Post(app.Close)
	}()
	if err := app.Run(); err != nil {
		fmt.Println("Run:", err)
		return 1
	}
	return 0
}

// On macOS native's loop needs the main goroutine's thread, which Run gives it: a request that
// goroutine makes before Run fails at once instead of waiting for good, and one another goroutine
// makes before Run is answered once Run started.
func TestRequestsBeforeRunOnMacOS(t *testing.T) {
	if _, err := LibraryPath(); err != nil {
		t.Skip("needs the native library:", err)
	}
	cmd := exec.Command(os.Args[0], "-test.run=^$")
	cmd.Env = append(os.Environ(), "TARVE_GO_BEFORE_RUN_APP=1")
	cmd.Stderr = os.Stderr
	// An app that hangs fails the test instead of hanging it.
	timer := time.AfterFunc(60*time.Second, func() { cmd.Process.Kill() })
	defer timer.Stop()
	out, err := cmd.Output()
	want := "main: tarve: on macOS native answers requests once Run started: make it from a handler, a posted func or another goroutine; at once: true\ngoroutine: <nil>"
	if got := strings.TrimSpace(string(out)); err != nil || got != want {
		t.Fatalf("exit %v, printed:\n%s\nwant:\n%s", err, got, want)
	}
}

// While Run holds the main thread for native's loop, a child the app starts gets SIGTERM's
// default action, as without the window.
func TestChildDiesOnSIGTERMOnMacOS(t *testing.T) {
	if _, err := LibraryPath(); err != nil {
		t.Skip("needs the native library:", err)
	}
	cmd := exec.Command(os.Args[0], "-test.run=^$")
	cmd.Env = append(os.Environ(), "TARVE_GO_CHILD_SIGTERM_APP=1")
	cmd.Stderr = os.Stderr
	// An app that hangs fails the test instead of hanging it.
	timer := time.AfterFunc(60*time.Second, func() { cmd.Process.Kill() })
	defer timer.Stop()
	out, err := cmd.Output()
	if got := strings.TrimSpace(string(out)); err != nil || got != "child ended by SIGTERM: true" {
		t.Fatalf("exit %v, printed:\n%s", err, got)
	}
}
