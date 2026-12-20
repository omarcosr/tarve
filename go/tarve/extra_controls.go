package tarve

import (
	"fmt"
	"math"
	"reflect"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"
)

// Display controls of @tarve/core (extra-controls.ts).

// Skeleton props: width ("100%"), height (16), radius (RadiusSm), style.
func Skeleton(p Props) *VNode {
	p = copyProps(p)
	width, height, radius := p["width"], p["height"], p["radius"]
	if width == nil {
		width = "100%"
	}
	if height == nil {
		height = 16
	}
	if radius == nil {
		radius = RadiusSm
	}
	style := styleOf(p)
	without(p, "width", "height", "radius", "style")
	p["style"] = merge(S{"width": width, "height": height, "radius": radius, "shrink": 0, "background": T.Muted}, style)
	return View(p)
}

// Spinner is a loading indicator: an arc that turns once every 800 ms, rotated natively by
// style spin. Props: size (18), label ("Loading"), style.
func Spinner(p Props) *VNode {
	p = copyProps(p)
	size := p["size"]
	if size == nil {
		size = 18
	}
	label := orString(p["label"], "Loading")
	style := styleOf(p)
	without(p, "size", "label", "style")
	p["control"], p["size"], p["viewBox"], p["strokeWidth"], p["color"] = S{"role": "progress", "label": label}, size, "0 0 24 24", 2.5, T.Foreground
	p["style"] = merge(S{"spin": 800}, style)
	return Svg(p, SvgEl("circle", "cx", 12, "cy", 12, "r", 9, "opacity", 0.2), Path("M12 3a9 9 0 0 1 9 9"))
}

// Avatar props: src, fallback ("?"), size (40), fit ("cover"), id, style.
func Avatar(p Props) *VNode {
	p = copyProps(p)
	src, fallback := str(p, "src"), orString(p["fallback"], "?")
	size := numOr(p, "size", 40)
	fit := orString(p["fit"], "cover")
	id, style := str(p, "id"), styleOf(p)
	without(p, "src", "fallback", "size", "fit", "style")
	if id == "" {
		delete(p, "id")
	}
	radius := size / 2
	var content Child
	if src != "" {
		ip := Props{"src": src, "fit": fit, "style": S{"width": "100%", "height": "100%", "radius": radius}}
		if id != "" {
			ip["id"] = id + "-image"
		}
		content = Image(ip)
	} else {
		tp := Props{"size": math.Max(11, math.Round(size*0.36)), "weight": 600, "color": T.MutedForeground, "children": fallback}
		if id != "" {
			tp["id"] = id + "-fallback"
		}
		content = Text(tp)
	}
	p["style"] = merge(S{"position": "relative", "width": size, "height": size, "radius": radius, "shrink": 0, "align": "center",
		"justify": "center", "background": T.Muted}, style)
	p["children"] = content
	return View(p)
}

// BreadcrumbItem is one step of a Breadcrumb; one with OnClick (not the last) is a button.
type BreadcrumbItem struct {
	Label    string
	Disabled bool
	OnClick  func()
}

// Breadcrumb props: items ([]BreadcrumbItem), separator ("/"; a string or an element), id, style.
func Breadcrumb(p Props) *VNode { return jsx(breadcrumbType, p) }

// Breadcrumb renders where the compiler reaches it, so it has its own direction.
var breadcrumbType = &controlType{render: breadcrumb}

