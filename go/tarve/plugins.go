package tarve

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"sort"
	"strings"
	"time"
)

// PluginAPIVersion is the major version of the plugin API this Tarve implements (@tarve/core
// PLUGIN_API_VERSION).
const PluginAPIVersion = 1

// PluginTargets are the targets a plugin can ship a native library for: an OS and CPU named as
// Node.js names them (process.platform-process.arch).
var PluginTargets = []string{"win32-x64", "win32-arm64", "linux-x64", "linux-arm64", "darwin-arm64", "darwin-x64", "android-arm64", "android-x64"}

// HostPluginTarget is the target this process runs on, "" for an OS and CPU no plugin can target.
func HostPluginTarget() string {
	platform := map[string]string{"windows": "win32"}[runtime.GOOS]
	if platform == "" {
		platform = runtime.GOOS
	}
	arch := map[string]string{"amd64": "x64"}[runtime.GOARCH]
	if arch == "" {
		arch = runtime.GOARCH
	}
	if key := platform + "-" + arch; slices.Contains(PluginTargets, key) {
		return key
	}
	return ""
}

// PluginCommand is a command of a plugin: it runs on the goroutine that calls App.Invoke.
type PluginCommand func(args ...any) (any, error)

// Plugin is a Tarve plugin (definePlugin in TypeScript), made with DefinePlugin and installed with
// Options.Plugins: a Go package's commands, lifecycle listeners and native library events.
type Plugin struct {
	// Name is the plugin's (module) name; Version its semver version.
	Name, Version string
	// Namespace prefixes its command ids ("<namespace>.<command>"); default Name.
	Namespace string
	// TarvePluginAPI is the plugin API major version it is written against; default 1.
	TarvePluginAPI int
	// Root is the plugin's directory: relative library paths resolve against it.
	Root string
	// Setup runs once per app, before its window opens; the commands it returns are the plugin's.
	Setup func(ctx *PluginContext) (map[string]PluginCommand, error)
}

