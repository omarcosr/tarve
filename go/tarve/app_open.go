package tarve

import (
	"errors"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strings"
	"sync"
)

// FileTypeAssociation is a file type the app opens (Options.FileTypes): Ext with or without the
// dot ("tarvenote", ".md"), Name what the system calls these files, Icon and Mime for packages.
type FileTypeAssociation struct {
	Ext, Name, Icon, Mime string
}

var extensionPattern = regexp.MustCompile(`^[a-z0-9][a-z0-9_+-]*(\.[a-z0-9_+-]+)*$`)

// normalizeExtension is ".MD" → "md"; it panics on an invalid extension.
func normalizeExtension(ext string) string {
	value := strings.ToLower(strings.TrimPrefix(strings.TrimSpace(ext), "."))
	if !extensionPattern.MatchString(value) {
		panic("tarve: invalid file extension: " + ext)
	}
	return value
}

// OpenRequest is the links and files in launch arguments (ParseOpenArgs).
type OpenRequest struct {
	URLs  []string
	Files []string
}

var fileArgument = regexp.MustCompile(`(?i)^file:(?://([^/?#]*))?([^?#]*)`)

// fileURLPath is file:///home/a/b%20c.txt → /home/a/b c.txt (C:\… and \\host\… on Windows).
func fileURLPath(raw string, windows bool) (string, error) {
	m := fileArgument.FindStringSubmatch(raw)
	if m == nil {
		return "", errors.New("not a file URL: " + raw)
	}
	host := m[1]
	if strings.EqualFold(host, "localhost") {
		host = ""
	}
	pathname := m[2]
	if pathname == "" {
		pathname = "/"
	}
	lower := strings.ToLower(pathname)
	if strings.Contains(lower, "%2f") || (windows && strings.Contains(lower, "%5c")) {
		return "", errors.New("file URL path must not include encoded separators: " + raw)
	}
	path, err := url.PathUnescape(pathname)
	if err != nil {
		return "", err
	}
	if !windows {
		if host != "" {
			return "", errors.New(`file URL host must be "localhost" or empty: ` + raw)
		}
		return path, nil
	}
	if host != "" {
		return `\\` + host + strings.ReplaceAll(path, "/", `\`), nil
	}
	if len(path) < 3 || path[0] != '/' || path[2] != ':' || !isLetter(path[1]) {
		return "", errors.New("file URL path must be absolute: " + raw)
	}
	return strings.ReplaceAll(path[1:], "/", `\`), nil
}

func isLetter(b byte) bool { return b >= 'a' && b <= 'z' || b >= 'A' && b <= 'Z' }

// ParseOpenArgs picks the links and files out of launch arguments, as @tarve/core parseOpenArgs:
// links of protocols (every scheme:// argument without any), and paths (or file:// URLs, as Linux
// desktops pass %U) of fileTypes (every argument naming an existing file without any). Options
// (-x, --x) are skipped, with the value after a --tarve-* option. Relative paths resolve against cwd.
func ParseOpenArgs(args []string, protocols []string, fileTypes []FileTypeAssociation, cwd string) OpenRequest {
	return parseOpenArgs(args, protocols, fileTypes, cwd, isFile)
}

func isFile(path string) bool {
	info, err := os.Stat(path)
	return err == nil && info.Mode().IsRegular()
}

func parseOpenArgs(args []string, protocols []string, fileTypes []FileTypeAssociation, cwd string, exists func(string) bool) OpenRequest {
	var extensions []string
	for _, t := range fileTypes {
		extensions = append(extensions, "."+normalizeExtension(t.Ext))
	}
	files := []string{}
	for index := 0; index < len(args); index++ {
		arg := args[index]
		if arg == "" || arg == "-" {
			continue
		}
		if strings.HasPrefix(arg, "-") {
			if strings.HasPrefix(arg, "--tarve-") && !strings.Contains(arg, "=") {
				index++
			}
			continue
		}
		var path string
		switch {
		case len(arg) >= 5 && strings.EqualFold(arg[:5], "file:"):
			p, err := fileURLPath(arg, runtime.GOOS == "windows")
			if err != nil {
				continue
			}
			path = p
		case urlArgument.MatchString(arg):
			continue
		case filepath.IsAbs(arg):
			path = arg
		default:
			path = filepath.Join(cwd, arg)
		}
		wanted := false
		if extensions != nil {
			lower := strings.ToLower(path)
			for _, ext := range extensions {
				wanted = wanted || strings.HasSuffix(lower, ext)
			}
		} else {
			wanted = exists(path)
		}
		if wanted && !slices.Contains(files, path) {
			files = append(files, path)
		}
	}
	return OpenRequest{URLs: urlsOf(args, protocols), Files: files}
}

// OpenEvent says where an opened link or file came from: Initial for this process's own launch,
// false for a later launch RequestSingleInstance forwarded; Args and Cwd are that launch's.
type OpenEvent struct {
	Initial bool
	Args    []string
	Cwd     string
}

// openRequests back OnOpenUrl and OnOpenFiles: the launch's own links and files, then those of
// every later launch RequestSingleInstance forwards here.
type openRequests struct {
	app        *App
	urls       listenerList[func(string, OpenEvent)]
	files      listenerList[func([]string, OpenEvent)]
	following  func()
	disposed   bool
	initial    InstanceLaunch
	deliveredU []string
	deliveredF []string
}

func newOpenRequests(a *App) *openRequests {
	cwd, _ := os.Getwd()
	return &openRequests{app: a, initial: InstanceLaunch{Args: append([]string{}, os.Args[1:]...), Cwd: cwd}}
}

func (o *openRequests) parse(launch InstanceLaunch) OpenRequest {
	return parseOpenArgs(launch.Args, o.app.options.Protocols, o.app.options.FileTypes, launch.Cwd, isFile)
}

func (o *openRequests) follow() {
	if o.following == nil && !o.disposed {
		o.following = onForwardedLaunch(func(launch InstanceLaunch) {
			o.app.Post(func() { o.dispatch(launch, false) })
		})
	}
}

// replay hands the initial launch to a listener just added, once, after the call that added it; a
// render follows a listener that ran.
func (o *openRequests) replay(deliver func(OpenRequest, OpenEvent) bool) {
	urls, files := slices.Clone(o.deliveredU), slices.Clone(o.deliveredF)
	o.app.Post(func() {
		if o.disposed {
			return
		}
		parsed := o.parse(o.initial)
		opened := OpenRequest{URLs: append(parsed.URLs, urls...), Files: append(parsed.Files, files...)}
		args := append(append(slices.Clone(o.initial.Args), urls...), files...)
		if deliver(opened, OpenEvent{Initial: true, Args: args, Cwd: o.initial.Cwd}) {
			o.app.Update()
		}
	})
}

// OnOpenUrl hears the links of Options.Protocols the app is asked to open (on Android also its App
// Links): those it was launched with (right after this call, Initial), then those of later
// launches RequestSingleInstance forwards and, on Android, of links opened while it runs. It runs
// on the app goroutine, and a render follows; the returned func removes it.
func (a *App) OnOpenUrl(listener func(url string, event OpenEvent)) func() {
	o := a.opens
	remove := o.urls.add(listener)
	o.follow()
	added := o.urls.entries[len(o.urls.entries)-1]
	o.replay(func(opened OpenRequest, event OpenEvent) bool {
		ran := false
		for _, u := range opened.URLs {
			if slices.Contains(o.urls.entries, added) && a.invoke("open", "", func() { listener(u, event) }) {
				ran = true
			}
		}
		return ran
	})
	return remove
}

// OnOpenFiles hears the files (absolute paths) of Options.FileTypes the app is asked to open, like
// OnOpenUrl. Android copies a shared document into the app's cache first (content:// documents
// only).
func (a *App) OnOpenFiles(listener func(files []string, event OpenEvent)) func() {
	o := a.opens
	remove := o.files.add(listener)
	o.follow()
	added := o.files.entries[len(o.files.entries)-1]
	o.replay(func(opened OpenRequest, event OpenEvent) bool {
		return len(opened.Files) > 0 && slices.Contains(o.files.entries, added) && a.invoke("open", "", func() { listener(opened.Files, event) })
	})
	return remove
}

func (o *openRequests) dispatch(launch InstanceLaunch, initial bool) {
	if o.disposed {
		return
	}
	opened := o.parse(launch)
	event := OpenEvent{Initial: initial, Args: slices.Clone(launch.Args), Cwd: launch.Cwd}
	if o.deliver(opened, event) {
		o.app.Update()
	}
}

// deliver runs the listeners of opened; it reports whether one ran.
func (o *openRequests) deliver(opened OpenRequest, event OpenEvent) bool {
	ran := false
	for _, u := range opened.URLs {
		for _, l := range o.urls.snapshot() {
			if o.app.invoke("open", "", func() { l(u, event) }) {
				ran = true
			}
		}
	}
	if len(opened.Files) > 0 {
		for _, l := range o.files.snapshot() {
			if o.app.invoke("open", "", func() { l(slices.Clone(opened.Files), event) }) {
				ran = true
			}
		}
	}
	return ran
}

// deliverEvent handles an "open" event: links and files the OS already picked for the app
// (Android VIEW intents). Initial ones also reach listeners added later. It reports whether a
// listener ran.
func (o *openRequests) deliverEvent(ev map[string]any) bool {
	if o.disposed {
		return false
	}
	urls, files := stringItems(ev["urls"]), stringItems(ev["files"])
	if len(urls) == 0 && len(files) == 0 {
		return false
	}
	initial := ev["initial"] == true
	if initial {
		o.deliveredU = append(o.deliveredU, urls...)
		o.deliveredF = append(o.deliveredF, files...)
	}
	return o.deliver(OpenRequest{URLs: urls, Files: files}, OpenEvent{Initial: initial, Args: append(slices.Clone(urls), files...), Cwd: o.initial.Cwd})
}

func (o *openRequests) dispose() {
	if o == nil {
		return
	}
	o.disposed = true
	if o.following != nil {
		o.following()
	}
	o.urls.entries, o.files.entries = nil, nil
}

// forwardedLaunches are the listeners of the launches RequestSingleInstance's first instance gets.
var forwardedLaunches struct {
	mu        sync.Mutex
	listeners listenerList[func(InstanceLaunch)]
}

// onForwardedLaunch hears every later launch a first instance gets; the returned func stops.
func onForwardedLaunch(listener func(InstanceLaunch)) func() {
	forwardedLaunches.mu.Lock()
	defer forwardedLaunches.mu.Unlock()
	remove := forwardedLaunches.listeners.add(listener)
	return func() {
		forwardedLaunches.mu.Lock()
		defer forwardedLaunches.mu.Unlock()
		remove()
	}
}

func deliverForwardedLaunch(launch InstanceLaunch) {
	forwardedLaunches.mu.Lock()
	listeners := forwardedLaunches.listeners.snapshot()
	forwardedLaunches.mu.Unlock()
	for _, l := range listeners {
		l(launch)
	}
}
