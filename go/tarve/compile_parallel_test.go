package tarve

import (
	"bytes"
	"strconv"
	"testing"
)

// A long list of rows holding the built-in controls compiles on several goroutines to the same
// document as on one (go test -race: the workers share no render state).
func TestLongListsOfControlsCompileAlikeOnEveryCore(t *testing.T) {
	options := []SelectOption{{Value: "a", Label: "A"}, {Value: "b", Label: "B"}}
	view := func() Child {
		rows := make([]Child, 320)
		for i := range rows {
			n := strconv.Itoa(i)
			rows[i] = Row(Props{"key": i, "style": S{"textDirection": []string{"ltr", "rtl"}[i%2]}},
				Switch(Props{"checked": i%3 == 0, "label": "On", "glass": i%4 == 0}),
				Select(Props{"id": "sel-" + n, "value": "a", "options": options}),
				TreeView(Props{"nodes": []TreeNode{{ID: "n", Label: "N"}}}),
				Calendar(Props{"month": "2024-02"}),
				Breadcrumb(Props{"items": []BreadcrumbItem{{Label: "Home", OnClick: func() {}}, {Label: "Here"}}}),
				NavigationMenu(Props{"items": []NavigationMenuItem{{Value: "x", Label: "X"}}}),
				AppMenuBar(Props{"id": "bar-" + n, "items": []MenuBarItem{{Label: "&File", Items: []MenuBarItem{{ID: "open", Label: "Open"}}}}}),
				HoverCard(Props{"id": "card-" + n, "open": i%2 == 0, "trigger": Button(nil, "Hover")}, Text(nil, "card")),
				Menubar(Props{"menus": []MenubarMenu{{Value: "m", Label: "M", Items: []MenubarItem{{Value: "i", Label: "I"}}}}}))
		}
		return Window(Props{"title": "list"}, Column(nil, rows))
	}
	document := func(cores int) []byte {
		defer func(previous int) { workers = previous }(workers)
		workers = cores
		tree := compileTree(view, false, "cpu", newRenderScope(), true, nil, nil)
		return bytes.Clone((&App{}).encodeDocument(tree))
	}
	one, several := document(1), document(4)
	if !bytes.Equal(one, several) {
		t.Fatalf("the list compiled on 4 goroutines differs from the list compiled on one (%d vs %d bytes)", len(several), len(one))
	}
}
