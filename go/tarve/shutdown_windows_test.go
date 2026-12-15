package tarve

import (
	"os/exec"
	"syscall"
)

// prepareInterrupt gives the helper a process group of its own: Ctrl+Break can be sent to it
// alone (Ctrl+C only reaches the whole console, this test included).
func prepareInterrupt(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: syscall.CREATE_NEW_PROCESS_GROUP}
}

var generateConsoleCtrlEvent = syscall.NewLazyDLL("kernel32.dll").NewProc("GenerateConsoleCtrlEvent")

// interrupt presses Ctrl+Break in the helper's console group: Go delivers it as os.Interrupt, as Ctrl+C.
func interrupt(cmd *exec.Cmd) error {
	if ok, _, err := generateConsoleCtrlEvent.Call(syscall.CTRL_BREAK_EVENT, uintptr(cmd.Process.Pid)); ok == 0 {
		return err
	}
	return nil
}
