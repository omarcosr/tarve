package tarve

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"strings"
	"testing"
)

// filesApp is a running app whose bridge answers the file requests with answer's event fields.
func filesApp(t *testing.T, options Options, answer func(command map[string]any) map[string]any) (*App, *answeringBridge) {
	t.Helper()
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(c map[string]any) string {
		fields := answer(c)
		if fields == nil {
			return ""
		}
		fields["type"], fields["requestId"] = c["type"], c["requestId"]
		event, _ := json.Marshal(fields)
		return string(event)
	}}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(func() Child { return Window(Props{"title": "f"}) }, options, bridge)
	if err != nil {
		t.Fatal(err)
	}
	go a.Run()
	<-a.ready
	return a, bridge
}

// ShowInFolder and MoveToTrash send absolute paths and report native's answer: nil once done,
// native's error when it failed, ErrUnsupported where the platform has none.
func TestShowInFolderAndMoveToTrashSendAbsolutePathsAndReportTheAnswer(t *testing.T) {
	var sent []map[string]any
	a, _ := filesApp(t, Options{}, func(c map[string]any) map[string]any {
		switch c["type"] {
		case "showInFolder":
			sent = append(sent, c)
			return map[string]any{"supported": true}
		case "moveToTrash":
			sent = append(sent, c)
			if c["path"] == filepath.Join(must(filepath.Abs(".")), "locked.txt") {
				return map[string]any{"supported": true, "error": "the file is in use"}
			}
			return map[string]any{"supported": false, "error": "moveToTrash is not available on this platform"}
		}
		return nil
	})
	if err := a.ShowInFolder("notes/a.txt"); err != nil {
		t.Fatal(err)
	}
	if sent[0]["path"] != must(filepath.Abs("notes/a.txt")) {
		t.Fatalf("sent %v", sent[0])
	}
	if err := a.MoveToTrash("locked.txt"); err == nil || err.Error() != "the file is in use" {
		t.Fatalf("a failure is native's error: %v", err)
	}
	if err := a.MoveToTrash("/elsewhere/a.txt"); !errors.Is(err, ErrUnsupported) {
		t.Fatalf("an unsupported platform: %v", err)
	}
	if err := a.ShowInFolder(""); err == nil {
		t.Fatal("an empty path is refused before native")
	}
}

// An absolute path goes to native as written, for it to spell the system's way (and refuse /x on
// Windows, as for the TypeScript host); a relative one is joined to the working directory.
func TestAbsolutePathsGoAsWrittenAndRelativeOnesAreResolved(t *testing.T) {
	var sent []any
	a, _ := filesApp(t, Options{}, func(c map[string]any) map[string]any {
		if c["type"] != "moveToTrash" {
			return nil
		}
		sent = append(sent, c["path"])
		return map[string]any{"supported": true}
	})
	long := "/home/ana/" + strings.Repeat("a", 200) + "/" + strings.Repeat("b", 200) + "/notes.txt"
	written := []string{"/home/ana/old/../notes.txt", "/home/ana/Músicas/ä ☃.txt", long}
	if runtime.GOOS == "windows" {
		written = append(written, "C:/Users/ana/old/../notes.txt", `\\?\C:\Users\ana\notes.txt`, `\x\notes.txt`, `C:\Músicas\ä ☃.txt`)
	}
	for _, path := range append(written, "notes/../a.txt") {
		if err := a.MoveToTrash(path); err != nil {
			t.Fatal(err)
		}
	}
	wd, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	want := []any{}
	for _, path := range written {
		want = append(want, path)
	}
	want = append(want, filepath.Join(wd, "a.txt"))
	if !reflect.DeepEqual(sent, want) {
		t.Fatalf("sent %q\nwant %q", sent, want)
	}
}

func must(path string, err error) string {
	if err != nil {
		panic(err)
	}
	return path
}

// FileIcon asks for a path's or an extension's icon at a size and decodes the pixels native sends.
func TestFileIconDecodesThePixelsOfTheSizeAskedFor(t *testing.T) {
	pixels := []byte{1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16}
	var asked []map[string]any
	a, _ := filesApp(t, Options{}, func(c map[string]any) map[string]any {
		if c["type"] != "fileIcon" {
			return nil
		}
		asked = append(asked, c)
		return map[string]any{"supported": true, "width": 2, "height": 2, "rgba": base64.StdEncoding.EncodeToString(pixels)}
	})
	icon, err := a.FileIcon(FileIconOptions{Extension: ".pdf", Size: 2})
	if err != nil {
		t.Fatal(err)
	}
	if icon.Width != 2 || icon.Height != 2 || string(icon.RGBA) != string(pixels) {
		t.Fatalf("icon %+v", icon)
	}
	if _, err := a.FileIcon(FileIconOptions{Path: "a.txt"}); err != nil {
		t.Fatal(err)
	}
	if asked[0]["extension"] != ".pdf" || asked[0]["size"] != 2.0 || asked[0]["path"] != nil {
		t.Fatalf("by extension %v", asked[0])
	}
	if asked[1]["path"] != must(filepath.Abs("a.txt")) || asked[1]["size"] != 32.0 {
		t.Fatalf("by path, default size %v", asked[1])
	}
	for _, bad := range []FileIconOptions{{}, {Path: "a", Extension: "b"}, {Extension: "."}, {Extension: "pdf", Size: 257}} {
		if _, err := a.FileIcon(bad); err == nil {
			t.Fatalf("%+v is refused", bad)
		}
	}
	if len(asked) != 2 {
		t.Fatalf("refused options reached native: %v", asked)
	}
}

// StandardDirectories gives the system's folders and the app's own folders under them, named by
// its identity.
func TestStandardDirectoriesAddTheAppsOwnFolders(t *testing.T) {
	a, _ := filesApp(t, Options{AppIdentity: &AppIdentity{ID: "dev.tarve:Notes", Name: "Notes"}}, func(c map[string]any) map[string]any {
		if c["type"] != "standardDirectories" {
			return nil
		}
		return map[string]any{"supported": true, "directories": map[string]any{
			"home": "/home/ana", "temp": "/tmp", "documents": "/home/ana/Documentos", "downloads": "/home/ana/Downloads",
			"desktop": "/home/ana/Desktop", "config": "/home/ana/.config", "data": "/home/ana/.local/share", "cache": "/home/ana/.cache",
		}}
	})
	d, err := a.StandardDirectories()
	if err != nil {
		t.Fatal(err)
	}
	want := StandardDirectories{
		Home: "/home/ana", Temp: "/tmp", Documents: "/home/ana/Documentos", Downloads: "/home/ana/Downloads", Desktop: "/home/ana/Desktop",
		Config: "/home/ana/.config", Data: "/home/ana/.local/share", Cache: "/home/ana/.cache",
		AppConfig: filepath.Join("/home/ana/.config", "dev.tarve_Notes"), AppData: filepath.Join("/home/ana/.local/share", "dev.tarve_Notes"),
		AppCache: filepath.Join("/home/ana/.cache", "dev.tarve_Notes"),
	}
	if d != want {
		t.Fatalf("directories %+v\nwant %+v", d, want)
	}
}
