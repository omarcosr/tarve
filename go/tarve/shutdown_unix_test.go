//go:build !windows

package tarve

import (
	"os"
	"os/exec"
)

func prepareInterrupt(*exec.Cmd) {}

func interrupt(cmd *exec.Cmd) error { return cmd.Process.Signal(os.Interrupt) }
