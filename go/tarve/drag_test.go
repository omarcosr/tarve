package tarve

import (
	"encoding/base64"
	"encoding/json"
	"reflect"
	"testing"
)

// A data drop handler makes the node a data drop target (unless dataDropTarget is given), with
// its dropEffect, as in the TypeScript reconciler.
func TestDataDropHandlersMakeADataDropTarget(t *testing.T) {
	tree := compileTree(func() Child {
		return Window(Props{"title": "d"},
			View(Props{"id": "zone", "dropEffect": "move", "onDataDrop": func(DataDropEvent) {}}),
			View(Props{"id": "off", "dataDropTarget": false, "onDataDrop": func(DataDropEvent) {}}),
			View(Props{"id": "plain"}))
	}, false, "auto", nil, true, &Size{400, 300}, nil)
	if tree.Nodes["zone"].F["dataDropTarget"] != true || tree.Nodes["zone"].F["dropEffect"] != "move" {
		t.Fatalf("zone fields %v", tree.Nodes["zone"].F)
	}
	if tree.Nodes["off"].F["dataDropTarget"] != false {
		t.Fatalf("an explicit dataDropTarget false stays: %v", tree.Nodes["off"].F)
	}
	if _, ok := tree.Nodes["plain"].F["dataDropTarget"]; ok {
		t.Fatal("a node without drop handlers is no data drop target")
	}
}

// Drags from other apps reach the target's handlers: enter with the kinds and effects, over,
// leave, the drop with text, URLs, files and the image's pixels, and the file drop events.
func TestDataAndFileDropEventsReachTheirHandlers(t *testing.T) {
	var log []any
	view := func() Child {
		return Window(Props{"title": "d"},
			View(Props{"id": "zone",
				"onDataDragEnter": func(e DataDragEnterEvent) { log = append(log, e) },
				"onDataDragOver":  func(p Point) { log = append(log, p) },
				"onDataDragLeave": func() { log = append(log, "leave") },
				"onDataDrop":      func(e DataDropEvent) { log = append(log, e) },
				"onFileDragEnter": func(paths []string) { log = append(log, paths) },
				"onFileDragLeave": func() { log = append(log, "file leave") },
				"onFileDrop":      func(e FileDropEvent) { log = append(log, e) },
			}))
	}
	rgba := []byte{1, 2, 3, 4}
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"dataDragEnter","id":"zone","x":1,"y":2,"types":["text","urls"],"effects":["copy","move"]}`,
		`{"type":"dataDragOver","id":"zone","x":3,"y":4}`,
		`{"type":"dataDragLeave","id":"zone"}`,
		`{"type":"fileDragEnter","id":"zone","paths":["C:/a.txt"]}`,
		`{"type":"fileDragLeave","id":"zone"}`,
		`{"type":"fileDrop","id":"zone","paths":["C:/a.txt"],"x":5,"y":6}`,
		`{"type":"dataDrop","id":"zone","x":5,"y":6,"effect":"copy","text":"hi","urls":["https://a.test/"],"paths":["C:/a.txt"],"image":{"width":1,"height":1,"rgba":"` + base64.StdEncoding.EncodeToString(rgba) + `"}}`,
		`{"type":"closed"}`,
	}}}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	text := "hi"
	want := []any{
		DataDragEnterEvent{X: 1, Y: 2, Types: []string{"text", "urls"}, Effects: []string{"copy", "move"}},
		Point{3, 4},
		"leave",
		[]string{"C:/a.txt"},
		"file leave",
		FileDropEvent{Paths: []string{"C:/a.txt"}, X: 5, Y: 6},
		DataDropEvent{X: 5, Y: 6, Effect: "copy", Text: &text, URLs: []string{"https://a.test/"}, Paths: []string{"C:/a.txt"},
			Image: &DroppedImage{Width: 1, Height: 1, RGBA: rgba}},
	}
	if !reflect.DeepEqual(log, want) {
		t.Fatalf("log %+v\nwant %+v", log, want)
	}
}

// StartDrag sends what it drags out (the image as encoded bytes) and returns the effect the
// target took.
func TestStartDragSendsTheDataAndReturnsTheEffect(t *testing.T) {
	bridge := &answeringBridge{events: make(chan string, 8), answer: func(c map[string]any) string {
		if c["type"] != "startDrag" {
			return ""
		}
		id, _ := c["requestId"].(string)
		return `{"type":"dragOut","requestId":"` + id + `","effect":"move","supported":true}`
	}}
	bridge.events <- `{"type":"ready"}`
	a, err := startApp(func() Child { return Window(Props{"title": "d"}, View(Props{"id": "card"})) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	go a.Run()
	<-a.ready
	text := "note"
	result, err := a.StartDrag("card", DragData{Text: &text, URLs: []string{"https://a.test/"}, Paths: []string{"C:/n.txt"}, Image: []byte{0x89, 'P', 'N', 'G'}},
		DragOutOptions{Effects: []string{"copy", "move"}})
	if err != nil {
		t.Fatal(err)
	}
	if result != (DragOutResult{Effect: "move", Supported: true}) {
		t.Fatalf("result %+v", result)
	}
	var sent map[string]any
	bridge.mu.Lock()
	for _, frame := range bridge.sent {
		var command map[string]any
		if json.Unmarshal([]byte(frame), &command) == nil && command["type"] == "startDrag" {
			sent = command
		}
	}
	bridge.mu.Unlock()
	data, _ := sent["data"].(map[string]any)
	image, _ := data["image"].(map[string]any)
	if sent["id"] != "card" || data["text"] != "note" || !reflect.DeepEqual(data["urls"], []any{"https://a.test/"}) ||
		!reflect.DeepEqual(data["paths"], []any{"C:/n.txt"}) || image["kind"] != "encoded" ||
		image["data"] != base64.StdEncoding.EncodeToString([]byte{0x89, 'P', 'N', 'G'}) || !reflect.DeepEqual(sent["effects"], []any{"copy", "move"}) {
		t.Fatalf("sent %v", sent)
	}
	if _, err := a.StartDrag("card", DragData{}, DragOutOptions{}); err == nil {
		t.Fatal("dragging nothing is refused")
	}
}

