package tarve

import (
	"encoding/base64"
	"errors"
	"fmt"
	"math"
	"regexp"
	"slices"
	"strings"
	"sync"
	"time"
)

// Phone services, as in @tarve/core: the vibrator, haptic feedback, the orientation lock, the
// system bars, the photo picker, content shared to the app and the links and files it is asked to
// open. Android does them; desktops (Windows, Linux, macOS) answer Supported: false with why.
// The calls that wait for the user (PickMedia, ReadContent) block: call them from a goroutine,
// then Post the result.

// DeviceResult is what a phone service answered: Supported is false where the platform has none
// (every desktop); Error says why it could not.
type DeviceResult struct {
	Supported bool
	Error     string
}

// HapticFeedbackResult adds whether the haptic played: false when the user's settings (or the
// device) left it out.
type HapticFeedbackResult struct {
	DeviceResult
	Performed bool
}

// HapticFeedbackKinds are Android's HapticFeedbackConstants by name; those newer than the device
// play nothing (Performed false).
var HapticFeedbackKinds = []string{
	"longPress", "virtualKey", "keyboardTap", "clockTick", "contextClick", "keyboardRelease", "virtualKeyRelease", "textHandleMove",
	"gestureStart", "gestureEnd", "confirm", "reject", "toggleOn", "toggleOff", "gestureThresholdActivate", "gestureThresholdDeactivate",
	"dragStart", "segmentTick", "segmentFrequentTick",
}

// OrientationLocks are the Screen Orientation API's lock types.
var OrientationLocks = []string{"any", "natural", "portrait", "landscape", "portrait-primary", "portrait-secondary", "landscape-primary", "landscape-secondary"}

// SystemBarsOptions changes the status and navigation bars; nil fields stay as they are.
type SystemBarsOptions struct {
	// StatusBar and NavigationBar show (true) or hide (false) each bar.
	StatusBar, NavigationBar *bool
	// Behavior is how hidden bars come back: "default" (a swipe brings them back) or
	// "immersiveSticky" (a swipe shows them over the app for a moment).
	Behavior string
	// Icons are "light" (for a dark app), "dark" (for a light one) or "auto" (following the
	// window's background, the default). The bars have no colour of their own: they show what
	// the app draws under them, on every Android version, so pick icons that read on it ("light"
	// icons over a light app do not).
	Icons string
	// EdgeToEdge lays the UI out under the bars, the cutout and the keyboard (keeping clear of
	// them is then the app's, with Viewport().SafeArea); false lays it out inside them again. Android 11+.
	EdgeToEdge *bool
}

// PickMediaOptions chooses what the photo picker shows.
type PickMediaOptions struct {
	// Media is "image", "video" or "imageAndVideo" (the default).
	Media string
	// MimeType is one image or video type only ("image/gif"), instead of Media.
	MimeType string
	// Multiple picks several (up to Max when it is above 0, else the system's limit).
	Multiple bool
	Max      int
}

// PickMediaResult holds the content:// URIs picked (none when the picker was dismissed), which
// ReadContent reads.
type PickMediaResult struct {
	DeviceResult
	URIs []string
}

// ReadContentResult holds a content:// URI's bytes.
type ReadContentResult struct {
	DeviceResult
	Data []byte
}

// SharedContent is what another app shared through Android's share sheet: text (a link is text
// too), its subject, and the shared images and files copied into the app's cache.
type SharedContent struct {
	MimeType, Text, Subject string
	Files                   []string
}

func deviceResult(ev map[string]any) DeviceResult {
	r := DeviceResult{}
	r.Supported, _ = ev["supported"].(bool)
	r.Error, _ = ev["error"].(string)
	return r
}

func (a *App) deviceRequest(command S, timeout time.Duration) (map[string]any, error) {
	ev, err := a.Request(command, timeout)
	if err != nil {
		return nil, err
	}
	if ev["type"] != command["type"] {
		return nil, fmt.Errorf("tarve: unexpected native %v response", command["type"])
	}
	return ev, nil
}

// Vibrate plays pattern on Android's vibrator: milliseconds, vibrating and pausing in turn,
// fractions rounded up (one value vibrates that long; none, or zeros, stop it). It needs no
// permission prompt: the APK declares VIBRATE when a package of the app's module names Vibrate
// or HapticFeedback; add it to package.json tarve.android.permissions when another module
// vibrates for the app, or this answers Supported false saying so.
func (a *App) Vibrate(pattern ...float64) (DeviceResult, error) {
	list := make([]any, len(pattern))
	for i, ms := range pattern {
		if math.IsNaN(ms) || math.IsInf(ms, 0) || ms < 0 {
			return DeviceResult{}, errors.New("tarve: vibrate pattern must be milliseconds >= 0")
		}
		list[i] = ms
	}
	ev, err := a.deviceRequest(S{"type": "vibrate", "pattern": list}, 10*time.Second)
	if err != nil {
		return DeviceResult{}, err
	}
	return deviceResult(ev), nil
}

