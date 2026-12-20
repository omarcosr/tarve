package tarve

import (
	"bufio"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

// TestFileLockHelperProcess holds the lock of TARVE_FILE_LOCK_HELPER until it is killed; it does
// nothing in a plain run.
func TestFileLockHelperProcess(t *testing.T) {
	path := os.Getenv("TARVE_FILE_LOCK_HELPER")
	if path == "" {
		return
	}
	lock, err := LockFile(path)
	if err != nil || lock == nil {
		fmt.Println("not locked:", err)
		os.Exit(2)
	}
	fmt.Println("locked")
	io.ReadAll(os.Stdin)
	os.Exit(0)
}

func TestLockFile(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "app.lock")

	first, err := LockFile(path)
	if err != nil || first == nil {
		t.Fatalf("a free file: %v, %v", first, err)
	}
	if again, err := LockFile(path); again != nil || err != nil {
		t.Fatalf("a file this process holds locked again: %v, %v", again, err)
	}
	if err := first.Release(); err != nil {
		t.Fatal(err)
	}
	if err := first.Release(); err != nil {
		t.Fatal("a second Release:", err)
	}
	second, err := LockFile(path)
	if err != nil || second == nil {
		t.Fatalf("let go, the file locks again: %v, %v", second, err)
	}
	if err := second.Remove(); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("Remove left the file: %v", err)
	}

	if _, err := LockFile(filepath.Join(dir, "missing", "app.lock")); err == nil || !strings.HasPrefix(err.Error(), "ENOENT: ") {
		t.Fatalf("a missing folder: %v", err)
	}

	// Another process holds it until it is killed.
	cmd := exec.Command(os.Args[0], "-test.run=^TestFileLockHelperProcess$")
	cmd.Env = append(os.Environ(), "TARVE_FILE_LOCK_HELPER="+path)
	cmd.Stderr = os.Stderr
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
	defer stdin.Close()
	// A helper that never answers fails the test instead of hanging it.
	timer := time.AfterFunc(30*time.Second, func() { cmd.Process.Kill() })
	defer timer.Stop()
	line, _ := bufio.NewReader(stdout).ReadString('\n')
	if strings.TrimSpace(line) != "locked" {
		cmd.Process.Kill()
		cmd.Wait()
		t.Fatalf("the helper printed %q", line)
	}
	held, err := LockFile(path)
	if held != nil || err != nil {
		t.Fatalf("a file another process holds: %v, %v", held, err)
	}
	if err := cmd.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	cmd.Wait()
	after, err := LockFile(path)
	if err != nil || after == nil {
		t.Fatalf("the killed process let its lock go: %v, %v", after, err)
	}
	if err := after.Release(); err != nil {
		t.Fatal(err)
	}
}

func TestLockFileErrorsOfGoroutinesFailingAtOnce(t *testing.T) {
	dir := t.TempDir()
	var wg sync.WaitGroup
	failures := make(chan string, 16)
	for g := range 16 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			path := filepath.Join(dir, fmt.Sprintf("missing-%d", g), "app.lock")
			for range 500 {
				if _, err := LockFile(path); err == nil || !strings.Contains(err.Error(), path) {
					failures <- fmt.Sprintf("goroutine %d got %v", g, err)
					return
				}
			}
		}()
	}
	wg.Wait()
	close(failures)
	for failure := range failures {
		t.Error(failure)
	}
}
