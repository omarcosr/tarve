package tarve

import (
	"errors"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"unicode/utf16"
)

// The taskbar button, message boxes and notification options, as @tarve/core's
// setTaskbarProgress, setBadge, requestAttention, messageBox and notify.

// TaskbarProgressState is how the taskbar button shows progress.
type TaskbarProgressState string

const (
	ProgressNormal        TaskbarProgressState = "normal"
	ProgressIndeterminate TaskbarProgressState = "indeterminate"
	ProgressError         TaskbarProgressState = "error"
	ProgressPaused        TaskbarProgressState = "paused"
)

// AttentionKind is how hard RequestAttention asks; AttentionNone stops asking.
type AttentionKind string

const (
	AttentionNone          AttentionKind = ""
	AttentionInformational AttentionKind = "informational"
	AttentionCritical      AttentionKind = "critical"
)

// taskbarSupported: the taskbar button methods do something on Windows and Linux only.
func taskbarSupported() bool { return runtime.GOOS == "windows" || runtime.GOOS == "linux" }

// SetTaskbarProgress shows progress (0–1) on the window's taskbar button: ITaskbarList3 on
// Windows; on Linux the Unity LauncherEntry (KDE Plasma, Dash to Dock, Plank), which needs
// Options.AppIdentity and has one bar kind (indeterminate shows none). It reports whether the
// platform has a taskbar button (false on macOS and Android).
func (a *App) SetTaskbarProgress(value float64, state TaskbarProgressState) (bool, error) {
	switch state {
	case "":
		state = ProgressNormal
	case ProgressNormal, ProgressIndeterminate, ProgressError, ProgressPaused:
	default:
		return false, fmt.Errorf("tarve: unknown taskbar progress state %q", state)
	}
	if math.IsNaN(value) || math.IsInf(value, 0) {
		return false, errors.New("tarve: taskbar progress must be a number from 0 to 1")
	}
	a.sendPublic(S{"type": "taskbarProgress", "state": string(state), "value": math.Min(1, math.Max(0, value))})
	return taskbarSupported(), nil
}

// ClearTaskbarProgress removes the taskbar button's progress.
func (a *App) ClearTaskbarProgress() bool {
	a.sendPublic(S{"type": "taskbarProgress", "state": "none"})
	return taskbarSupported()
}

// SetBadge shows count on the taskbar button (Windows: an overlay icon, 99+ past 99, with
// description for screen readers; Linux: the LauncherEntry count, needing an AppIdentity); 0
// removes it.
func (a *App) SetBadge(count int, description string) (bool, error) {
	if count < 0 || count > math.MaxInt32 {
		return false, errors.New("tarve: a badge count is a whole number of 0 or more")
	}
	command := S{"type": "taskbarBadge"}
	if count > 0 {
		command["count"] = count
	}
	if description != "" {
		command["description"] = description
	}
	a.sendPublic(command)
	return taskbarSupported(), nil
}

// RequestAttention asks for the user's attention until the window is focused: Windows flashes
// the taskbar button (critical also the title bar), X11 sets the urgency hint, Wayland asks for
// activation. AttentionNone stops; nothing happens while the window is active.
func (a *App) RequestAttention(kind AttentionKind) (bool, error) {
	command := S{"type": "requestAttention"}
	switch kind {
	case AttentionNone:
	case AttentionInformational, AttentionCritical:
		command["kind"] = string(kind)
	default:
		return false, fmt.Errorf("tarve: unknown attention kind %q", kind)
	}
	a.sendPublic(command)
	return taskbarSupported(), nil
}

// MessageBoxCheckbox is a checkbox under a message box's message.
type MessageBoxCheckbox struct {
	Label   string
	Checked bool
}

// MessageBoxOptions: Buttons default to ["OK"]; DefaultID is the button Enter presses (the
// first by default); CancelID, when set, the button a dismissal answers. Kind is "none",
// "info", "warning", "error" or "question".
type MessageBoxOptions struct {
	Title, Message, Detail string
	Buttons                []string
	DefaultID              int
	CancelID               *int
	Kind                   string
	Checkbox               *MessageBoxCheckbox
}

// MessageBoxResult: the index of the button pressed (CancelID, or -1, when dismissed), the
// checkbox's state, and whether the platform has a message box (false on macOS and Android:
// nothing was shown).
type MessageBoxResult struct {
	Button    int
	Checked   bool
	Supported bool
}

