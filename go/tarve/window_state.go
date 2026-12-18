package tarve

import (
	"encoding/json"
	"log"
	"math"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"time"
)

// AppConfigDirectory is where an app keeps per-user settings: %APPDATA%\<app> on Windows,
// ~/Library/Application Support/<app> on macOS, $XDG_CONFIG_HOME/<app> (~/.config/<app>)
// elsewhere. An empty app names it after the running app: its AppIdentity ID or name, else the
// executable's name.
func AppConfigDirectory(app string) string {
	if app == "" {
		app = defaultAppName()
	}
	home, _ := os.UserHomeDir()
	var base string
	switch runtime.GOOS {
	case "windows":
		if base = os.Getenv("APPDATA"); base == "" {
			base = filepath.Join(home, "AppData", "Roaming")
		}
	case "darwin":
		base = filepath.Join(home, "Library", "Application Support")
	default:
		if base = os.Getenv("XDG_CONFIG_HOME"); base == "" {
			base = filepath.Join(home, ".config")
		}
	}
	return filepath.Join(base, strings.Map(func(r rune) rune {
		if r < 0x20 || strings.ContainsRune(`<>:"/\|?*`, r) {
			return '_'
		}
		return r
	}, app))
}

var appNameMu sync.Mutex
var namedApp string

// nameApp records the running app's name (its AppIdentity) for AppConfigDirectory.
func nameApp(identity *AppIdentity) {
	if identity == nil {
		return
	}
	appNameMu.Lock()
	defer appNameMu.Unlock()
	if identity.ID != "" {
		namedApp = identity.ID
	} else if identity.Name != "" {
		namedApp = identity.Name
	}
}

func defaultAppName() string {
	appNameMu.Lock()
	name := namedApp
	appNameMu.Unlock()
	if name != "" {
		return name
	}
	exe, err := os.Executable()
	if err != nil {
		exe = os.Args[0]
	}
	base := filepath.Base(exe)
	return strings.TrimSuffix(base, filepath.Ext(base))
}

// savedWindowState is a window's restored bounds (logical px: outer position, client size; X, Y
// physical screen px with Physical) and whether it was maximized.
type savedWindowState struct {
	X         float64 `json:"x"`
	Y         float64 `json:"y"`
	Width     float64 `json:"width"`
	Height    float64 `json:"height"`
	Maximized bool    `json:"maximized"`
	Physical  bool    `json:"physical,omitempty"`
}

func (s savedWindowState) valid() bool {
	for _, n := range []float64{s.X, s.Y, s.Width, s.Height} {
		if math.IsNaN(n) || math.IsInf(n, 0) || math.Abs(n) >= 32768 {
			return false
		}
	}
	return s.Width > 0 && s.Height > 0
}

// windowStates holds the saved states by window key, in <config>/window-state.json; a state is
// written after a short pause (or on flush), as moves come in bursts.
type windowStates struct {
	mu     sync.Mutex
	path   string
	states map[string]savedWindowState
	timer  *time.Timer
}

var sharedWindowStates struct {
	once  sync.Once
	store *windowStates
}

func windowStateStore() *windowStates {
	sharedWindowStates.once.Do(func() {
		sharedWindowStates.store = &windowStates{path: filepath.Join(AppConfigDirectory(""), "window-state.json")}
	})
	return sharedWindowStates.store
}

func (w *windowStates) load() map[string]savedWindowState {
	if w.states != nil {
		return w.states
	}
	w.states = map[string]savedWindowState{}
	data, err := os.ReadFile(w.path)
	if err != nil {
		return w.states
	}
	var raw map[string]json.RawMessage
	if json.Unmarshal(data, &raw) != nil {
		return w.states
	}
	for key, value := range raw {
		var s savedWindowState
		if json.Unmarshal(value, &s) == nil && s.valid() {
			w.states[key] = s
		}
	}
	return w.states
}

func (w *windowStates) get(key string) *savedWindowState {
	w.mu.Lock()
	defer w.mu.Unlock()
	if s, ok := w.load()[key]; ok {
		return &s
	}
	return nil
}

func (w *windowStates) set(key string, s savedWindowState) {
	if !s.valid() {
		return
	}
	w.mu.Lock()
	defer w.mu.Unlock()
	w.load()[key] = s
	if w.timer != nil {
		w.timer.Stop()
	}
	w.timer = time.AfterFunc(400*time.Millisecond, w.flush)
}

func (w *windowStates) flush() {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.timer == nil {
		return
	}
	w.timer.Stop()
	w.timer = nil
	data, _ := json.MarshalIndent(w.states, "", "  ")
	if err := os.MkdirAll(filepath.Dir(w.path), 0o755); err != nil {
		log.Printf("[tarve] could not save the window state: %v", err)
		return
	}
	temporary := w.path + "." + strconv.Itoa(os.Getpid()) + ".tmp"
	if err := os.WriteFile(temporary, data, 0o644); err != nil {
		log.Printf("[tarve] could not save the window state: %v", err)
		return
	}
	if err := os.Rename(temporary, w.path); err != nil {
		log.Printf("[tarve] could not save the window state: %v", err)
	}
}

// applySavedState is the window options with a saved state applied: size (kept within the
// minimum), position and maximized; reportWindowState asks native for the state as it changes.
func applySavedState(window S, saved *savedWindowState) S {
	next := merge(window, S{"reportWindowState": true})
	if saved == nil || window["desktopWidget"] != nil {
		return next
	}
	next["width"] = math.Max(saved.Width, fnum(window["minWidth"]))
	next["height"] = math.Max(saved.Height, fnum(window["minHeight"]))
	position := S{"x": saved.X, "y": saved.Y}
	if saved.Physical {
		position["physical"] = true
	}
	next["position"] = position
	if saved.Maximized {
		next["maximized"] = true
	}
	return next
}
