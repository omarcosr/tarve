//go:build windows

package updates

import (
	"errors"
	"os"
	"syscall"
)

// errorSharingViolation is ERROR_SHARING_VIOLATION: a handle that shares nothing keeps this one out.
const errorSharingViolation = syscall.Errno(32)

// lockBusy reports whether opening the update lock failed because a watchdog holds it.
func lockBusy(err error) bool {
	return errors.Is(err, errorSharingViolation)
}

// lockFile has nothing to do on Windows: the handle open keeps a watchdog's exclusive one out.
func lockFile(*os.File) (bool, error) {
	return true, nil
}

// writable reports whether path exists without the read-only attribute.
func writable(path string) bool {
	info, err := os.Stat(path)
	return err == nil && info.Mode().Perm()&0o200 != 0
}

const (
	createNewProcessGroup = 0x00000200
	detachedProcessFlag   = 0x00000008
	createNoWindow        = 0x08000000
)

// detachedProcess starts a process that outlives this one, as spawn's `detached` does.
func detachedProcess() *syscall.SysProcAttr {
	return &syscall.SysProcAttr{CreationFlags: detachedProcessFlag | createNewProcessGroup}
}

// hiddenConsoleProcess starts a console program (the PowerShell watchdog) in a console of its own
// that never shows: PowerShell exits at once without one (DETACHED_PROCESS).
func hiddenConsoleProcess() *syscall.SysProcAttr {
	return &syscall.SysProcAttr{HideWindow: true, CreationFlags: createNoWindow | createNewProcessGroup}
}