func breadcrumb(p Props, at place) Child {
	p = copyProps(p)
	items, _ := p["items"].([]BreadcrumbItem)
	separator, hasSeparator := p["separator"]
	if !hasSeparator || separator == nil {
		separator = "/"
	}
	id, style := str(p, "id"), styleOf(p)
	without(p, "items", "separator", "style")
	if id == "" {
		delete(p, "id")
	}
	// Text mirrors as it shapes; an icon turns to point along the trail.
	rtl := at.direction(style["textDirection"]) == "rtl"
	withID := func(q Props, suffix string) Props {
		if id != "" {
			q["id"] = id + suffix
		}
		return q
	}
	var children []Child
	for index, item := range items {
		if index > 0 {
			if _, text := jsString(separator); text {
				children = append(children, Text(withID(Props{"size": 13, "color": T.MutedForeground, "children": separator}, "-separator-"+strconv.Itoa(index))))
			} else if rtl {
				children = append(children, View(withID(Props{"style": S{"transform": S{"scaleX": -1}}, "children": separator}, "-separator-"+strconv.Itoa(index))))
			} else {
				children = append(children, separator)
			}
		}
		current := index == len(items)-1
		if item.OnClick != nil && !current {
			color := T.MutedForeground
			if item.Disabled {
				color = T.DisabledForeground
			}
			children = append(children, Pressable(withID(Props{"disabled": trueOrNil(item.Disabled), "control": S{"role": "button", "label": item.Label},
				"onClick": item.OnClick,
				"style": S{"padding": S{"left": 4, "right": 4, "top": 2, "bottom": 2}, "radius": RadiusSm, "background": transparent,
					"hover": S{"background": T.Muted}},
				"children": Text(Props{"size": 13, "color": color, "children": item.Label})}, "-item-"+strconv.Itoa(index))))
			continue
		}
		weight, color := 400, T.MutedForeground
		if current {
			weight, color = 500, T.Foreground
		}
		children = append(children, Text(withID(Props{"size": 13, "weight": weight, "color": color, "children": item.Label}, "-item-"+strconv.Itoa(index))))
	}
	p["gap"], p["style"], p["children"] = 4, style, children
	return Row(p)
}

// paginationRange is the pages a Pagination shows, 0 for an ellipsis.
func paginationRange(page, pageCount, siblingCount int) []int {
	wanted := map[int]bool{1: true, pageCount: true}
	for value := page - siblingCount; value <= page+siblingCount; value++ {
		if value >= 1 && value <= pageCount {
			wanted[value] = true
		}
	}
	ordered := make([]int, 0, len(wanted))
	for v := range wanted {
		ordered = append(ordered, v)
	}
	slices.Sort(ordered)
	var result []int
	for index, v := range ordered {
		if index > 0 && v-ordered[index-1] > 1 {
			result = append(result, 0)
		}
		result = append(result, v)
	}
	return result
}

func intProp(p Props, key string, fallback float64, message string) int {
	v := numOr(p, key, fallback)
	if v != math.Trunc(v) || !finite(v) {
		panic("tarve: " + message)
	}
	return int(v)
}

// Pagination props: page, pageCount, siblingCount (1), disabled, onPageChange(int), id, style.
func Pagination(p Props) *VNode {
	p = copyProps(p)
	pageCount := intProp(p, "pageCount", math.NaN(), "Pagination pageCount must be a positive integer")
	if pageCount < 1 {
		panic("tarve: Pagination pageCount must be a positive integer")
	}
	page := intProp(p, "page", math.NaN(), "Pagination page must be within pageCount")
	if page < 1 || page > pageCount {
		panic("tarve: Pagination page must be within pageCount")
	}
	siblingCount := intProp(p, "siblingCount", 1, "Pagination siblingCount must be a non-negative integer")
	if siblingCount < 0 {
		panic("tarve: Pagination siblingCount must be a non-negative integer")
	}
	disabled := p["disabled"]
	onPageChange, _ := p["onPageChange"].(func(int))
	id, style := str(p, "id"), styleOf(p)
	without(p, "page", "pageCount", "siblingCount", "disabled", "onPageChange", "style")
	if id == "" {
		delete(p, "id")
	}
	buttonStyle := S{"minWidth": 34, "padding": S{"left": 8, "right": 8}}
	goTo := func(next int) func() {
		return func() {
			if onPageChange != nil {
				onPageChange(next)
			}
		}
	}
	button := func(suffix, variant string, off any, page int, label any) *VNode {
		bp := Props{"variant": variant, "size": "sm", "disabled": off, "onClick": goTo(page), "style": buttonStyle, "children": label}
		if id != "" {
			bp["id"] = id + suffix
		}
		return Button(bp)
	}
	children := []Child{button("-previous", "outline", truthy(disabled) || page == 1, page-1, "‹")}
	ellipsis := 0
	for _, value := range paginationRange(page, pageCount, siblingCount) {
		if value == 0 {
			tp := Props{"size": 13, "color": T.MutedForeground, "style": S{"width": 24, "textAlign": "center"}, "children": "…"}
			if id != "" {
				tp["id"] = id + "-ellipsis-" + strconv.Itoa(ellipsis)
			}
			ellipsis++
			children = append(children, Text(tp))
			continue
		}
		variant := "ghost"
		if value == page {
			variant = "default"
		}
		children = append(children, button("-page-"+strconv.Itoa(value), variant, disabled, value, value))
	}
	children = append(children, button("-next", "outline", truthy(disabled) || page == pageCount, page+1, "›"))
	p["gap"], p["style"], p["children"] = 4, style, children
	return Row(p)
}