func (o MessageBoxOptions) wire() (S, error) {
	buttons := o.Buttons
	if len(buttons) == 0 {
		buttons = []string{"OK"}
	}
	if o.Message == "" {
		return nil, errors.New("tarve: a message box needs a message")
	}
	if len(buttons) > 16 {
		return nil, errors.New("tarve: a message box has at most 16 buttons")
	}
	labels := make([]any, len(buttons))
	for i, label := range buttons {
		if label == "" {
			return nil, errors.New("tarve: message box buttons need labels")
		}
		labels[i] = label
	}
	if o.DefaultID < 0 || o.DefaultID >= len(buttons) || (o.CancelID != nil && (*o.CancelID < 0 || *o.CancelID >= len(buttons))) {
		return nil, errors.New("tarve: message box DefaultID and CancelID must name a button")
	}
	s := S{"type": "messageBox", "message": o.Message, "buttons": labels, "defaultId": o.DefaultID}
	if o.Title != "" {
		s["title"] = o.Title
	}
	if o.Detail != "" {
		s["detail"] = o.Detail
	}
	if o.CancelID != nil {
		s["cancelId"] = *o.CancelID
	}
	switch o.Kind {
	case "":
	case "none", "info", "warning", "error", "question":
		s["kind"] = o.Kind
	default:
		return nil, fmt.Errorf("tarve: unknown message box kind %q", o.Kind)
	}
	if o.Checkbox != nil {
		if o.Checkbox.Label == "" {
			return nil, errors.New("tarve: a message box checkbox needs a label")
		}
		s["checkbox"] = S{"label": o.Checkbox.Label, "checked": o.Checkbox.Checked}
	}
	return s, nil
}

// MessageBox shows a native message box modal to the window (Windows: a task dialog; Linux:
// zenity) and returns the button pressed. It blocks until the user answers: call it from a
// goroutine, then Post the result.
func (a *App) MessageBox(o MessageBoxOptions) (MessageBoxResult, error) {
	command, err := o.wire()
	if err != nil {
		return MessageBoxResult{}, err
	}
	ev, err := a.Request(command, 0)
	if err != nil {
		return MessageBoxResult{}, err
	}
	if msg, _ := ev["error"].(string); msg != "" {
		return MessageBoxResult{}, errors.New(msg)
	}
	result := MessageBoxResult{Button: -1}
	if button, ok := num(ev["button"]); ok {
		result.Button = int(button)
	}
	result.Checked, _ = ev["checked"].(bool)
	result.Supported, _ = ev["supported"].(bool)
	return result, nil
}

// NotifyOptions: ID names the notification (one is made up when empty); Image is an absolute
// path of a picture shown with it; Silent shows it without a sound; a notification with the Tag
// (and Group, Windows) of one still shown replaces it; Args comes back with its click
// (OnNotificationClick), on Windows also when the click starts the app again after it exited.
type NotifyOptions struct {
	Title, Body string
	OnClick     func()
	ID          string
	Image       string
	Silent      bool
	Tag, Group  string
	Args        string
}

// NotificationClick is a click on a notification: its ID and Args.
type NotificationClick struct {
	ID, Args string
}

// NotifyWith shows a system notification with options (see Notify).
func (a *App) NotifyWith(o NotifyOptions) error {
	if o.Image != "" && !filepath.IsAbs(o.Image) {
		return errors.New("tarve: a notification image must be an absolute path")
	}
	// UTF-16 units, as native counts them ("" is no tag: Go's zero value).
	if len(utf16.Encode([]rune(o.Tag))) > 64 || len(utf16.Encode([]rune(o.Group))) > 64 {
		return errors.New("tarve: a notification tag or group is at most 64 characters")
	}
	id := o.ID
	if id == "" {
		a.notifyCount++
		id = "n" + strconv.Itoa(a.notifyCount)
	}
	a.lastNotify = o.OnClick
	if o.OnClick != nil {
		if a.notifyClicks == nil {
			a.notifyClicks = map[string]func(){}
		}
		a.notifyClicks[id] = o.OnClick
		// Unclicked notifications are dismissed eventually: drop the handler 100 notifications on.
		delete(a.notifyClicks, "n"+strconv.Itoa(a.notifyCount-100))
	}
	command := S{"type": "notify", "title": o.Title, "body": o.Body, "id": id}
	for key, value := range map[string]string{"image": o.Image, "tag": o.Tag, "group": o.Group, "args": o.Args} {
		if value != "" {
			command[key] = value
		}
	}
	if o.Silent {
		command["silent"] = true
	}
	// What Windows runs for a click once the app has exited: the app's executable.
	if runtime.GOOS == "windows" {
		if exe, err := os.Executable(); err == nil {
			command["launch"] = []any{exe}
		}
	}
	a.sendPublic(command)
	return nil
}

// OnNotificationClick runs fn on every notification click, after its OnClick, with its ID and
// Args. On Windows that includes a click on a notification of an earlier run, which starts the
// app: register it before Run to receive that one. It returns the function that removes fn.
func (a *App) OnNotificationClick(fn func(NotificationClick)) func() {
	entry := &fn
	a.notifyListeners = append(a.notifyListeners, entry)
	return func() {
		for i, listener := range a.notifyListeners {
			if listener == entry {
				a.notifyListeners = append(a.notifyListeners[:i:i], a.notifyListeners[i+1:]...)
				return
			}
		}
	}
}
