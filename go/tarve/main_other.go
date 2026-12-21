//go:build !darwin

package tarve

// claimMainThread: the window runs on a thread of the library's own.
func (l *library) claimMainThread() error { return nil }

// runOnMainThread: the window runs on a thread of the library's own; run runs here.
func runOnMainThread(_ *library, run func() error) error { return run() }
