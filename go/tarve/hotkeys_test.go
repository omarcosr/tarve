package tarve

import "testing"

// runShortcuts runs an app over the native events and counts each registered hotkey's runs.
func runShortcuts(t *testing.T, events []string, register func(a *App, ran map[string]int)) map[string]int {
	t.Helper()
	bridge := &scriptedBridge{events: append(append([]string{`{"type":"ready"}`}, events...), `{"type":"closed"}`)}
	a, err := startApp(func() Child { return Window(Props{"title": "t"}) }, Options{}, bridge)
	if err != nil {
		t.Fatal(err)
	}
	ran := map[string]int{}
	register(a, ran)
	if err := a.Run(); err != nil {
		t.Fatal(err)
	}
	return ran
}

func TestHotkeysWaitWhileAModalIsOpenUnlessWhileModal(t *testing.T) {
	ran := runShortcuts(t, []string{
		`{"type":"shortcut","shortcut":"Ctrl+S","modal":true}`,
		`{"type":"shortcut","shortcut":"Ctrl+K","modal":true}`,
		`{"type":"shortcut","shortcut":"Ctrl+S"}`,
	}, func(a *App, ran map[string]int) {
		a.RegisterHotkey("Ctrl+S", func() { ran["save"]++ })
		a.RegisterHotkey("Ctrl+K", func() { ran["palette"]++ }, HotkeyOptions{WhileModal: true})
	})
	if ran["save"] != 1 || ran["palette"] != 1 {
		t.Fatalf("save ran %d times, want once (after the modal closed); the whileModal palette toggle ran %d times, want once", ran["save"], ran["palette"])
	}
}

// Keys are named as native names them: ß and ᾳ, whose upper case is not one character, keep theirs.
func TestHotkeysNameTheirKeysAsNativeDoes(t *testing.T) {
	ran := runShortcuts(t, []string{
		`{"type":"shortcut","shortcut":"Ctrl+ß"}`,
		`{"type":"shortcut","shortcut":"Ctrl+ᾳ"}`,
		`{"type":"shortcut","shortcut":"Ctrl+I"}`,
	}, func(a *App, ran map[string]int) {
		a.RegisterHotkey("ctrl+ß", func() { ran["ß"]++ })
		a.RegisterHotkey("ctrl+ᾳ", func() { ran["ᾳ"]++ })
		a.RegisterHotkey("ctrl+i", func() { ran["i"]++ })
	})
	if ran["ß"] != 1 || ran["ᾳ"] != 1 || ran["i"] != 1 {
		t.Fatalf("runs %v, want each hotkey once", ran)
	}
}

func TestHotkeysMatchTheLayoutKeyBeforeTheUSKey(t *testing.T) {
	cyrillicL := `{"type":"shortcut","shortcut":"Ctrl+Д","fallback":"Ctrl+L"}`
	ran := runShortcuts(t, []string{cyrillicL}, func(a *App, ran map[string]int) {
		a.RegisterHotkey("Ctrl+Д", func() { ran["own"]++ })
		a.RegisterHotkey("Ctrl+L", func() { ran["us"]++ })
	})
	if ran["own"] != 1 || ran["us"] != 0 {
		t.Fatalf("with both registered: Ctrl+Д ran %d, Ctrl+L ran %d; want the layout's own key alone", ran["own"], ran["us"])
	}
	ran = runShortcuts(t, []string{cyrillicL}, func(a *App, ran map[string]int) {
		a.RegisterHotkey("Ctrl+L", func() { ran["us"]++ })
	})
	if ran["us"] != 1 {
		t.Fatalf("Ctrl+L ran %d times on Ctrl+Д, want the US key once", ran["us"])
	}
}
