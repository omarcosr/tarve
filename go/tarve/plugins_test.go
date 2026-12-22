package tarve

import (
	"errors"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

// HostPluginTarget names this process's OS and CPU as Node.js does (process.platform-process.arch).
func TestHostPluginTargetNamesTheProcess(t *testing.T) {
	want := map[string]string{"windows/amd64": "win32-x64", "windows/arm64": "win32-arm64", "linux/amd64": "linux-x64", "linux/arm64": "linux-arm64",
		"darwin/arm64": "darwin-arm64", "darwin/amd64": "darwin-x64", "android/arm64": "android-arm64", "android/amd64": "android-x64"}[runtime.GOOS+"/"+runtime.GOARCH]
	if got := HostPluginTarget(); got != want {
		t.Fatalf("HostPluginTarget() = %q, want %q", got, want)
	}
}

// ResolveLibrary takes a path (relative to Plugin.Root) or a map of targets to paths and fails on a
// missing file or target; LoadLibrary fails on a file that is not a library; a closed library has
// no symbols.
func TestPluginLibraryResolutionAndLoadErrors(t *testing.T) {
	root := t.TempDir()
	library := filepath.Join(root, "native", "plugin.lib")
	if err := os.MkdirAll(filepath.Dir(library), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(library, []byte("not a library"), 0o644); err != nil {
		t.Fatal(err)
	}
	var ctx *PluginContext
	plugin := DefinePlugin(Plugin{Name: "p", Version: "1.0.0", Root: root, Setup: func(c *PluginContext) (map[string]PluginCommand, error) {
		ctx = c
		return nil, nil
	}})
	liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{Plugins: []*Plugin{plugin}}, nil)
	if ctx == nil || ctx.Target != HostPluginTarget() {
		t.Fatalf("setup context %+v", ctx)
	}
	if path, err := ctx.ResolveLibrary("native/plugin.lib"); err != nil || path != library {
		t.Errorf("ResolveLibrary(relative) = %q, %v", path, err)
	}
	if path, err := ctx.ResolveLibrary(map[string]string{ctx.Target: library, "other-x64": "elsewhere"}); err != nil || path != library {
		t.Errorf("ResolveLibrary(targets) = %q, %v", path, err)
	}
	for source, message := range map[any]string{
		"native/missing.lib": "native library not found: " + filepath.Join(root, "native", "missing.lib"),
		42:                   "LoadLibrary takes a path or a map of PluginTargets to paths",
	} {
		if _, err := ctx.ResolveLibrary(source); err == nil || !strings.Contains(err.Error(), message) {
			t.Errorf("ResolveLibrary(%v): %v, want %q", source, err, message)
		}
	}
	if _, err := ctx.ResolveLibrary(map[string]string{"other-x64": library}); err == nil || !strings.Contains(err.Error(), "plugin p has no native library for "+ctx.Target+" (it ships other-x64)") {
		t.Errorf("ResolveLibrary without this target: %v", err)
	}
	if _, err := ctx.LoadLibrary("native/plugin.lib"); err == nil || !strings.Contains(err.Error(), "plugin p: open "+library) {
		t.Errorf("LoadLibrary(not a library): %v", err)
	}
	closed := &PluginLibrary{Path: library, closed: true}
	if _, err := closed.Symbol("tarve_plugin_emit"); err == nil || !strings.Contains(err.Error(), "is closed") {
		t.Errorf("Symbol on a closed library: %v", err)
	}
}

// PluginContext.Request sends the command and returns native's answer; with Expect, another
// answer type or an answer's error fails.
func TestPluginRequestChecksTheAnswer(t *testing.T) {
	var ctx *PluginContext
	plugin := DefinePlugin(Plugin{Name: "p", Version: "1.0.0", Setup: func(c *PluginContext) (map[string]PluginCommand, error) {
		ctx = c
		return nil, nil
	}})
	answer := func(c map[string]any) string {
		if c["type"] != "ping" {
			return ""
		}
		fields := map[string]any{"type": "pong", "value": 1}
		switch c["case"] {
		case "fail":
			fields["error"] = "denied"
		case "wrong":
			fields["type"] = "other"
		}
		return reply(c, fields)
	}
	liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{Plugins: []*Plugin{plugin}}, answer)
	got, err := ctx.Request(S{"type": "ping"}, PluginRequestOptions{Expect: "pong"})
	if err != nil || got["type"] != "pong" || got["value"] != 1.0 {
		t.Fatalf("Request() = %v, %v", got, err)
	}
	if _, err := ctx.Request(S{"type": "ping", "case": "fail"}, PluginRequestOptions{Expect: "pong"}); err == nil || err.Error() != "denied" {
		t.Errorf("an answer's error: %v", err)
	}
	if _, err := ctx.Request(S{"type": "ping", "case": "wrong"}, PluginRequestOptions{Expect: "pong"}); err == nil || !strings.Contains(err.Error(), "plugin p: expected a pong answer to ping, got other") {
		t.Errorf("another answer type: %v", err)
	}
	if got, err := ctx.Request(S{"type": "ping", "case": "wrong"}); err != nil || got["type"] != "other" {
		t.Errorf("Request without Expect = %v, %v", got, err)
	}
}

// A command registered before its plugin's setup failed fails with the setup's error, and no
// library loads once the app closed.
func TestAFailedPluginsCommandsAndALibraryAfterTheAppClosed(t *testing.T) {
	var ctx *PluginContext
	ran := false
	broken := DefinePlugin(Plugin{Name: "broken", Version: "1.0.0", Setup: func(c *PluginContext) (map[string]PluginCommand, error) {
		ctx = c
		c.RegisterCommand("go", func(...any) (any, error) { ran = true; return nil, nil })
		return nil, errors.New("no device")
	}})
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) }, Options{Plugins: []*Plugin{broken}, OnError: func(string, error) {}}, nil)
	onApp(t, a, func() {
		if _, err := a.Invoke("broken.go"); err == nil || !strings.Contains(err.Error(), "plugin broken failed to set up: no device") || ran {
			t.Errorf("broken.go: %v, ran %v", err, ran)
		}
	})
	bridge.events <- `{"type":"closed"}`
	receive(t, a.Closed(), "the app's close")
	if library, err := ctx.LoadLibrary("plugin.lib"); err == nil {
		library.Close()
		t.Fatal("a library loaded after the app closed")
	} else if !strings.Contains(err.Error(), "the app closed") {
		t.Fatal(err)
	}
}