var calendarMonths = []string{"January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"}
var calendarWeekdays = []string{"Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"}

type parsedDate struct {
	year, month, day int
	serial           time.Time
}

var calendarDatePattern = regexp.MustCompile(`^(\d{4})-(\d{2})-(\d{2})$`)
var calendarMonthPattern = regexp.MustCompile(`^(\d{4})-(\d{2})$`)

func parseCalendarDate(value, label string) parsedDate {
	m := calendarDatePattern.FindStringSubmatch(value)
	if m == nil {
		panic("tarve: " + label + " must use YYYY-MM-DD")
	}
	year, _ := strconv.Atoi(m[1])
	month, _ := strconv.Atoi(m[2])
	day, _ := strconv.Atoi(m[3])
	serial := time.Date(year, time.Month(month), day, 0, 0, 0, 0, time.UTC)
	if serial.Year() != year || int(serial.Month()) != month || serial.Day() != day {
		panic("tarve: " + label + " must be a valid calendar date")
	}
	return parsedDate{year, month, day, serial}
}

func parseCalendarMonth(value string) (year, month int) {
	m := calendarMonthPattern.FindStringSubmatch(value)
	if m == nil {
		panic("tarve: Calendar month must use YYYY-MM")
	}
	year, _ = strconv.Atoi(m[1])
	month, _ = strconv.Atoi(m[2])
	if month < 1 || month > 12 {
		panic("tarve: Calendar month must be between 01 and 12")
	}
	return year, month
}

func calendarDateString(t time.Time) string {
	return fmt.Sprintf("%04d-%02d-%02d", t.Year(), int(t.Month()), t.Day())
}

func moveCalendarMonth(value string, amount int) string {
	year, month := parseCalendarMonth(value)
	t := time.Date(year, time.Month(month+amount), 1, 0, 0, 0, 0, time.UTC)
	return fmt.Sprintf("%04d-%02d", t.Year(), int(t.Month()))
}

func validateCalendarInputs(month, value, min, max string, weekStartsOn int) (selected, minimum, maximum *parsedDate) {
	parseCalendarMonth(month)
	if weekStartsOn < 0 || weekStartsOn > 6 {
		panic("tarve: Calendar weekStartsOn must be between 0 and 6")
	}
	parse := func(v, label string) *parsedDate {
		if v == "" {
			return nil
		}
		d := parseCalendarDate(v, label)
		return &d
	}
	selected, minimum, maximum = parse(value, "Calendar value"), parse(min, "Calendar min"), parse(max, "Calendar max")
	if minimum != nil && maximum != nil && minimum.serial.After(maximum.serial) {
		panic("tarve: Calendar min must be before or equal to max")
	}
	if selected != nil && minimum != nil && selected.serial.Before(minimum.serial) {
		panic("tarve: Calendar value must be on or after min")
	}
	if selected != nil && maximum != nil && selected.serial.After(maximum.serial) {
		panic("tarve: Calendar value must be on or before max")
	}
	return selected, minimum, maximum
}

