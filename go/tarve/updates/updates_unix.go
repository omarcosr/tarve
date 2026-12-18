//go:build !windows

package updates

import (
	"errors"
	"os"
	"syscall"
)

// lockBusy is false here: opening the update lock never fails for its holder; flock tells (lockFile).
func lockBusy(error) bool {
	return false
}

// lockFile takes a shared flock on file without waiting (two checks at once do not keep each other
// out); false while a watchdog holds it exclusively.
func lockFile(file *os.File) (bool, error) {
	err := syscall.Flock(int(file.Fd()), syscall.LOCK_SH|syscall.LOCK_NB)
	if errors.Is(err, syscall.EWOULDBLOCK) {
		return false, nil
	}
	return err == nil, err
}

// writable reports whether this process may write path (access(2), as Node.js accessSync W_OK).
func writable(path string) bool {
	return syscall.Access(path, 0x2) == nil
}

// detachedProcess starts a process in a session of its own, which outlives this one.
func detachedProcess() *syscall.SysProcAttr {
	return &syscall.SysProcAttr{Setsid: true}
}

// hiddenConsoleProcess is detachedProcess: there is no console to hide.
func hiddenConsoleProcess() *syscall.SysProcAttr {
	return detachedProcess()
}
