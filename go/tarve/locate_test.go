package tarve

import (
	"os"
	"path/filepath"
	"testing"
)

// A packaged Go app (tarve package) carries the native library beside its executable and runs
// without TARVE_NATIVE.
func TestLibraryPathFindsTheLibraryBesideTheExecutable(t *testing.T) {
	t.Setenv("TARVE_NATIVE", "")
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	library := filepath.Join(filepath.Dir(exe), libraryName())
	if err := os.WriteFile(library, nil, 0o644); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.Remove(library) })
	got, err := LibraryPath()
	if err != nil {
		t.Fatal(err)
	}
	if got != library {
		t.Fatalf("LibraryPath() = %q, want %q", got, library)
	}
}