var (
	semverPattern    = regexp.MustCompile(`^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$`)
	namespacePattern = regexp.MustCompile(`^[A-Za-z0-9@_][A-Za-z0-9@/_.-]*$`)
	commandPattern   = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_]*$`)
)

// DefinePlugin checks a plugin as definePlugin does and fills in its defaults; it panics on a
// plugin without a name or setup, or with an invalid version, namespace or API version.
func DefinePlugin(p Plugin) *Plugin {
	if strings.TrimSpace(p.Name) == "" {
		panic("tarve: DefinePlugin needs a name")
	}
	if !semverPattern.MatchString(p.Version) {
		panic(fmt.Sprintf("tarve: plugin %s: version must be semver (got %s)", p.Name, p.Version))
	}
	if p.Setup == nil {
		panic(fmt.Sprintf("tarve: plugin %s: setup must be a function", p.Name))
	}
	if p.Namespace == "" {
		p.Namespace = p.Name
	}
	if !namespacePattern.MatchString(p.Namespace) {
		panic(fmt.Sprintf("tarve: plugin %s: invalid namespace %s", p.Name, p.Namespace))
	}
	if p.TarvePluginAPI == 0 {
		p.TarvePluginAPI = 1
	}
	if p.TarvePluginAPI < 1 {
		panic(fmt.Sprintf("tarve: plugin %s: TarvePluginAPI must be a positive integer", p.Name))
	}
	return &p
}

// Client calls the plugin's command name through app: App.Invoke("<namespace>.<name>", args...).
func (p *Plugin) Client(app *App, name string, args ...any) (any, error) {
	return app.Invoke(p.Namespace+"."+name, args...)
}

// PluginRequestOptions are the options of PluginContext.Request.
type PluginRequestOptions struct {
	// Timeout is how long the answer may take: 0 is 10 s, a negative one waits forever (a dialog, a prompt).
	Timeout time.Duration
	// Expect is the answer's event type: another type, or an answer whose error field is set, fails.
	Expect string
}

// PluginLibrary is a native library a plugin opened with LoadLibrary; it closes once the app's
// last window closed, after the plugin's OnClosed listeners.
type PluginLibrary struct {
	Path   string
	handle uintptr
	closed bool
}

// Symbol is the address of the library's exported function or variable name, to call with
// purego.SyscallN or bind with purego.RegisterFunc.
func (l *PluginLibrary) Symbol(name string) (uintptr, error) {
	if l.closed {
		return 0, fmt.Errorf("tarve: plugin library %s is closed", l.Path)
	}
	return dlsym(l.handle, name)
}

// Close closes the library now.
func (l *PluginLibrary) Close() error {
	if l.closed {
		return nil
	}
	l.closed = true
	return dlclose(l.handle)
}

// PluginEventChannel is a channel of events a plugin's native library sends (PluginContext.Events).
type PluginEventChannel struct {
	host    *pluginHost
	channel string
}

// On hears the channel's events, in order, on the app goroutine; the returned func removes it.
func (c PluginEventChannel) On(listener func(data []byte)) func() {
	if listener == nil {
		panic("tarve: plugin events(" + c.channel + ").On needs a function")
	}
	return c.host.channels[c.channel].add(c.host, c.channel, listener)
}

type pluginChannel struct{ listeners []*func([]byte) }

func (ch *pluginChannel) add(host *pluginHost, channel string, listener func([]byte)) func() {
	if ch == nil {
		ch = &pluginChannel{}
		host.channels[channel] = ch
	}
	own := &listener
	ch.listeners = append(ch.listeners, own)
	return func() {
		ch.listeners = slices.DeleteFunc(ch.listeners, func(l *func([]byte)) bool { return l == own })
		if len(ch.listeners) == 0 && host.channels[channel] == ch {
			delete(host.channels, channel)
		}
	}
}

// PluginContext is what a plugin's Setup gets: its identity, the app, and the ways it registers
// commands, hears the app's lifecycle, asks the native runtime and opens its native library.
type PluginContext struct {
	Name, Version string
	// Namespace prefixes the plugin's command ids.
	Namespace string
	// APIVersion is the plugin API this Tarve implements.
	APIVersion int
	// Target is this process's native target (HostPluginTarget), "" when no plugin can target it.
	Target string
	// App is the app the plugin is installed in.
	App    *App
	plugin *Plugin
	host   *pluginHost
}

// RegisterCommand adds a command the UI calls with App.Invoke("<namespace>.<name>", args...); the
// returned func removes it. It panics on an invalid name or one already registered.
func (c *PluginContext) RegisterCommand(name string, handler PluginCommand) func() {
	if !commandPattern.MatchString(name) {
		panic(fmt.Sprintf("tarve: plugin %s: invalid command name %s", c.Name, name))
	}
	if handler == nil {
		panic(fmt.Sprintf("tarve: plugin %s: command %s needs a function", c.Name, name))
	}
	key := c.Namespace + "." + name
	if c.host.commands[key] != nil {
		panic(fmt.Sprintf("tarve: plugin command %s is already registered", key))
	}
	entry := &pluginCommandEntry{plugin: c.Name, handler: handler}
	c.host.commands[key] = entry
	return func() {
		if c.host.commands[key] == entry {
			delete(c.host.commands, key)
		}
	}
}

// OnReady runs listener once the window is up and every plugin's setup finished (soon after the
// call when that already happened); the returned func removes it.
func (c *PluginContext) OnReady(listener func() error) func() {
	h := c.host
	own := &pluginListener{plugin: c.Name, fn: listener}
	h.ready = append(h.ready, own)
	if h.readyFired {
		c.App.Post(func() {
			if slices.Contains(h.ready, own) {
				h.call(own, own.plugin+":ready")
			}
		})
	}
	return func() { h.ready = slices.DeleteFunc(h.ready, func(l *pluginListener) bool { return l == own }) }
}

// OnClosed runs listener once the app's last window closed; the libraries the plugin loaded close
// after these listeners. The returned func removes it.
func (c *PluginContext) OnClosed(listener func() error) func() {
	h := c.host
	own := &pluginListener{plugin: c.Name, fn: listener}
	h.closed = append(h.closed, own)
	return func() { h.closed = slices.DeleteFunc(h.closed, func(l *pluginListener) bool { return l == own }) }
}

// OnOpenUrl hears the links of the app's Protocols (App.OnOpenUrl).
func (c *PluginContext) OnOpenUrl(listener func(url string, event OpenEvent)) func() {
	return c.App.OnOpenUrl(listener)
}

// OnOpenFiles hears the files of the app's FileTypes (App.OnOpenFiles).
func (c *PluginContext) OnOpenFiles(listener func(files []string, event OpenEvent)) func() {
	return c.App.OnOpenFiles(listener)
}

// Request sends a protocol request to the Tarve runtime and returns its answer (what the app's own
// dialogs, permissions and stats use). It blocks until the answer: call it from a goroutine, not a
// handler.
func (c *PluginContext) Request(command S, options ...PluginRequestOptions) (map[string]any, error) {
	var o PluginRequestOptions
	if len(options) > 0 {
		o = options[0]
	}
	timeout := o.Timeout
	if timeout == 0 {
		timeout = 10 * time.Second
	} else if timeout < 0 {
		timeout = 0
	}
	answer, err := c.App.Request(command, timeout)
	if err != nil || o.Expect == "" {
		return answer, err
	}
	if answer["type"] != o.Expect {
		return nil, fmt.Errorf("tarve: plugin %s: expected a %s answer to %v, got %v", c.Name, o.Expect, command["type"], answer["type"])
	}
	if message, _ := answer["error"].(string); message != "" {
		return nil, errors.New(message)
	}
	return answer, nil
}

// ResolveLibrary is where LoadLibrary opens source from: a path, or a map of PluginTargets to
// paths (this process's target picked); a relative path resolves against Plugin.Root (else the
// working directory). Package.json tarve.native discovery and the libraries `tarve build`
// embeds are npm packaging, which a Go plugin has not: it names its library.
func (c *PluginContext) ResolveLibrary(source any) (string, error) {
	var path string
	switch s := source.(type) {
	case string:
		path = s
	case map[string]string:
		if c.Target == "" {
			return "", fmt.Errorf("tarve: plugin %s: no native target for %s-%s", c.Name, runtime.GOOS, runtime.GOARCH)
		}
		if path = s[c.Target]; path == "" {
			return "", fmt.Errorf("tarve: plugin %s has no native library for %s (it ships %s)", c.Name, c.Target, strings.Join(sortedKeys(s), ", "))
		}
	default:
		return "", fmt.Errorf("tarve: plugin %s: LoadLibrary takes a path or a map of PluginTargets to paths", c.Name)
	}
	if !filepath.IsAbs(path) {
		base := c.plugin.Root
		if base == "" {
			base, _ = os.Getwd()
		}
		path = filepath.Join(base, path)
	}
	if _, err := os.Stat(path); err != nil {
		return "", fmt.Errorf("tarve: plugin %s: native library not found: %s. Build it first (e.g. cargo build --release)", c.Name, path)
	}
	return path, nil
}

// LoadLibrary opens the plugin's native library (ResolveLibrary names it). It fails once the app closed.
func (c *PluginContext) LoadLibrary(source any) (*PluginLibrary, error) {
	// The host closes the plugins' libraries once, after the app closed: a later one would stay open.
	if c.host.closes {
		return nil, fmt.Errorf("tarve: plugin %s: the app closed; no library loads after that", c.Name)
	}
	path, err := c.ResolveLibrary(source)
	if err != nil {
		return nil, err
	}
	handle, err := dlopen(path)
	if err != nil {
		return nil, fmt.Errorf("tarve: plugin %s: open %s: %w", c.Name, path, err)
	}
	library := &PluginLibrary{Path: path, handle: handle}
	c.host.libraries = append(c.host.libraries, library)
	return library, nil
}

// Events is the channel of events the plugin's native library sends with
// tarve_plugin_emit(channel, data, len) (EmitAddress); prefix channels with the namespace.
func (c *PluginContext) Events(channel string) PluginEventChannel {
	if channel == "" || len(channel) > 128 {
		panic("tarve: plugin " + c.Name + ": an event channel is 1-128 bytes of text")
	}
	return PluginEventChannel{host: c.host, channel: channel}
}

// EmitAddress is the address of the runtime's tarve_plugin_emit
// (int32_t (*)(const char *channel, const uint8_t *data, size_t len)), to hand to the plugin's
// library once: it reports events through it without linking Tarve. Events sent before the window
// starts are held and delivered once it does.
func (c *PluginContext) EmitAddress() (uintptr, error) {
	path, err := LibraryPath()
	if err != nil {
		return 0, err
	}
	handle, err := dlopen(path)
	if err != nil {
		return 0, err
	}
	return dlsym(handle, "tarve_plugin_emit")
}

type pluginCommandEntry struct {
	plugin  string
	handler PluginCommand
}

type pluginListener struct {
	plugin string
	fn     func() error
}

// pluginHost holds an app's plugins: their commands, listeners, libraries and event channels.
// Windows opened with OpenWindow share their opener's.
type pluginHost struct {
	app                *App
	plugins            []*Plugin
	commands           map[string]*pluginCommandEntry
	failures           map[string]error
	ready, closed      []*pluginListener
	libraries          []*PluginLibrary
	channels           map[string]*pluginChannel
	readyFired, closes bool
}

// newPluginHost checks the plugins and runs each one's Setup.
func newPluginHost(app *App, plugins []*Plugin) (*pluginHost, error) {
	names, namespaces := map[string]bool{}, map[string]bool{}
	for _, p := range plugins {
		if p == nil || p.Setup == nil || p.Namespace == "" {
			return nil, errors.New("tarve: Options.Plugins must come from DefinePlugin")
		}
		if p.TarvePluginAPI > PluginAPIVersion {
			return nil, fmt.Errorf("tarve: plugin %s needs Tarve plugin API %d; this Tarve implements %d. Update tarve", p.Name, p.TarvePluginAPI, PluginAPIVersion)
		}
		if names[p.Name] {
			return nil, fmt.Errorf("tarve: plugin %s is installed twice", p.Name)
		}
		if namespaces[p.Namespace] {
			return nil, fmt.Errorf("tarve: two plugins use the command namespace %s", p.Namespace)
		}
		names[p.Name], namespaces[p.Namespace] = true, true
	}
	h := &pluginHost{app: app, plugins: plugins, commands: map[string]*pluginCommandEntry{}, failures: map[string]error{}, channels: map[string]*pluginChannel{}}
	target := HostPluginTarget()
	for _, p := range plugins {
		ctx := &PluginContext{Name: p.Name, Version: p.Version, Namespace: p.Namespace, APIVersion: PluginAPIVersion, Target: target, App: app, plugin: p, host: h}
		if err := h.setup(ctx); err != nil {
			h.failures[p.Name] = err
			app.reportError("plugin:"+p.Name+":setup", err)
		}
	}
	return h, nil
}

func (h *pluginHost) setup(ctx *PluginContext) (err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("%v", r)
		}
	}()
	commands, err := ctx.plugin.Setup(ctx)
	if err != nil {
		return err
	}
	for _, name := range sortedKeys(commands) {
		ctx.RegisterCommand(name, commands[name])
	}
	return nil
}

// call runs a lifecycle listener, reporting what it returns or panics with.
func (h *pluginHost) call(l *pluginListener, event string) {
	err := func() (err error) {
		defer func() {
			if r := recover(); r != nil {
				err = fmt.Errorf("%v", r)
			}
		}()
		return l.fn()
	}()
	if err != nil {
		h.app.reportError("plugin:"+event, err)
	}
}

// started runs the OnReady listeners: the window is up and every setup finished.
func (h *pluginHost) started() {
	if h.closes || h.readyFired {
		return
	}
	h.readyFired = true
	for _, l := range slices.Clone(h.ready) {
		h.call(l, l.plugin+":ready")
	}
}

// finish runs the OnClosed listeners, then closes the plugins' libraries.
func (h *pluginHost) finish() {
	if h.closes {
		return
	}
	h.closes = true
	for _, l := range slices.Clone(h.closed) {
		h.call(l, l.plugin+":closed")
	}
	for _, library := range h.libraries {
		if err := library.Close(); err != nil {
			h.app.reportError("plugin:closeLibrary", err)
		}
	}
	h.libraries, h.commands, h.channels, h.ready, h.closed = nil, map[string]*pluginCommandEntry{}, map[string]*pluginChannel{}, nil, nil
}

// event delivers a native pluginEvent to its channel's listeners.
func (h *pluginHost) event(channel string, data []byte) {
	ch := h.channels[channel]
	if ch == nil {
		return
	}
	for _, l := range slices.Clone(ch.listeners) {
		listener := *l
		h.app.invoke("event:"+channel, "", func() { listener(data) })
	}
}

func (h *pluginHost) invoke(command string, args []any) (any, error) {
	entry := h.commands[command]
	namespace := command
	if i := strings.LastIndex(command, "."); i >= 0 {
		namespace = command[:i]
	}
	// A command registered before its plugin's setup failed does not run either.
	for _, p := range h.plugins {
		if p.Namespace == namespace && h.failures[p.Name] != nil {
			return nil, fmt.Errorf("tarve: plugin %s failed to set up: %w", p.Name, h.failures[p.Name])
		}
	}
	if entry == nil {
		if len(h.commands) > 0 {
			keys := make([]string, 0, len(h.commands))
			for k := range h.commands {
				keys = append(keys, k)
			}
			sort.Strings(keys)
			return nil, fmt.Errorf("tarve: unknown plugin command: %s (registered: %s)", command, strings.Join(keys, ", "))
		}
		return nil, fmt.Errorf("tarve: unknown plugin command: %s", command)
	}
	return entry.handler(args...)
}

// Invoke calls a plugin command ("<namespace>.<command>", see DefinePlugin) with args and returns
// what it returns; an error when no installed plugin registered it. Windows opened with OpenWindow
// call their opener's plugins.
func (a *App) Invoke(command string, args ...any) (any, error) {
	h := a.pluginHost()
	if h == nil {
		return nil, fmt.Errorf("tarve: unknown plugin command: %s (the app has no plugins)", command)
	}
	return h.invoke(command, args)
}

func (a *App) pluginHost() *pluginHost {
	if a.host != nil {
		return a.host.plugins
	}
	return a.plugins
}
