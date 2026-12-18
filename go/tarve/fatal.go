package tarve

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"
	"unsafe"

	"github.com/ebitengine/purego"
)

// appMetadata is the app's metadata as TARVE_APP_METADATA holds it (name, appId, version,
// packaged), baked into a packaged executable with
// -ldflags "-X github.com/omarcosr/tarve/go/tarve.appMetadata=<json>".
var appMetadata string

// AppMetadata is what a packaged executable carries about itself: a fatal error of a Packaged app
// goes to a crash log and a dialog (ReportFatalError).
type AppMetadata struct {
	Name     string `json:"name,omitempty"`
	AppID    string `json:"appId,omitempty"`
	Version  string `json:"version,omitempty"`
	Packaged bool   `json:"packaged,omitempty"`
}

// RuntimeAppMetadata is the baked metadata (appMetadata), else TARVE_APP_METADATA's.
func RuntimeAppMetadata() AppMetadata {
	raw := appMetadata
	if raw == "" {
		raw = os.Getenv("TARVE_APP_METADATA")
	}
	var m AppMetadata
	if raw != "" && json.Unmarshal([]byte(raw), &m) != nil {
		m = AppMetadata{}
	}
	return m
}

var fatalReported struct {
	sync.Mutex
	done bool
}

// ReportFatalError is what a packaged executable (RuntimeAppMetadata().Packaged) does with the
// error that ends it: it has no terminal, so the error goes to <config>/logs/crash-<time>.log and,
// with dialog, to a native error dialog (Windows and Linux) that names the log. Once per process;
// it does nothing in an app that is not packaged. Returns the log's path when one was written.
// Run reports the error that ended the app itself (Options.NoFatalDialog drops the dialog); call it
// for an error CreateApp returns.
func ReportFatalError(err error, dialog bool) string {
	metadata := RuntimeAppMetadata()
	fatalReported.Lock()
	if !metadata.Packaged || fatalReported.done {
		fatalReported.Unlock()
		return ""
	}
	fatalReported.done = true
	fatalReported.Unlock()
	now := time.Now()
	log := ""
	directory := filepath.Join(AppConfigDirectory(""), "logs")
	path := filepath.Join(directory, "crash-"+strings.NewReplacer(":", "-", ".", "-").Replace(isoTime(now))+".log")
	if os.MkdirAll(directory, 0o755) == nil && os.WriteFile(path, []byte(crashReport(err, metadata, now)), 0o644) == nil {
		log = path
	}
	if dialog {
		title, message := fatalDialogText(err, metadata, log)
		showFatalDialog(title, message)
	}
	return log
}

func (a *App) reportFatal(err error) {
	ReportFatalError(err, !a.options.NoFatalDialog)
}

// isoTime is JavaScript's toISOString: UTC, milliseconds.
func isoTime(t time.Time) string { return t.UTC().Format("2006-01-02T15:04:05.000Z") }

// crashReport is the crash log: when, which app and runtime, and the error with its causes.
func crashReport(err error, metadata AppMetadata, now time.Time) string {
	app := metadata.Name
	if app == "" {
		app = "unknown"
	}
	if metadata.Version != "" {
		app += " " + metadata.Version
	}
	if metadata.AppID != "" {
		app += " (" + metadata.AppID + ")"
	}
	lines := []string{"time: " + isoTime(now), "app: " + app, "runtime: Go " + strings.TrimPrefix(runtime.Version(), "go"),
		"platform: " + nodePlatform() + "-" + nodeArch(), ""}
	current := err
	for depth := 0; current != nil && depth < 8; depth++ {
		label := "caused by:"
		if depth == 0 {
			label = "error:"
		}
		lines = append(lines, label, strings.TrimRight(current.Error(), " \t\r\n"), "")
		current = errors.Unwrap(current)
	}
	return strings.Join(lines, "\n")
}

// fatalDialogText is the dialog's title and text: the app's name, the error's message and where the log is.
func fatalDialogText(err error, metadata AppMetadata, log string) (title, message string) {
	name := metadata.Name
	if name == "" {
		name = "The app"
	}
	reason := strings.TrimSpace(err.Error())
	if reason == "" {
		reason = "Unknown error"
	}
	if log != "" {
		return name + " stopped because of an error", reason + "\n\nDetails were saved to:\n" + log
	}
	return name + " stopped because of an error", reason
}

// nodePlatform and nodeArch name the system as Node's process.platform and process.arch do, as
// the TypeScript crash log does.
func nodePlatform() string {
	if runtime.GOOS == "windows" {
		return "win32"
	}
	return runtime.GOOS
}

func nodeArch() string {
	switch runtime.GOARCH {
	case "amd64":
		return "x64"
	case "386":
		return "ia32"
	}
	return runtime.GOARCH
}

// showFatalDialog shows tarve_fatal_dialog through a fresh load of the native library (the error
// may be that the app's own load failed); Windows and Linux only.
func showFatalDialog(title, message string) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		return
	}
	path, err := LibraryPath()
	if err != nil {
		return
	}
	handle, err := dlopen(path)
	if err != nil {
		return
	}
	fn, err := dlsym(handle, "tarve_fatal_dialog")
	if err != nil {
		return
	}
	t, m := []byte(title), []byte(message)
	purego.SyscallN(fn, uintptr(unsafe.Pointer(unsafe.SliceData(t))), uintptr(len(t)), uintptr(unsafe.Pointer(unsafe.SliceData(m))), uintptr(len(m)))
	runtime.KeepAlive(t)
	runtime.KeepAlive(m)
}
