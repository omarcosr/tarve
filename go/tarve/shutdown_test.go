package tarve

import (
	"bufio"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"strings"
	"testing"
	"time"
)

// signalBridge stands in for native: ready once started, and closed once told to quit, as
// native's quit command does; mode "hang": the quit never finishes, "stdin": once stdin has a line,
// "veto": the app's OnQuitRequest keeps it running.
type signalBridge struct {
	events chan string
	mode   string
}

func (b *signalBridge) start(_, _ []byte) error {
	b.events <- `{"type":"ready"}`
	return nil
}
func (b *signalBridge) send(p []byte) error {
	if strings.Contains(string(p), `"type":"quit"`) {
		fmt.Println("native: quit")
		switch b.mode {
		case "hang":
		case "stdin":
			go func() {
				bufio.NewReader(os.Stdin).ReadString('\n')
				b.events <- `{"type":"closed"}`
			}()
		default:
			b.events <- `{"type":"closed"}`
		}
	}
	return nil
}
func (b *signalBridge) wait(buf []byte) ([]byte, []byte, error) { return buf, []byte(<-b.events), nil }
func (b *signalBridge) join() error                             { return nil }
func (b *signalBridge) putBytes([]byte) (uint32, error)         { return 1, nil }
func (b *signalBridge) releaseBytes(uint32)                     {}

// TestSignalHelperProcess is the app the signal tests start and interrupt; it does nothing in a plain run.
func TestSignalHelperProcess(t *testing.T) {
	mode := os.Getenv("TARVE_SIGNAL_HELPER")
	if mode == "" {
		return
	}
	bridge := &signalBridge{events: make(chan string, 8), mode: mode}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}, Text(nil, "hi")) }, Options{}, bridge)
	if err != nil {
		fmt.Println("start:", err)
		os.Exit(3)
	}
	if mode == "veto" {
		a.OnQuitRequest(func(r *QuitRequest) {
			fmt.Println("quit request " + r.Reason)
			r.PreventDefault()
		})
	}
	go func() {
		<-a.Ready()
		fmt.Println("ready")
	}()
	err = a.Run()
	<-a.Closed()
	fmt.Println("closed, Run returned", err)
	os.Exit(0)
}

// runInterrupted starts the helper app, interrupts it once it is ready, then runs then (given what
// waits for a printed line and what interrupts it again), and returns what it printed and its exit code.
func runInterrupted(t *testing.T, mode string, then func(waitFor func(string), interruptAgain func(), stdin io.Writer)) ([]string, int) {
	t.Helper()
	cmd := exec.Command(os.Args[0], "-test.run=^TestSignalHelperProcess$")
	cmd.Env = append(os.Environ(), "TARVE_SIGNAL_HELPER="+mode)
	cmd.Stderr = os.Stderr
	prepareInterrupt(cmd)
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	stdin, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	// A helper that ignores the signal fails the test instead of hanging it.
	timer := time.AfterFunc(30*time.Second, func() { cmd.Process.Kill() })
	defer timer.Stop()
	lines := bufio.NewScanner(stdout)
	var output []string
	waitFor := func(text string) {
		for lines.Scan() {
			output = append(output, lines.Text())
			if lines.Text() == text {
				return
			}
		}
		t.Fatalf("the app never printed %q: %q", text, output)
	}
	interruptAgain := func() {
		if err := interrupt(cmd); err != nil {
			t.Fatal(err)
		}
	}
	waitFor("ready")
	interruptAgain()
	if then != nil {
		then(waitFor, interruptAgain, stdin)
	}
	for lines.Scan() {
		output = append(output, lines.Text())
	}
	var exit *exec.ExitError
	if err := cmd.Wait(); err != nil && !errors.As(err, &exit) {
		t.Fatal(err)
	}
	return output, cmd.ProcessState.ExitCode()
}

func TestInterruptQuitsTheAppAndRunReturns(t *testing.T) {
	output, code := runInterrupted(t, "close", nil)
	want := []string{"ready", "native: quit", "closed, Run returned <nil>"}
	if strings.Join(output, "\n") != strings.Join(want, "\n") || code != 0 {
		t.Fatalf("printed %q, exit code %d; want %q and 0", output, code, want)
	}
}

// npm passes the terminal's Ctrl+C on to the program it runs, which the terminal reached too.
func TestACopyOfTheInterruptQuitsTheAppOnce(t *testing.T) {
	output, code := runInterrupted(t, "stdin", func(waitFor func(string), interruptAgain func(), stdin io.Writer) {
		waitFor("native: quit")
		interruptAgain()
		// Had the copy exited the app, it would have by now.
		time.Sleep(signalCopyWindow)
		fmt.Fprintln(stdin)
	})
	want := []string{"ready", "native: quit", "closed, Run returned <nil>"}
	if strings.Join(output, "\n") != strings.Join(want, "\n") || code != 0 {
		t.Fatalf("printed %q, exit code %d; want %q and 0", output, code, want)
	}
}

func TestSecondInterruptExitsAtOnce(t *testing.T) {
	output, code := runInterrupted(t, "hang", func(waitFor func(string), interruptAgain func(), _ io.Writer) {
		waitFor("native: quit")
		time.Sleep(signalCopyWindow)
		interruptAgain()
	})
	want := []string{"ready", "native: quit"}
	if strings.Join(output, "\n") != strings.Join(want, "\n") || code != 130 {
		t.Fatalf("printed %q, exit code %d; want %q and 130 (128 + SIGINT)", output, code, want)
	}
}

func TestAQuitHandlerKeepsTheAppOnInterruptAndASecondOneExits(t *testing.T) {
	output, code := runInterrupted(t, "veto", func(waitFor func(string), interruptAgain func(), _ io.Writer) {
		waitFor("quit request signal")
		time.Sleep(signalCopyWindow)
		interruptAgain()
	})
	want := []string{"ready", "quit request signal"}
	if strings.Join(output, "\n") != strings.Join(want, "\n") || code != 130 {
		t.Fatalf("printed %q, exit code %d; want %q and 130 (128 + SIGINT)", output, code, want)
	}
}
