//go:build !windows

package updates

import (
	"fmt"
	"os"
	"strings"
	"syscall"
)

// ownSession starts a process in a session (and process group) of its own.
func ownSession() *syscall.SysProcAttr {
	return &syscall.SysProcAttr{Setsid: true}
}

// processRunning reports whether process pid has not exited; one its parent has not reaped yet (a zombie) has.
func processRunning(pid int) bool {
	if syscall.Kill(pid, 0) != nil {
		return false
	}
	stat, err := os.ReadFile(fmt.Sprintf("/proc/%d/stat", pid))
	if err != nil {
		return true
	}
	text := string(stat)
	return !strings.HasPrefix(text[strings.LastIndex(text, ") ")+2:], "Z")
}
