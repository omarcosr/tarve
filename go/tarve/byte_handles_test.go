package tarve

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// bytesBridge records what goes into native by byte handle.
type bytesBridge struct {
	recordingBridge
	doc        string
	windowIcon []byte
	put        [][]byte
	released   []uint32
}

func (b *bytesBridge) start(doc, windowIcon []byte) error {
	b.doc, b.windowIcon = string(doc), windowIcon
	return nil
}

func (b *bytesBridge) putBytes(p []byte) (uint32, error) {
	b.put = append(b.put, append([]byte(nil), p...))
	return uint32(len(b.put)), nil
}

func (b *bytesBridge) releaseBytes(handle uint32) { b.released = append(b.released, handle) }

func TestIconsGoToNativeAsBytesNotBase64(t *testing.T) {
	png := []byte{0x89, 'P', 'N', 'G', 0, 1, 2, 3}
	icon := filepath.Join(t.TempDir(), "icon.png")
	if err := os.WriteFile(icon, png, 0o644); err != nil {
		t.Fatal(err)
	}
	bridge := &bytesBridge{}
	view := func() Child { return Window(Props{"title": "t"}, Text(nil, "hi")) }
	a, err := startApp(view, Options{Icon: icon}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	if string(bridge.windowIcon) != string(png) || strings.Contains(bridge.doc, "windowIcon") {
		t.Fatalf("start got windowIcon %v and a document naming it: %v", bridge.windowIcon, strings.Contains(bridge.doc, "windowIcon"))
	}

	a.Tray(TrayOptions{Tooltip: "t"})
	sent := bridge.sent[len(bridge.sent)-1]
	if len(bridge.put) != 1 || string(bridge.put[0]) != string(png) || !strings.Contains(sent, `"iconData":1`) {
		t.Fatalf("tray put %v and sent %s, want the icon's bytes under handle 1", bridge.put, sent)
	}
	if len(bridge.released) != 1 || bridge.released[0] != 1 {
		t.Fatalf("released %v, want handle 1 once the tray command was sent", bridge.released)
	}
}
