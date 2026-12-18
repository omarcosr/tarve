package tarve

import (
	"net/url"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
)

// ParseOpenArgs keeps links of the app's protocols and paths of its file types (or existing files
// without any), skipping options and the value after a --tarve-* option.
func TestParseOpenArgsPicksLinksAndFiles(t *testing.T) {
	cwd := t.TempDir()
	listed := filepath.Join(cwd, "c.note")
	slashed := filepath.ToSlash(listed)
	if !strings.HasPrefix(slashed, "/") {
		slashed = "/" + slashed
	}
	fileURL := (&url.URL{Scheme: "file", Path: slashed}).String()
	got := ParseOpenArgs([]string{"--tarve-dev", "skipped.note", "-x", "notes://one", "https://other", "a.note", "b.txt", fileURL, "a.note"},
		[]string{"notes"}, []FileTypeAssociation{{Ext: ".NOTE"}}, cwd)
	want := OpenRequest{URLs: []string{"notes://one"}, Files: []string{filepath.Join(cwd, "a.note"), listed}}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("ParseOpenArgs() = %+v, want %+v", got, want)
	}
	if err := os.WriteFile(filepath.Join(cwd, "x.bin"), nil, 0o644); err != nil {
		t.Fatal(err)
	}
	got = ParseOpenArgs([]string{"x.bin", "missing.bin", "any://thing"}, nil, nil, cwd)
	want = OpenRequest{URLs: []string{"any://thing"}, Files: []string{filepath.Join(cwd, "x.bin")}}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("ParseOpenArgs() without filters = %+v, want %+v", got, want)
	}
}

type openedItem struct {
	kind    string
	values  []string
	initial bool
}

// OnOpenUrl and OnOpenFiles hear native's open events, replay the initial ones to a listener added
// later, and hear the launches RequestSingleInstance forwards; a removed listener hears no more.
func TestOpenUrlAndFilesFromEventsAndForwardedLaunches(t *testing.T) {
	opened := make(chan openedItem, 16)
	a, bridge := liveApp(t, func() Child { return Window(Props{"title": "t"}) },
		Options{Protocols: []string{"notes"}, FileTypes: []FileTypeAssociation{{Ext: "note"}}}, nil)
	var offURL func()
	onApp(t, a, func() {
		offURL = a.OnOpenUrl(func(u string, e OpenEvent) { opened <- openedItem{"url", []string{u}, e.Initial} })
	})
	bridge.events <- `{"type":"open","urls":["notes://first"],"files":["/shared/a.note"],"initial":true}`
	if got := receive(t, opened, "initial url"); !reflect.DeepEqual(got, openedItem{"url", []string{"notes://first"}, true}) {
		t.Fatalf("initial url %+v", got)
	}
	onApp(t, a, func() {
		a.OnOpenFiles(func(files []string, e OpenEvent) { opened <- openedItem{"files", files, e.Initial} })
	})
	if got := receive(t, opened, "replayed files"); !reflect.DeepEqual(got, openedItem{"files", []string{"/shared/a.note"}, true}) {
		t.Fatalf("replayed files %+v", got)
	}
	cwd := t.TempDir()
	deliverForwardedLaunch(InstanceLaunch{Args: []string{"--flag", "notes://later", "b.note", "c.txt"}, Cwd: cwd})
	for _, want := range []openedItem{{"url", []string{"notes://later"}, false}, {"files", []string{filepath.Join(cwd, "b.note")}, false}} {
		if got := receive(t, opened, want.kind); !reflect.DeepEqual(got, want) {
			t.Fatalf("forwarded %+v, want %+v", got, want)
		}
	}
	onApp(t, a, offURL)
	deliverForwardedLaunch(InstanceLaunch{Args: []string{"notes://gone", "d.note"}, Cwd: cwd})
	if got := receive(t, opened, "files after removing the url listener"); got.kind != "files" {
		t.Fatalf("a removed url listener heard %+v", got)
	}
	onApp(t, a, func() {})
	if len(opened) != 0 {
		t.Fatalf("unexpected %+v", <-opened)
	}
}