// calendarKeyTarget is the date a key moves a date grid's focus to (WAI-ARIA), within min/max and
// past dates isDateDisabled rejects, a year of repeats at most; "" for none.
func calendarKeyTarget(from parsedDate, key string, weekStartsOn int, minimum, maximum *parsedDate, isDateDisabled func(string) bool) string {
	day := 24 * time.Hour
	weekStart := from.serial.Add(-time.Duration((int(from.serial.Weekday())-weekStartsOn+7)%7) * day)
	var move func(attempt int) time.Time
	switch key {
	case "ArrowLeft":
		move = func(a int) time.Time { return from.serial.Add(-time.Duration(a) * day) }
	case "ArrowRight":
		move = func(a int) time.Time { return from.serial.Add(time.Duration(a) * day) }
	case "ArrowUp":
		move = func(a int) time.Time { return from.serial.Add(-time.Duration(a*7) * day) }
	case "ArrowDown":
		move = func(a int) time.Time { return from.serial.Add(time.Duration(a*7) * day) }
	case "Home":
		move = func(a int) time.Time {
			t := weekStart.Add(time.Duration(a-1) * day)
			if t.After(from.serial) {
				return from.serial
			}
			return t
		}
	case "End":
		move = func(a int) time.Time {
			t := weekStart.Add(time.Duration(7-a) * day)
			if t.Before(from.serial) {
				return from.serial
			}
			return t
		}
	case "PageUp", "PageDown":
		months := 1
		if key == "PageUp" {
			months = -1
		}
		move = func(a int) time.Time {
			length := time.Date(from.year, time.Month(from.month+months*a+1), 0, 0, 0, 0, 0, time.UTC).Day()
			return time.Date(from.year, time.Month(from.month+months*a), min(from.day, length), 0, 0, 0, 0, time.UTC)
		}
	default:
		return ""
	}
	previous := from.serial
	for attempt := 1; attempt <= 366; attempt++ {
		t := move(attempt)
		if minimum != nil && t.Before(minimum.serial) {
			t = minimum.serial
		}
		if maximum != nil && t.After(maximum.serial) {
			t = maximum.serial
		}
		if t.Equal(from.serial) {
			return ""
		}
		// Held at min/max: that date was already rejected.
		if t.Equal(previous) {
			continue
		}
		date := calendarDateString(t)
		if isDateDisabled == nil || !isDateDisabled(date) {
			return date
		}
		previous = t
	}
	return ""
}

// Calendar props: month ("YYYY-MM"), value, min, max ("YYYY-MM-DD"), weekStartsOn (0–6),
// disabled, isDateDisabled(func(string) bool), onValueChange(string), onMonthChange(string),
// rangeStart and rangeEnd ("YYYY-MM-DD": the dates between them, both included, shown selected),
// autoFocus (a day of month takes focus: value's, else rangeStart's, rangeEnd's, else the first
// that can be picked), id, style and the base props.
func Calendar(p Props) *VNode { return jsx(calendarType, p) }

// Calendar renders where the compiler reaches it, so it has its own path and direction; it calls
// the app's isDateDisabled as it renders.
var calendarType = &controlType{render: calendarView, serial: func(p Props) bool { return p["isDateDisabled"] != nil }}