// HapticFeedback plays a system haptic (one of HapticFeedbackKinds) as the user's settings allow.
func (a *App) HapticFeedback(feedback string) (HapticFeedbackResult, error) {
	if !slices.Contains(HapticFeedbackKinds, feedback) {
		return HapticFeedbackResult{}, fmt.Errorf("tarve: unknown haptic feedback %q", feedback)
	}
	ev, err := a.deviceRequest(S{"type": "hapticFeedback", "feedback": feedback}, 10*time.Second)
	if err != nil {
		return HapticFeedbackResult{}, err
	}
	performed, _ := ev["performed"].(bool)
	return HapticFeedbackResult{DeviceResult: deviceResult(ev), Performed: performed}, nil
}

// LockOrientation locks the screen to one of OrientationLocks.
func (a *App) LockOrientation(lock string) (DeviceResult, error) {
	if !slices.Contains(OrientationLocks, lock) {
		return DeviceResult{}, fmt.Errorf("tarve: unknown orientation lock %q", lock)
	}
	ev, err := a.deviceRequest(S{"type": "orientation", "lock": lock}, 10*time.Second)
	if err != nil {
		return DeviceResult{}, err
	}
	return deviceResult(ev), nil
}

// UnlockOrientation lets the screen follow the device and the user's rotation setting again.
func (a *App) UnlockOrientation() (DeviceResult, error) {
	ev, err := a.deviceRequest(S{"type": "orientation"}, 10*time.Second)
	if err != nil {
		return DeviceResult{}, err
	}
	return deviceResult(ev), nil
}

// SetSystemBars shows or hides the status and navigation bars (immersive sticky too), picks
// their icons and lays the UI out under them or not.
func (a *App) SetSystemBars(o SystemBarsOptions) (DeviceResult, error) {
	command := S{"type": "systemBars"}
	if o.StatusBar != nil {
		command["statusBar"] = *o.StatusBar
	}
	if o.NavigationBar != nil {
		command["navigationBar"] = *o.NavigationBar
	}
	if o.EdgeToEdge != nil {
		command["edgeToEdge"] = *o.EdgeToEdge
	}
	switch o.Behavior {
	case "":
	case "default", "immersiveSticky":
		command["behavior"] = o.Behavior
	default:
		return DeviceResult{}, fmt.Errorf("tarve: unknown system bars behavior %q", o.Behavior)
	}
	switch o.Icons {
	case "":
	case "auto", "light", "dark":
		command["icons"] = o.Icons
	default:
		return DeviceResult{}, fmt.Errorf("tarve: unknown system bar icons %q", o.Icons)
	}
	ev, err := a.deviceRequest(command, 10*time.Second)
	if err != nil {
		return DeviceResult{}, err
	}
	return deviceResult(ev), nil
}

var mediaMimeType = regexp.MustCompile(`^(image|video)/[\w.+*-]+$`)

// PickMedia opens the system photo picker and returns the content:// URIs picked. It blocks
// until the user answers.
func (a *App) PickMedia(o PickMediaOptions) (PickMediaResult, error) {
	media := o.Media
	if media == "" {
		media = "imageAndVideo"
	}
	if media != "image" && media != "video" && media != "imageAndVideo" {
		return PickMediaResult{}, fmt.Errorf("tarve: unknown media %q", media)
	}
	command := S{"type": "pickMedia", "media": media, "multiple": o.Multiple}
	if o.MimeType != "" {
		if !mediaMimeType.MatchString(o.MimeType) {
			return PickMediaResult{}, errors.New("tarve: PickMedia MimeType must be an image/… or video/… type")
		}
		command["mimeType"] = o.MimeType
	}
	if o.Max < 0 {
		return PickMediaResult{}, errors.New("tarve: PickMedia Max must be 1 or more")
	}
	if o.Max > 0 {
		command["max"] = o.Max
	}
	ev, err := a.deviceRequest(command, 0)
	if err != nil {
		return PickMediaResult{}, err
	}
	return PickMediaResult{DeviceResult: deviceResult(ev), URIs: stringItems(ev["uris"])}, nil
}

