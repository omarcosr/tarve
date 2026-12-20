package tarve

import (
	"fmt"
	"reflect"
	"strings"
	"testing"
)

func compiledCalendar(p Props) *CompiledTree {
	return compileTree(func() Child { return Window(Props{"title": "t"}, Calendar(p)) }, false, "auto", nil, true, &Size{400, 600}, nil)
}

// autoFocus focuses a day of the month shown, as TypeScript's compileTree lists it: value's, else
// rangeStart's, rangeEnd's, else the first that can be picked (go/parity cannot see it: focus is
// no node field). A range shown makes the grid multiselectable.
func TestCalendarAutoFocusesADayOfItsMonthAndARangeShownIsMultiselectable(t *testing.T) {
	for _, c := range []struct {
		props        Props
		focus        []string
		multiselects bool
	}{
		// The range starts in March and April 1 is before min: its end.
		{Props{"rangeStart": "2024-03-28", "rangeEnd": "2024-04-03", "min": "2024-04-02", "autoFocus": true}, []string{"c-day-2024-04-03"}, true},
		{Props{"value": "2024-04-05", "rangeStart": "2024-04-02", "autoFocus": true}, []string{"c-day-2024-04-05"}, true},
		{Props{"min": "2024-04-02", "autoFocus": true}, []string{"c-day-2024-04-02"}, false},
		{Props{"rangeStart": "2024-04-02"}, nil, true},
	} {
		c.props["id"], c.props["month"] = "c", "2024-04"
		tree := compiledCalendar(c.props)
		if !reflect.DeepEqual(tree.AutoFocus, c.focus) {
			t.Errorf("%v: autoFocus %v, want %v", c.props, tree.AutoFocus, c.focus)
		}
		aria, _ := asMap(tree.Nodes["c-grid"].F["aria"])
		if multiselects := aria["multiselectable"] == true; multiselects != c.multiselects {
			t.Errorf("%v: multiselectable %v", c.props, multiselects)
		}
	}
}

// Range props read as TypeScript reads them: a rangeEnd alone is no range (one too short to be a
// date included), and a rangeStart or rangeEnd given empty is no date.
func TestCalendarRangePropsReadAsInTypeScript(t *testing.T) {
	tree := compiledCalendar(Props{"id": "c", "month": "2024-04", "rangeEnd": "2024", "autoFocus": true})
	if want := []string{"c-day-2024-04-01"}; !reflect.DeepEqual(tree.AutoFocus, want) {
		t.Fatalf("autoFocus %v, want %v", tree.AutoFocus, want)
	}
	for _, c := range []struct {
		props Props
		want  string
	}{
		{Props{"rangeStart": ""}, "Calendar rangeStart must use YYYY-MM-DD"},
		{Props{"rangeStart": "2024-04-02", "rangeEnd": ""}, "Calendar rangeEnd must use YYYY-MM-DD"},
	} {
		c.props["month"] = "2024-04"
		message := func() (message string) {
			defer func() { message = fmt.Sprint(recover()) }()
			compiledCalendar(c.props)
			return ""
		}()
		if !strings.Contains(message, c.want) {
			t.Errorf("%v: panicked with %q, want %q", c.props, message, c.want)
		}
	}
}