func calendarView(p Props, at place) Child {
	p = copyProps(p)
	month, value, minDate, maxDate := str(p, "month"), str(p, "value"), str(p, "min"), str(p, "max")
	weekStartsOn := intProp(p, "weekStartsOn", 0, "Calendar weekStartsOn must be between 0 and 6")
	disabled := p["disabled"]
	isDateDisabled, _ := p["isDateDisabled"].(func(string) bool)
	onValueChange, _ := p["onValueChange"].(func(string))
	onMonthChange, _ := p["onMonthChange"].(func(string))
	// Given at all, as TypeScript's undefined is not: an empty one is no date.
	rangeStart, hasStart := p["rangeStart"].(string)
	rangeEnd, hasEnd := p["rangeEnd"].(string)
	autoFocus := truthy(p["autoFocus"])
	id, style := str(p, "id"), styleOf(p)
	without(p, "month", "value", "min", "max", "weekStartsOn", "disabled", "isDateDisabled", "onValueChange", "onMonthChange", "rangeStart", "rangeEnd", "autoFocus", "style")
	if id == "" {
		delete(p, "id")
	}
	selected, minimum, maximum := validateCalendarInputs(month, value, minDate, maxDate, weekStartsOn)
	var rangeFrom, rangeTo *time.Time
	if hasStart {
		from := parseCalendarDate(rangeStart, "Calendar rangeStart").serial
		to := from
		if hasEnd {
			to = parseCalendarDate(rangeEnd, "Calendar rangeEnd").serial
		}
		if to.Before(from) {
			panic("tarve: Calendar rangeStart must be before or equal to rangeEnd")
		}
		rangeFrom, rangeTo = &from, &to
	}
	base := id
	if base == "" {
		base = at.path
	}
	focus := focusLater(at.scope)
	// Right-to-left the weeks run from the right, so Left is the next day.
	direction := at.direction(style["textDirection"])
	year, monthNumber := parseCalendarMonth(month)
	daysInMonth := time.Date(year, time.Month(monthNumber+1), 0, 0, 0, 0, 0, time.UTC).Day()
	firstWeekday := int(time.Date(year, time.Month(monthNumber), 1, 0, 0, 0, 0, time.UTC).Weekday())
	leading := (firstWeekday - weekStartsOn + 7) % 7
	trailing := (7 - (leading+daysInMonth)%7) % 7
	blank := func(key string) Child {
		return View(Props{"key": key, "control": S{"role": "gridcell"}, "style": S{"width": 34, "height": 34}})
	}
	var cells []Child
	for index := range leading {
		cells = append(cells, blank("leading-"+strconv.Itoa(index)))
	}
	isBlocked := func(date string, serial time.Time) bool {
		return truthy(disabled) || (minimum != nil && serial.Before(minimum.serial)) ||
			(maximum != nil && serial.After(maximum.serial)) || (isDateDisabled != nil && isDateDisabled(date))
	}
	focusDate := ""
	if autoFocus {
		open := func(date string) bool {
			return strings.HasPrefix(date, month) && !isBlocked(date, parseCalendarDate(date, "Calendar date").serial)
		}
		for _, date := range []string{value, rangeStart, rangeEnd} {
			if open(date) {
				focusDate = date
				break
			}
		}
		for day := 1; focusDate == "" && day <= daysInMonth; day++ {
			if date := calendarDateString(time.Date(year, time.Month(monthNumber), day, 0, 0, 0, 0, time.UTC)); open(date) {
				focusDate = date
			}
		}
	}
	for day := 1; day <= daysInMonth; day++ {
		parsed := parsedDate{year, monthNumber, day, time.Date(year, time.Month(monthNumber), day, 0, 0, 0, 0, time.UTC)}
		date := calendarDateString(parsed.serial)
		blocked := isBlocked(date, parsed.serial)
		within := rangeFrom != nil && !parsed.serial.Before(*rangeFrom) && !parsed.serial.After(*rangeTo)
		active := (selected != nil && selected.serial.Equal(parsed.serial)) ||
			(within && (parsed.serial.Equal(*rangeFrom) || parsed.serial.Equal(*rangeTo)))
		variant := "ghost"
		if active {
			variant = "default"
		} else if within {
			variant = "secondary"
		}
		color := T.Foreground
		if blocked {
			color = T.DisabledForeground
		} else if active {
			color = T.PrimaryForeground
		} else if within {
			color = T.SecondaryForeground
		}
		cell := Props{"key": date, "id": base + "-day-" + date, "disabled": blocked,
			"control": S{"role": "gridcell", "label": date, "selected": active || within},
			"onClick": func() {
				if onValueChange != nil {
					onValueChange(date)
				}
			},
			// A gridcell's arrow, Home/End and Page keys move focus only: Enter or Space picks the date.
			"onKeyDown": func(key string) {
				target := calendarKeyTarget(parsed, logicalArrow(key, direction), weekStartsOn, minimum, maximum, isDateDisabled)
				if target == "" {
					return
				}
				if target[:7] != month && onMonthChange != nil {
					onMonthChange(target[:7])
				}
				focus(base + "-day-" + target)
			},
			"style": merge(S{"width": 34, "minWidth": 34, "height": 34, "padding": 0, "align": "center", "justify": "center", "shrink": 0},
				buttonVariants[variant], S{"disabled": S{"background": T.Disabled, "foreground": T.DisabledForeground}}),
			"children": Text(Props{"size": 13, "weight": 500, "color": color, "children": day})}
		if date == focusDate {
			cell["autoFocus"] = true
		}
		cells = append(cells, Pressable(cell))
	}
	for index := range trailing {
		cells = append(cells, blank("trailing-"+strconv.Itoa(index)))
	}
	var weeks []Child
	for index := 0; index < len(cells); index += 7 {
		weeks = append(weeks, View(Props{"key": "week-" + strconv.Itoa(index/7), "control": S{"role": "row"},
			"style": S{"display": "grid", "columns": 7, "gap": 4}, "children": cells[index:min(index+7, len(cells))]}))
	}
	weekdays := make([]Child, 7)
	for index := range weekdays {
		label := calendarWeekdays[(weekStartsOn+index)%7]
		weekdays[index] = View(Props{"key": "weekday-" + strconv.Itoa(index), "control": S{"role": "columnheader", "label": label}, "style": S{"width": 34},
			"children": Text(Props{"size": 11, "weight": 500, "color": T.MutedForeground, "style": S{"width": 34, "textAlign": "center"}, "children": label})})
	}
	title := calendarMonths[monthNumber-1] + " " + strconv.Itoa(year)
	sub := func(suffix string, q Props) Props {
		if id != "" {
			q["id"] = id + suffix
		}
		return q
	}
	stepMonth := func(amount int) func() {
		return func() {
			if onMonthChange != nil {
				onMonthChange(moveCalendarMonth(month, amount))
			}
		}
	}
	navStyle := S{"width": 32, "minWidth": 32, "padding": 0}
	grid := Props{"control": S{"role": "grid", "label": title}, "gap": 10, "children": []Child{
		View(Props{"key": "weekdays", "control": S{"role": "row"}, "style": S{"display": "grid", "columns": 7, "gap": 4}, "children": weekdays}),
		Column(Props{"key": "weeks", "gap": 4, "children": weeks}),
	}}
	// A range shown holds several selected days.
	if rangeFrom != nil {
		grid["aria"] = S{"multiselectable": true}
	}
	p["gap"] = 10
	p["style"] = merge(S{"width": 270, "padding": 12, "background": T.Card, "borderWidth": 1, "borderColor": T.Border, "radius": RadiusMd}, style)
	p["children"] = []Child{
		Row(Props{"align": "center", "justify": "between", "children": []Child{
			Button(sub("-previous", Props{"variant": "ghost", "size": "sm", "disabled": disabled, "onClick": stepMonth(-1), "style": navStyle, "children": "‹"})),
			Text(sub("-label", Props{"size": 14, "weight": 600, "children": title})),
			Button(sub("-next", Props{"variant": "ghost", "size": "sm", "disabled": disabled, "onClick": stepMonth(1), "style": navStyle, "children": "›"})),
		}}),
		Column(sub("-grid", grid)),
	}
	return Column(p)
}

