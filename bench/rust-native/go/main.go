// bench/rust-native's scenes in Go (the screen and the measures: ../harness/src/meter/scenes.rs).
// SCENE=counter|list|update|keyed|virtual. It answers "frames" on stdin with `@frames <n>`: frames
// native presented since it was last asked (the meter asks for the idle frames, and after an input
// that did not show).
package main

import (
	"bufio"
	"fmt"
	"log"
	"os"
	"strings"

	"github.com/omarcosr/tarve/go/tarve"
)

const (
	rows        = 2000
	appended    = 1000
	virtualRows = 100_000
)

func label(i int) string { return fmt.Sprintf("Record %d: native layout and text", i) }

func marker(tick int) string {
	switch {
	case tick == 0:
		return "#ff00ff"
	case tick%2 == 1:
		return "#00ff00"
	default:
		return "#0000ff"
	}
}

func row(i int, text string) tarve.Child {
	// The full width: a virtual list's rows are not stretched.
	return tarve.Row(tarve.Props{"key": i, "style": tarve.S{"width": "100%", "height": 36, "shrink": 0}, "gap": 12},
		tarve.Text(tarve.Props{"style": tarve.S{"flex": 1}}, text),
		tarve.Button(tarve.Props{"size": "sm"}, "Open"))
}

func button(text string, onClick func()) tarve.Child {
	return tarve.Button(tarve.Props{"style": tarve.S{"width": 120, "height": 32}, "onClick": onClick}, text)
}

func spacer(width int) tarve.Child { return tarve.View(tarve.Props{"style": tarve.S{"width": width}}) }

func page(top []tarve.Child, content tarve.Child) tarve.Child {
	return tarve.Window(tarve.Props{"title": "bench", "width": 1024, "height": 760},
		tarve.Column(tarve.Props{"flex": 1, "style": tarve.S{"background": "#ffffff"}},
			tarve.Row(tarve.Props{"style": tarve.S{"height": 48, "shrink": 0}}, top),
			content))
}

func main() {
	scene := os.Getenv("SCENE")
	count, tick, next, offset := 0, 0, rows, 0.0
	ids := make([]int, rows)
	for i := range ids {
		ids[i] = i
	}
	take := func(n int) []int {
		out := make([]int, n)
		for i := range out {
			out[i] = next
			next++
		}
		return out
	}
	magenta := func() tarve.Child {
		return tarve.View(tarve.Props{"style": tarve.S{"width": 48, "height": 48, "background": "#ff00ff"}})
	}
	view := func() tarve.Child {
		switch scene {
		case "list", "update":
			list := make([]tarve.Child, rows)
			for i := range list {
				text := label(i)
				if i == 1 && tick > 0 {
					text = fmt.Sprintf("%s %d", label(1), tick)
				}
				list[i] = row(i, text)
			}
			return page([]tarve.Child{magenta(), spacer(16), button("Update", func() { tick++ })},
				tarve.Scroll(tarve.Props{"id": "list", "flex": 1}, tarve.Column(nil, list)))
		case "keyed":
			list := make([]tarve.Child, len(ids))
			for i, id := range ids {
				list[i] = row(id, label(id))
			}
			return page([]tarve.Child{
				tarve.View(tarve.Props{"style": tarve.S{"width": 48, "height": 48, "background": marker(tick)}}),
				spacer(16), button("Replace", func() { ids = take(rows); tick++ }),
				spacer(8), button("Reverse", func() {
					reversed := make([]int, len(ids))
					for i, id := range ids {
						reversed[len(ids)-1-i] = id
					}
					ids = reversed
					tick++
				}),
				spacer(8), button("Append", func() { ids = append(append([]int(nil), ids...), take(appended)...); tick++ }),
			}, tarve.Scroll(tarve.Props{"id": "list", "flex": 1}, tarve.Column(nil, list)))
		case "virtual":
			return page([]tarve.Child{magenta()},
				tarve.VirtualList(tarve.Props{"id": "list", "count": virtualRows, "itemHeight": 36, "overscan": 4, "offset": offset,
					"keyForItem": func(i int) any { return i },
					"renderItem": func(i int) tarve.Child { return row(i, label(i)) },
					"onScroll":   func(value float64) { offset = value },
					"style":      tarve.S{"flex": 1}}))
		default:
			return page([]tarve.Child{magenta(), spacer(16), button("Increment", func() { count++ })},
				tarve.Row(tarve.Props{"style": tarve.S{"height": 36, "shrink": 0}}, tarve.Text(nil, "Count: ", count)))
		}
	}
	app, err := tarve.CreateApp(view, tarve.Options{})
	if err != nil {
		log.Fatal(err)
	}
	go func() {
		lines := bufio.NewScanner(os.Stdin)
		for lines.Scan() {
			if strings.TrimSpace(lines.Text()) != "frames" {
				continue
			}
			frames := "null"
			if stats, err := app.Stats(true); err == nil {
				if phases, ok := stats.Native["phases"].(map[string]any); ok {
					if present, ok := phases["present"].(map[string]any); ok {
						frames = fmt.Sprint(present["count"])
					}
				}
			}
			fmt.Println("@frames " + frames)
		}
	}()
	if err := app.Run(); err != nil {
		log.Fatal(err)
	}
}
