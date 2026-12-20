package tarve

import (
	"math"
	"reflect"
	"slices"
	"strconv"
	"strings"
	"testing"
)

// virtual-list-fixed.test.tsx "revealFixedItem scrolls the least that shows an item below the
// header, and not at all for one in view".
func TestRevealFixedItemScrollsTheLeastThatShowsAnItemBelowTheHeader(t *testing.T) {
	var scrolls [][3]any
	// 100 rows of 20 px under a 30 px header in a 100 px viewport: 2030 px, 1930 px of scroll.
	reveal := func(index int, offset float64) {
		revealFixedItem(100, index, 20, 100, offset, 30, func(next, max float64, info ScrollInfo) {
			scrolls = append(scrolls, [3]any{next, max, info.Source})
		})
	}
	// Row 10 spans 230..250 of the content: its bottom at the viewport's.
	reveal(10, 0)
	// Row 3 spans 90..110: its top under the header, which covers the viewport's first 30 px.
	reveal(3, 150)
	// Rows 3 to 5 show whole at 60 (under the header the viewport holds 90..160).
	reveal(3, 60)
	reveal(5, 60)
	// An offset past the end counts as the end.
	reveal(99, 5000)
	if want := [][3]any{{150.0, 1930.0, "program"}, {60.0, 1930.0, "program"}}; !reflect.DeepEqual(scrolls, want) {
		t.Fatalf("scrolls %v, want %v", scrolls, want)
	}
}

// virtual-list-fixed.test.tsx "an item kept mounted renders, parked out of sight, while the list
// scrolls it out of view, and once while in view".
func TestAFixedListKeepsAnItemMountedWhileItScrollsOutOfView(t *testing.T) {
	ids := func(offset float64, keepMounted any) []string {
		p := Props{"count": 100, "itemHeight": 20, "height": 100, "offset": offset, "overscan": 0,
			"renderItem": func(i int) Child { return Text(Props{"id": "item-" + strconv.Itoa(i)}, i) }}
		if keepMounted != nil {
			p["keepMounted"] = keepMounted
		}
		tree := compileDirection(t, func() Child { return Window(Props{"title": "t"}, VirtualList(p)) })
		var out []string
		var walk func(n *NNode)
		walk = func(n *NNode) {
			if strings.HasPrefix(n.ID, "item-") {
				out = append(out, n.ID)
			}
			for _, child := range n.Children {
				walk(child)
			}
		}
		walk(tree.Root)
		return out
	}
	window := []string{"item-20", "item-21", "item-22", "item-23", "item-24"}
	for _, c := range []struct {
		offset float64
		keep   any
		want   []string
	}{
		{400, nil, window},
		{400, 3, append(slices.Clone(window), "item-3")},
		{0, 3, []string{"item-0", "item-1", "item-2", "item-3", "item-4"}},
		// An index the items no longer hold keeps nothing.
		{400, 100, window},
	} {
		if got := ids(c.offset, c.keep); !reflect.DeepEqual(got, c.want) {
			t.Fatalf("offset %v keepMounted %v: %v, want %v", c.offset, c.keep, got, c.want)
		}
	}
}

// virtual-list-fixed.test.tsx "contentWidth takes a nonnegative width only"; the list scrolls
// both ways over rows that wide, which fill it while narrower.
func TestContentWidthScrollsAFixedListSideways(t *testing.T) {
	list := func(width float64) *CompiledTree {
		return compileDirection(t, func() Child {
			return Window(Props{"title": "t"}, VirtualList(Props{"id": "v", "count": 1, "itemHeight": 20, "height": 100, "contentWidth": width,
				"renderItem": func(i int) Child { return Text(nil, i) }}))
		})
	}
	for _, width := range []float64{-1, math.NaN(), math.Inf(1)} {
		if !panics(func() { list(width) }) {
			t.Fatalf("contentWidth %v did not panic", width)
		}
	}
	scroll := list(640).Nodes["v"]
	if scroll.F["scrollOrientation"] != "both" {
		t.Fatalf("orientation %v", scroll.F["scrollOrientation"])
	}
	if style := scroll.Children[0].Style; style["width"] != 640.0 || style["minWidth"] != "100%" {
		t.Fatalf("rows' style %v", style)
	}
}