// DatePicker props: open, month, value, placeholder ("Pick a date"), min, max, weekStartsOn,
// disabled, isDateDisabled, formatValue(func(string) string), onOpenChange(bool),
// onValueChange(string), onMonthChange(string), id, style.
func DatePicker(p Props) *VNode {
	p = copyProps(p)
	open := truthy(p["open"])
	month, value, minDate, maxDate := str(p, "month"), str(p, "value"), str(p, "min"), str(p, "max")
	placeholder := orString(p["placeholder"], "Pick a date")
	weekStartsOn := intProp(p, "weekStartsOn", 0, "Calendar weekStartsOn must be between 0 and 6")
	disabled := p["disabled"]
	isDateDisabled := p["isDateDisabled"]
	formatValue, _ := p["formatValue"].(func(string) string)
	if formatValue == nil {
		formatValue = func(v string) string {
			d := parseCalendarDate(v, "DatePicker value")
			return calendarMonths[d.month-1] + " " + strconv.Itoa(d.day) + ", " + strconv.Itoa(d.year)
		}
	}
	onOpenChange, _ := p["onOpenChange"].(func(bool))
	onValueChange, _ := p["onValueChange"].(func(string))
	onMonthChange := p["onMonthChange"]
	id, style := str(p, "id"), styleOf(p)
	without(p, "open", "month", "value", "placeholder", "min", "max", "weekStartsOn", "disabled", "isDateDisabled", "formatValue",
		"onOpenChange", "onValueChange", "onMonthChange", "style")
	if id == "" {
		delete(p, "id")
	}
	validateCalendarInputs(month, value, minDate, maxDate, weekStartsOn)
	setOpen := func(next bool) {
		if onOpenChange != nil {
			onOpenChange(next)
		}
	}
	label := placeholder
	if value != "" {
		label = formatValue(value)
	}
	trigger := Props{"variant": "outline", "disabled": disabled, "onClick": func() { setOpen(!open) }, "style": S{"width": "100%", "justify": "start"}, "children": label}
	if id != "" {
		trigger["id"] = id + "-trigger"
	}
	var calendar Child
	if open && !truthy(disabled) {
		cp := Props{"portal": true, "dismissOnOutside": true, "onOutsideClick": func() { setOpen(false) }, "month": month, "weekStartsOn": weekStartsOn,
			"isDateDisabled": isDateDisabled, "onMonthChange": onMonthChange,
			"onValueChange": func(date string) {
				if onValueChange != nil {
					onValueChange(date)
				}
				setOpen(false)
			},
			"style": S{"position": "absolute", "top": 42, "insetInlineStart": 0, "zIndex": 100, "pointerEvents": "block"}}
		for k, v := range map[string]string{"value": value, "min": minDate, "max": maxDate} {
			if v != "" {
				cp[k] = v
			}
		}
		if id != "" {
			cp["id"] = id + "-calendar"
		}
		calendar = Calendar(cp)
	}
	p["style"] = merge(S{"position": "relative", "width": 270}, style)
	p["children"] = []Child{Button(trigger), calendar}
	return View(p)
}

