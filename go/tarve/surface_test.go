package tarve

import "testing"

// A producer asking for the panel of a surface the library does not have (gone, or never made)
// gets 0 from the library's tarve_surface_target.
func TestSurfaceTargetIsZeroForAnIdTheLibraryDoesNotHave(t *testing.T) {
	path, err := LibraryPath()
	if err != nil {
		t.Skipf("the native library is not built (bun run build:native): %v", err)
	}
	lib, err := openLibrary(path)
	if err != nil {
		t.Fatal(err)
	}
	if lib.surfaceTarget == 0 {
		t.Fatal("the loader did not find tarve_surface_target")
	}
	a := &App{bridge: libBridge{lib}}
	a.trackSurface(map[string]any{"id": "player", "event": "ready", "handleType": "ISwapChainPanelNative", "handle": "2199023255552"})
	if got := a.Surface("player").Target(); got != 0 {
		t.Fatalf("Target of an id the library does not have = %#x, want 0", got)
	}
}
