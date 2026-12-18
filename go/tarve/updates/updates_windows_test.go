//go:build windows

package updates

import "syscall"

// ownSession: Windows has no sessions to leave; the trial's job object holds the process anyway.
func ownSession() *syscall.SysProcAttr {
	return nil
}

// processRunning reports whether process pid has not exited.
func processRunning(pid int) bool {
	const queryLimitedInformation, stillActive = 0x1000, 259
	handle, err := syscall.OpenProcess(queryLimitedInformation, false, uint32(pid))
	if err != nil {
		return false
	}
	defer syscall.CloseHandle(handle)
	var code uint32
	return syscall.GetExitCodeProcess(handle, &code) == nil && code == stillActive
}