// Collapsible props: open, trigger, label ("Toggle section"), disabled, onOpenChange(bool), id,
// style, children (shown while open).
func Collapsible(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	open, trigger := truthy(p["open"]), p["trigger"]
	label := orString(p["label"], "Toggle section")
	disabled := p["disabled"]
	onOpenChange, _ := p["onOpenChange"].(func(bool))
	id, children := str(p, "id"), p["children"]
	without(p, "open", "trigger", "label", "disabled", "onOpenChange", "children")
	if id == "" {
		delete(p, "id")
	}
	tp := Props{"disabled": disabled, "control": S{"role": "button", "label": label, "expanded": open},
		"onClick": func() {
			if onOpenChange != nil {
				onOpenChange(!open)
			}
		},
		"style": S{"background": transparent}, "children": trigger}
	var content Child
	if id != "" {
		tp["id"] = id + "-trigger"
	}
	if open {
		cp := Props{"children": children}
		if id != "" {
			cp["id"] = id + "-content"
		}
		content = Column(cp)
	}
	p["children"] = []Child{Pressable(tp), content}
	return Column(p)
}

func asCell(value Child) Child {
	switch value.(type) {
	case nil, bool:
		text := ""
		if value != nil {
			text = fmt.Sprint(value)
		}
		return Text(Props{"children": text})
	}
	if _, ok := jsString(value); ok {
		return Text(Props{"size": 13, "children": value})
	}
	return value
}

// TableColumn is a Table column: Header shows on top; a cell shows Render(row, index), else
// Accessor(row, index), else Field (a map key or struct field of the row).
type TableColumn struct {
	Key      string
	Header   Child
	Field    string
	Accessor func(row any, index int) Child
	Render   func(row any, index int) Child
	Width    any
	Align    string
}

func tableValue(column TableColumn, row any, index int) Child {
	if column.Render != nil {
		return column.Render(row, index)
	}
	if column.Accessor != nil {
		return column.Accessor(row, index)
	}
	if column.Field == "" {
		return ""
	}
	rv := reflect.ValueOf(row)
	for rv.Kind() == reflect.Pointer || rv.Kind() == reflect.Interface {
		rv = rv.Elem()
	}
	var v reflect.Value
	switch rv.Kind() {
	case reflect.Map:
		v = rv.MapIndex(reflect.ValueOf(column.Field))
	case reflect.Struct:
		v = rv.FieldByName(column.Field)
	}
	if !v.IsValid() || !v.CanInterface() {
		return ""
	}
	value := v.Interface()
	switch value.(type) {
	case nil:
		return ""
	case string, bool:
		return value
	}
	if _, ok := num(value); ok {
		return value
	}
	return fmt.Sprint(value)
}

