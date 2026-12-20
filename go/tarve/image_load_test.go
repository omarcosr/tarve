package tarve

import "testing"

// An Image with onLoad asks native for imageLoad (reportLoad) and hears it with the source and
// its natural size, as TypeScript's onLoad does; an image without one asks for nothing.
func TestImageOnLoadReportsLoadsAndHearsThem(t *testing.T) {
	loaded := make(chan ImageLoadEvent, 1)
	a, bridge := liveApp(t, func() Child {
		return Window(Props{"title": "t"},
			Image(Props{"id": "tile", "src": "https://tiles.example/1/0/0.png", "width": 256, "height": 256, "onLoad": func(e ImageLoadEvent) { loaded <- e }}),
			Image(Props{"id": "plain", "src": "https://tiles.example/1/0/1.png", "width": 256, "height": 256}))
	}, Options{}, nil)
	var tile, plain any
	onApp(t, a, func() {
		tile, plain = a.committed.Nodes["tile"].F["reportLoad"], a.committed.Nodes["plain"].F["reportLoad"]
	})
	if tile != true || plain != nil {
		t.Fatalf("reportLoad: tile %v, plain %v", tile, plain)
	}
	bridge.events <- `{"type":"imageLoad","id":"tile","src":"https://tiles.example/1/0/0.png","width":512,"height":512}`
	if got := receive(t, loaded, "onLoad"); got != (ImageLoadEvent{Src: "https://tiles.example/1/0/0.png", Width: 512, Height: 512}) {
		t.Fatalf("onLoad heard %+v", got)
	}
}
