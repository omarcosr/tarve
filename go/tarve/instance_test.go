package tarve

import (
	"fmt"
	"os"
	"runtime"
	"testing"
	"time"
)

func TestURLsOfPicksSchemeLinks(t *testing.T) {
	args := []string{"C:\\notes\\a.txt", "myapp://open?x=1", "file:///tmp/a", "https://example.com", "--flag"}
	if got := urlsOf(args, []string{"MyApp"}); len(got) != 1 || got[0] != "myapp://open?x=1" {
		t.Fatalf("schemes: %v", got)
	}
	if got := urlsOf(args, nil); len(got) != 2 {
		t.Fatalf("default: %v", got)
	}
}

func TestSingleInstanceForwardsLaterLaunches(t *testing.T) {
	id := fmt.Sprintf("dev.tarve.go-instance-test-%d-%d", os.Getpid(), time.Now().UnixNano())
	first, err := RequestSingleInstance(SingleInstanceOptions{ID: id, Schemes: []string{"myapp"}})
	if err != nil || !first.Primary {
		t.Fatalf("first: %v %v", first, err)
	}
	got := make(chan InstanceLaunch, 1)
	first.OnSecondInstance(func(l InstanceLaunch) { got <- l })
	address, _ := instanceAddress(id)
	pid, ok, _ := forwardLaunch(address, InstanceLaunch{Args: []string{"myapp://hello", "note.txt"}, Cwd: "/work"}, 2*time.Second)
	if !ok || pid != os.Getpid() {
		t.Fatalf("forward: pid %d ok %v", pid, ok)
	}
	select {
	case l := <-got:
		if len(l.Args) != 2 || l.Cwd != "/work" || len(l.URLs) != 1 || l.URLs[0] != "myapp://hello" {
			t.Fatalf("launch: %+v", l)
		}
	case <-time.After(3 * time.Second):
		t.Fatal("the first instance heard nothing")
	}
	second, err := RequestSingleInstance(SingleInstanceOptions{ID: id})
	if err != nil || second.Primary {
		t.Fatalf("second: %v %v", second, err)
	}
	first.Release()
	after, err := RequestSingleInstance(SingleInstanceOptions{ID: id})
	if err != nil || !after.Primary {
		t.Fatalf("after release: %v %v", after, err)
	}
	after.Release()
}

func TestSingleInstanceReleaseLeavesTheSocketOfALaunchThatTookItsPlace(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("a named pipe has no file to remove")
	}
	id := fmt.Sprintf("dev.tarve.go-instance-takeover-test-%d-%d", os.Getpid(), time.Now().UnixNano())
	first, err := RequestSingleInstance(SingleInstanceOptions{ID: id})
	if err != nil || !first.Primary {
		t.Fatalf("first: %v %v", first, err)
	}
	defer first.Release()
	address, err := instanceAddress(id)
	if err != nil {
		t.Fatal(err)
	}
	// What a launch the first instance did not answer in time does: it removes the socket and listens itself.
	if err := os.Remove(address); err != nil {
		t.Fatal(err)
	}
	second, err := RequestSingleInstance(SingleInstanceOptions{ID: id})
	if err != nil || !second.Primary {
		t.Fatalf("second: %v %v", second, err)
	}
	defer second.Release()
	first.Release()
	later, err := RequestSingleInstance(SingleInstanceOptions{ID: id})
	if err != nil {
		t.Fatal(err)
	}
	defer later.Release()
	if later.Primary {
		t.Fatal("a launch after the first instance released became the first instance beside the second")
	}
}

func TestSingleInstanceHeldUntilExitMakesLaterLaunchesWaitOnceTheAppClosed(t *testing.T) {
	id := fmt.Sprintf("dev.tarve.go-instance-hold-test-%d-%d", os.Getpid(), time.Now().UnixNano())
	first, err := RequestSingleInstance(SingleInstanceOptions{ID: id, HoldUntilExit: true})
	if err != nil || !first.Primary {
		t.Fatalf("first: %v %v", first, err)
	}
	defer first.Release()
	handed := make(chan InstanceLaunch, 1)
	first.OnSecondInstance(func(l InstanceLaunch) { handed <- l })
	bridge := newQuitBridge()
	a, err := startApp(quitView, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	a.Post(func() { a.Quit() })
	bridge.events <- `{"type":"ready"}`
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	type result struct {
		instance *SingleInstance
		err      error
	}
	later := make(chan result, 1)
	go func() {
		instance, err := RequestSingleInstance(SingleInstanceOptions{ID: id})
		later <- result{instance, err}
	}()
	// Nothing to wait on for what must not happen: time for several of its tries.
	select {
	case r := <-later:
		t.Fatalf("a launch after the app closed settled while its process holds on: primary %v, err %v", r.instance != nil && r.instance.Primary, r.err)
	case l := <-handed:
		t.Fatalf("the closed app took a launch: %+v", l)
	case <-time.After(time.Second):
	}
	first.Release()
	select {
	case r := <-later:
		if r.err != nil || !r.instance.Primary {
			t.Fatalf("after release: primary %v, err %v", r.instance != nil && r.instance.Primary, r.err)
		}
		r.instance.Release()
	case <-time.After(5 * time.Second):
		t.Fatal("the launch did not become the first instance after release")
	}
	select {
	case l := <-handed:
		t.Fatalf("the closed app took a launch: %+v", l)
	default:
	}
}