// ReadContent reads a content:// URI (what PickMedia returns). It blocks until it is read.
func (a *App) ReadContent(uri string) (ReadContentResult, error) {
	if !strings.HasPrefix(uri, "content://") {
		return ReadContentResult{}, errors.New("tarve: ReadContent needs a content:// URI")
	}
	ev, err := a.deviceRequest(S{"type": "readContent", "uri": uri}, 0)
	if err != nil {
		return ReadContentResult{}, err
	}
	result := ReadContentResult{DeviceResult: deviceResult(ev)}
	if data, ok := ev["data"].(string); ok && result.Error == "" {
		if result.Data, err = base64.StdEncoding.DecodeString(data); err != nil {
			return ReadContentResult{}, fmt.Errorf("tarve: readContent data: %w", err)
		}
	}
	return result, nil
}

// launchedContent are the listeners of the links, files and shared content the app is asked to
// open, and the launch's own events (replayed to listeners added later). Listeners are added
// from any goroutine; events and replays run on the app's.
type launchedContent struct {
	mu        sync.Mutex
	listeners []launchListener
	next      int
	// launch are the events the app was launched with, in order.
	launch []map[string]any
}

type launchListener struct {
	id int
	// onOpenURL, onOpenFiles or onShareReceived: the one this listener set.
	url   func(string, bool)
	files func([]string, bool)
	share func(SharedContent, bool)
}

func (a *App) listening(id int) bool {
	a.launched.mu.Lock()
	defer a.launched.mu.Unlock()
	return slices.ContainsFunc(a.launched.listeners, func(l launchListener) bool { return l.id == id })
}

// listen adds l, has the launch's events that came before it (the snapshot taken with it, so
// none reaches it twice) replayed to it after this call on the app's goroutine, and returns its
// removal.
func (a *App) listen(l launchListener) func() {
	c := &a.launched
	c.mu.Lock()
	c.next++
	l.id = c.next
	c.listeners = append(c.listeners, l)
	events := slices.Clone(c.launch)
	c.mu.Unlock()
	if len(events) > 0 {
		a.Post(func() {
			for _, ev := range events {
				if a.listening(l.id) {
					a.deliverLaunched(ev, []launchListener{l})
				}
			}
		})
	}
	return func() {
		c.mu.Lock()
		c.listeners = slices.DeleteFunc(c.listeners, func(other launchListener) bool { return other.id == l.id })
		c.mu.Unlock()
	}
}

// OnOpenURL calls fn on the app's goroutine with each link Android asks the app to open (a
// VIEW intent: its protocols and App Links), initial for the one it was launched with, which
// also reaches listeners added later, once. It returns the unsubscribe function.
func (a *App) OnOpenURL(fn func(url string, initial bool)) func() {
	return a.listen(launchListener{url: fn})
}

// OnOpenFiles calls fn with the files Android asks the app to open (copied into its cache),
// like OnOpenURL.
func (a *App) OnOpenFiles(fn func(files []string, initial bool)) func() {
	return a.listen(launchListener{files: fn})
}

// OnShareReceived calls fn with the content other apps share with this one through Android's
// share sheet (the MIME types of package.json tarve.android.shareTargets), like OnOpenURL.
func (a *App) OnShareReceived(fn func(content SharedContent, initial bool)) func() {
	return a.listen(launchListener{share: fn})
}

// launchedEvent delivers a native "open" or "shareReceived" event to every listener; the
// launch's own is kept for listeners added later.
func (a *App) launchedEvent(ev map[string]any) {
	a.launched.mu.Lock()
	if ev["initial"] == true {
		a.launched.launch = append(a.launched.launch, ev)
	}
	listeners := slices.Clone(a.launched.listeners)
	a.launched.mu.Unlock()
	a.deliverLaunched(ev, listeners)
}

func (a *App) deliverLaunched(ev map[string]any, listeners []launchListener) {
	initial := ev["initial"] == true
	ran := false
	run := func(name string, fn func()) {
		if a.invoke(name, "", fn) {
			ran = true
		}
	}
	files := stringItems(ev["files"])
	if ev["type"] == "open" {
		for _, url := range stringItems(ev["urls"]) {
			for _, l := range listeners {
				if l.url != nil {
					run("open", func() { l.url(url, initial) })
				}
			}
		}
		for _, l := range listeners {
			if l.files != nil && len(files) > 0 {
				run("open", func() { l.files(slices.Clone(files), initial) })
			}
		}
	} else {
		content := SharedContent{Files: files}
		content.MimeType, _ = ev["mimeType"].(string)
		content.Text, _ = ev["text"].(string)
		content.Subject, _ = ev["subject"].(string)
		for _, l := range listeners {
			if l.share != nil {
				run("shareReceived", func() {
					shared := content
					shared.Files = slices.Clone(content.Files)
					l.share(shared, initial)
				})
			}
		}
	}
	if ran {
		a.Update()
	}
}