// Table props: columns ([]TableColumn), data (a slice of rows), rowKey(func(row any, index int)
// any), empty ("No results."), onRowClick(func(row any, index int)), id, style.
func Table(p Props) *VNode {
	p = copyProps(p)
	columns, _ := p["columns"].([]TableColumn)
	keys := make([]string, len(columns))
	for i, column := range columns {
		keys[i] = column.Key
	}
	if len(columns) > 0 {
		seen := map[string]bool{}
		for _, k := range keys {
			if seen[k] {
				panic("tarve: Table column keys must be unique")
			}
			seen[k] = true
		}
	}
	var rows []any
	if data := reflect.ValueOf(p["data"]); data.Kind() == reflect.Slice {
		for i := range data.Len() {
			rows = append(rows, data.Index(i).Interface())
		}
	}
	rowKey, _ := p["rowKey"].(func(row any, index int) any)
	empty, hasEmpty := p["empty"]
	if !hasEmpty {
		empty = "No results."
	}
	onRowClick, _ := p["onRowClick"].(func(row any, index int))
	id, style := str(p, "id"), styleOf(p)
	without(p, "columns", "data", "rowKey", "empty", "onRowClick", "style")
	if id == "" {
		delete(p, "id")
	}
	cellStyle := func(column TableColumn, vertical float64) S {
		s := S{"width": column.Width, "padding": S{"left": 12, "right": 12, "top": vertical, "bottom": vertical}, "align": orString(column.Align, "start"), "justify": "center"}
		if column.Width == nil {
			s["flex"] = 1
		}
		return s
	}
	headers := make([]Child, len(columns))
	for i, column := range columns {
		header := column.Header
		if _, ok := jsString(header); ok {
			header = Text(Props{"size": 12, "weight": 600, "color": T.MutedForeground, "children": header})
		}
		headers[i] = View(Props{"key": column.Key, "style": cellStyle(column, 8), "children": header})
	}
	hp := Props{"style": S{"minHeight": 40, "borderWidth": S{"bottom": 1}, "borderColor": T.Border}, "children": headers}
	if id != "" {
		hp["id"] = id + "-header"
	}
	var body Child
	if len(rows) > 0 {
		list := make([]Child, len(rows))
		for index, row := range rows {
			var key any = index
			if rowKey != nil {
				key = rowKey(row, index)
			}
			cells := make([]Child, len(columns))
			for i, column := range columns {
				cells[i] = View(Props{"key": column.Key, "style": cellStyle(column, 10), "children": asCell(tableValue(column, row, index))})
			}
			var border any = 0
			if index < len(rows)-1 {
				border = S{"bottom": 1}
			}
			rp := Props{"key": key, "children": cells}
			if id != "" {
				ks, _ := jsString(key)
				rp["id"] = id + "-row-" + ks
			}
			if onRowClick != nil {
				row, index := row, index
				rp["control"] = S{"role": "button", "label": "Row " + strconv.Itoa(index+1)}
				rp["onClick"] = func() { onRowClick(row, index) }
				rp["style"] = S{"direction": "row", "minHeight": 42, "radius": 0, "borderWidth": border, "borderColor": T.Border,
					"background": transparent, "hover": S{"background": T.Muted}}
				list[index] = Pressable(rp)
			} else {
				rp["style"] = S{"minHeight": 42, "borderWidth": border, "borderColor": T.Border}
				list[index] = Row(rp)
			}
		}
		body = list
	} else {
		ep := Props{"style": S{"minHeight": 72, "padding": 16, "align": "center", "justify": "center"}, "children": asCell(empty)}
		if id != "" {
			ep["id"] = id + "-empty"
		}
		body = View(ep)
	}
	p["style"] = merge(S{"width": "100%", "borderWidth": 1, "borderColor": T.Border, "radius": RadiusMd}, style)
	p["children"] = []Child{Row(hp), body}
	return Column(p)
}

// DataTable is Table (props alike).
func DataTable(p Props) *VNode { return Table(p) }
