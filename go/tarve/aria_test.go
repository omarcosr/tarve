package tarve

import (
	"strings"
	"testing"
)

// An action a screen reader asks of a virtual accessible node reaches the host's onAccessibleAction,
// and Announce sends what the screen reader is to say.
func TestAccessibleActionReachesTheHostAndAnnounceSendsTheText(t *testing.T) {
	var app *App
	var got []AccessibleActionEvent
	view := func() Child {
		return Window(Props{"title": "t"},
			View(Props{"id": "chart", "role": "img", "aria": S{"label": "Sales", "nodes": []S{
				{"id": "zoom", "role": "slider", "label": "Zoom", "x": 0, "y": 0, "width": 10, "height": 40, "actions": []string{"setValue"}},
			}}, "onAccessibleAction": func(e AccessibleActionEvent) {
				got = append(got, e)
				app.Announce("Zoom 5", AnnounceOptions{Politeness: "assertive"})
			}}))
	}
	bridge := &recordingBridge{scriptedBridge: scriptedBridge{events: []string{
		`{"type":"ready"}`,
		`{"type":"accessibleAction","id":"chart","node":"zoom","action":"setValue","value":5}`,
		`{"type":"closed"}`,
	}}}
	a, err := startApp(view, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	app = a
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	if len(got) != 1 || got[0].Node != "zoom" || got[0].Action != "setValue" || got[0].Value != 5.0 {
		t.Fatalf("onAccessibleAction got %+v", got)
	}
	announced := false
	for _, frame := range bridge.sent {
		announced = announced || (strings.Contains(frame, `"type":"announce"`) && strings.Contains(frame, `"text":"Zoom 5"`) &&
			strings.Contains(frame, `"politeness":"assertive"`))
	}
	if !announced {
		t.Fatalf("no assertive announce command in %q", bridge.sent)
	}
}
