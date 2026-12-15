package tarve

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"runtime"
)

// libraryName is the native library's file name on this OS.
func libraryName() string {
	switch runtime.GOOS {
	case "windows":
		return "tarve_native.dll"
	case "darwin":
		return "libtarve_native.dylib"
	}
	return "libtarve_native.so"
}

// LibraryPath resolves the native library: TARVE_NATIVE, then the library beside the executable
// (where `tarve package` puts it), then native/bin/current.json in the working directory or any
// parent (the repository build), like the TypeScript runtime.
func LibraryPath() (string, error) {
	if path := os.Getenv("TARVE_NATIVE"); path != "" {
		return path, nil
	}
	exe, exeErr := os.Executable()
	if exeErr == nil {
		if path := filepath.Join(filepath.Dir(exe), libraryName()); fileExists(path) {
			return path, nil
		}
	}
	starts := []string{}
	if wd, err := os.Getwd(); err == nil {
		starts = append(starts, wd)
	}
	if exeErr == nil {
		starts = append(starts, filepath.Dir(exe))
	}
	for _, dir := range starts {
		for {
			bin := filepath.Join(dir, "native", "bin")
			if data, err := os.ReadFile(filepath.Join(bin, "current.json")); err == nil {
				var manifest struct{ Library string }
				if json.Unmarshal(data, &manifest) == nil && manifest.Library != "" && filepath.Base(manifest.Library) == manifest.Library {
					return filepath.Join(bin, manifest.Library), nil
				}
			}
			parent := filepath.Dir(dir)
			if parent == dir {
				break
			}
			dir = parent
		}
	}
	return "", errors.New("tarve: native library not found; put " + libraryName() + " beside the executable (tarve package does), set TARVE_NATIVE or run bun run build:native")
}

func fileExists(path string) bool {
	info, err := os.Stat(path)
	return err == nil && !info.IsDir()
}
