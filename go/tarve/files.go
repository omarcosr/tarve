package tarve

import (
	"encoding/base64"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"time"
)

// ErrUnsupported is the error of a file service the platform does not have (macOS, Android).
var ErrUnsupported = errors.New("tarve: not available on this platform")

// The file services block until native answers: call them from a goroutine, then Post the result.
// They share four native threads, and their timeouts (30 s, two minutes for MoveToTrash) count
// the wait for one: calls stuck on an offline network drive can make the next ones time out.

// fileRequest sends command and returns its answer, or why there is none: ErrUnsupported where
// the platform has none, native's error when it failed.
func (a *App) fileRequest(command S, timeout time.Duration) (map[string]any, error) {
	ev, err := a.Request(command, timeout)
	if err != nil {
		return nil, err
	}
	if supported, _ := ev["supported"].(bool); !supported {
		return nil, ErrUnsupported
	}
	if message, _ := ev["error"].(string); message != "" {
		return nil, errors.New(message)
	}
	return ev, nil
}

// absolute is path as native takes it: a relative path joined to the working directory, any
// other as written, since native spells absolute paths the system's way (C:/a/../b; a \\?\ path
// names the file exactly as written) and refuses /x on Windows, which names no drive, as for the
// TypeScript host.
func absolute(path, call string) (string, error) {
	if path == "" {
		return "", errors.New("tarve: " + call + " needs a path")
	}
	if filepath.IsAbs(path) || os.IsPathSeparator(path[0]) {
		return path, nil
	}
	return filepath.Abs(path)
}

// trashTimeout bounds MoveToTrash: recycling a large folder first measures all of it.
const trashTimeout = 2 * time.Minute

// ShowInFolder opens the file manager on the folder holding path, path selected: Explorer
// (SHOpenFolderAndSelectItems); on Linux the file manager on the session bus
// (org.freedesktop.FileManager1), else xdg-open on the folder. ErrUnsupported on macOS and Android.
func (a *App) ShowInFolder(path string) error {
	path, err := absolute(path, "ShowInFolder")
	if err != nil {
		return err
	}
	_, err = a.fileRequest(S{"type": "showInFolder", "path": path}, 30*time.Second)
	return err
}

// MoveToTrash moves path (a file or a folder) to the trash: the Recycle Bin, undoable from
// Explorer, without any prompt; the FreeDesktop trash on Linux. It never deletes for good: where
// the drive has no Recycle Bin (a network share, a subst drive), its bin is turned off or
// smaller than path (its size limit, a policy), path stays and the error says "no Recycle Bin
// for this drive". ErrUnsupported on macOS and Android.
func (a *App) MoveToTrash(path string) error {
	path, err := absolute(path, "MoveToTrash")
	if err != nil {
		return err
	}
	_, err = a.fileRequest(S{"type": "moveToTrash", "path": path}, trashTimeout)
	return err
}

// FileIcon is an icon's pixels: premultiplied RGBA, Width x Height.
type FileIcon struct {
	RGBA          []byte
	Width, Height int
}

// FileIconOptions names a file (Path, its own icon) or a file type (Extension, "pdf" or ".pdf"),
// and the icon's Size in px (1-256; 0 is 32).
type FileIconOptions struct {
	Path, Extension string
	Size            int
}

// FileIcon is the icon of a file or file type, Size px square: the Shell's icon on Windows, the
// icon theme's for the MIME type on Linux. ErrUnsupported on macOS and Android.
func (a *App) FileIcon(options FileIconOptions) (FileIcon, error) {
	if (options.Path == "") == (options.Extension == "") {
		return FileIcon{}, errors.New("tarve: FileIcon needs either a path or an extension")
	}
	size := options.Size
	if size == 0 {
		size = 32
	}
	if size < 1 || size > 256 {
		return FileIcon{}, errors.New("tarve: FileIcon size must be from 1 to 256 px")
	}
	command := S{"type": "fileIcon", "size": size}
	if options.Path != "" {
		path, err := absolute(options.Path, "FileIcon")
		if err != nil {
			return FileIcon{}, err
		}
		command["path"] = path
	} else {
		if strings.TrimPrefix(options.Extension, ".") == "" {
			return FileIcon{}, errors.New("tarve: FileIcon extension must be a file extension")
		}
		command["extension"] = options.Extension
	}
	ev, err := a.fileRequest(command, 30*time.Second)
	if err != nil {
		return FileIcon{}, err
	}
	data, _ := ev["rgba"].(string)
	rgba, err := base64.StdEncoding.DecodeString(data)
	if err != nil {
		return FileIcon{}, err
	}
	width, _ := ev["width"].(float64)
	height, _ := ev["height"].(float64)
	return FileIcon{RGBA: rgba, Width: int(width), Height: int(height)}, nil
}

// StandardDirectories are the user's directories: the user folders (KNOWNFOLDERID on Windows,
// xdg-user-dirs on Linux; "" where the system has none set, but for Desktop on Linux, which is
// ~/Desktop then), the bases of settings (Config), Data and Cache (%APPDATA% and %LOCALAPPDATA%,
// the XDG base directories), and the app's own folders under them (named by AppIdentity.ID, else
// the executable's name; the TypeScript host takes createApp's appIdentity.id the same way).
// Nothing is created.
type StandardDirectories struct {
	Home, Temp                                             string
	Documents, Downloads, Desktop, Pictures, Music, Videos string
	Config, Data, Cache                                    string
	AppConfig, AppData, AppCache                           string
}

// StandardDirectories asks the system for the user's directories. ErrUnsupported on macOS and
// Android.
func (a *App) StandardDirectories() (StandardDirectories, error) {
	ev, err := a.fileRequest(S{"type": "standardDirectories"}, 30*time.Second)
	if err != nil {
		return StandardDirectories{}, err
	}
	found, _ := ev["directories"].(map[string]any)
	text := func(key string) string {
		value, _ := found[key].(string)
		return value
	}
	d := StandardDirectories{
		Home: text("home"), Temp: text("temp"),
		Documents: text("documents"), Downloads: text("downloads"), Desktop: text("desktop"),
		Pictures: text("pictures"), Music: text("music"), Videos: text("videos"),
		Config: text("config"), Data: text("data"), Cache: text("cache"),
	}
	name := a.directoryName()
	d.AppConfig, d.AppData, d.AppCache = filepath.Join(d.Config, name), filepath.Join(d.Data, name), filepath.Join(d.Cache, name)
	return d, nil
}

// directoryName is the app's folder name: AppIdentity.ID, else the executable's name without
// its extension, with the characters no file name takes replaced by "_".
func (a *App) directoryName() string {
	name := ""
	if a.options.AppIdentity != nil {
		name = a.options.AppIdentity.ID
	}
	if name == "" {
		exe, err := os.Executable()
		if err != nil {
			exe = os.Args[0]
		}
		name = strings.TrimSuffix(filepath.Base(exe), filepath.Ext(exe))
	}
	return strings.Map(func(r rune) rune {
		if r < 0x20 || strings.ContainsRune(`<>:"/\|?*`, r) {
			return '_'
		}
		return r
	}, name)
}
