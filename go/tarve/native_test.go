package tarve

import (
	"testing"

	"github.com/ebitengine/purego"
)

// The app's first state is tarve_lifecycle's answer, by number; an answer it does not know and a
// library without the entry point give none, so the app starts "active".
func TestLibraryLifecycleStateIsTarveLifecycleAnswer(t *testing.T) {
	for answer, want := range map[uintptr]string{0: "active", 1: "inactive", 2: "background", 3: ""} {
		l := &library{lifecycle: purego.NewCallback(func() uintptr { return answer })}
		if state := l.lifecycleState(); state != want {
			t.Errorf("tarve_lifecycle answering %d: lifecycleState() %q, want %q", answer, state, want)
		}
	}
	if state := (&library{}).lifecycleState(); state != "" {
		t.Errorf("without tarve_lifecycle: lifecycleState() %q, want none", state)
	}
}
