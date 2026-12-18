package tarve

import (
	"math"
	"strconv"
	"strings"
)

// Composite controls of @tarve/core (advanced-controls.ts).

// CarouselItem is one slide of a Carousel; Label names its indicator ("Slide n" by default).
type CarouselItem struct {
	Value   string
	Content Child
	Label   string
}

func idProps(id, suffix string, p Props) Props {
	if id != "" {
		p["id"] = id + suffix
	}
	return p
}

// Carousel props: items ([]CarouselItem), index, loop, showIndicators (true), previousLabel
// ("Previous slide"), nextLabel ("Next slide"), onIndexChange(int), id, style.
func Carousel(p Props) *VNode {
	p = copyProps(p)
	items, _ := p["items"].([]CarouselItem)
	if len(items) == 0 {
		panic("tarve: Carousel requires at least one item")
	}
	index := int(numOr(p, "index", math.NaN()))
	if f := numOr(p, "index", math.NaN()); f != math.Trunc(f) || index < 0 || index >= len(items) {
		panic("tarve: Carousel index must reference an item")
	}
	values := make([]string, len(items))
	for i, item := range items {
		values[i] = item.Value
	}
	assertUniqueValues("Carousel item", values)
	loop := p["loop"] == true
	showIndicators := boolProp(p, "showIndicators", true)
	previousLabel, nextLabel := orString(p["previousLabel"], "Previous slide"), orString(p["nextLabel"], "Next slide")
	onIndexChange, _ := p["onIndexChange"].(func(int))
	id := str(p, "id")
	without(p, "items", "index", "loop", "showIndicators", "previousLabel", "nextLabel", "onIndexChange")
	if id == "" {
		delete(p, "id")
	}
	change := func(next int) {
		if onIndexChange != nil {
			onIndexChange(next)
		}
	}
	step := func(amount int) func() {
		return func() {
			next := index + amount
			if loop {
				change((next + len(items)) % len(items))
			} else {
				change(max(0, min(next, len(items)-1)))
			}
		}
	}
	var indicators Child
	if showIndicators {
		dots := make([]Child, len(items))
		for i, item := range items {
			label := item.Label
			if label == "" {
				label = "Slide " + strconv.Itoa(i+1)
			}
			background := T.Border
			if i == index {
				background = T.Primary
			}
			dots[i] = Pressable(idProps(id, "-indicator-"+item.Value, Props{"key": item.Value,
				"control": S{"role": "radio", "label": label, "checked": i == index}, "onClick": func() { change(i) },
				"style": S{"width": 8, "height": 8, "radius": 4, "padding": 0, "background": background}}))
		}
		indicators = Row(idProps(id, "-indicators", Props{"gap": 6, "control": S{"role": "radiogroup", "orientation": "horizontal"}, "children": dots}))
	}
	p["gap"] = 10
	p["children"] = []Child{
		View(idProps(id, "-viewport", Props{"style": S{"width": "100%", "position": "relative"}, "children": items[index].Content})),
		Row(Props{"align": "center", "justify": "between", "children": []Child{
			Button(idProps(id, "-previous", Props{"variant": "outline", "size": "sm", "disabled": !loop && index == 0, "onClick": step(-1), "children": previousLabel})),
			indicators,
			Button(idProps(id, "-next", Props{"variant": "outline", "size": "sm", "disabled": !loop && index == len(items)-1, "onClick": step(1), "children": nextLabel})),
		}}),
	}
	return Column(p)
}

// ChartDatum is one bar of a Chart; Color defaults to the theme's primary.
type ChartDatum struct {
	Label string
	Value float64
	Color string
}

// Chart props: data ([]ChartDatum), max (the largest value, at least 1), height (180), barWidth
// (36), showValues (true), showLabels (true), id, style.
func Chart(p Props) *VNode {
	p = copyProps(p)
	data, _ := p["data"].([]ChartDatum)
	for _, d := range data {
		if !finite(d.Value) || d.Value < 0 {
			panic("tarve: Chart values must be finite and non-negative")
		}
	}
	height, barWidth := numOr(p, "height", 180), numOr(p, "barWidth", 36)
	if !finite(height) || height <= 0 {
		panic("tarve: Chart height must be greater than zero")
	}
	if !finite(barWidth) || barWidth <= 0 {
		panic("tarve: Chart barWidth must be greater than zero")
	}
	ceiling := 1.0
	for _, d := range data {
		ceiling = math.Max(ceiling, d.Value)
	}
	if m, ok := num(p["max"]); ok {
		ceiling = m
	}
	if !finite(ceiling) || ceiling <= 0 {
		panic("tarve: Chart max must be greater than zero")
	}
	showValues, showLabels := boolProp(p, "showValues", true), boolProp(p, "showLabels", true)
	id, style := str(p, "id"), styleOf(p)
	without(p, "data", "max", "height", "barWidth", "showValues", "showLabels", "style")
	if id == "" {
		delete(p, "id")
	}
	bars := make([]Child, len(data))
	for index, d := range data {
		ratio := math.Max(0, math.Min(d.Value/ceiling, 1))
		var value, label Child
		if showValues {
			value = Text(Props{"size": 11, "color": T.MutedForeground, "children": d.Value})
		}
		if showLabels {
			label = Text(Props{"size": 11, "color": T.MutedForeground, "style": S{"textAlign": "center"}, "children": d.Label})
		}
		color := d.Color
		if color == "" {
			color = T.Primary
		}
		minHeight := 0
		if d.Value > 0 {
			minHeight = 2
		}
		i := strconv.Itoa(index)
		bars[index] = Column(idProps(id, "-item-"+i, Props{"key": d.Label + "-" + i, "gap": 4, "align": "center",
			"style": S{"width": barWidth, "height": "100%", "shrink": 0},
			"children": []Child{value,
				View(idProps(id, "-plot-"+i, Props{"flex": 1, "style": S{"width": "100%", "minHeight": 0, "justify": "end"},
					"children": View(idProps(id, "-bar-"+i, Props{"control": S{"role": "progress", "label": d.Label, "value": d.Value, "min": 0, "max": ceiling},
						"style": S{"width": "100%", "height": formatNumber(ratio*100) + "%", "minHeight": minHeight, "radius": RadiusSm, "background": color}}))})),
				label}}))
	}
	p["gap"], p["align"] = 10, "end"
	p["style"] = merge(S{"width": "100%", "height": height, "borderWidth": S{"bottom": 1}, "borderColor": T.Border}, style)
	p["children"] = bars
	return Row(p)
}

// NavigationMenuLink is a link inside a NavigationMenu item.
type NavigationMenuLink struct {
	Value, Label, Description string
	Disabled                  bool
}

// NavigationMenuItem is a top-level NavigationMenu item: a link itself, or one that opens Links.
type NavigationMenuItem struct {
	Value, Label string
	Disabled     bool
	Links        []NavigationMenuLink
}

// NavigationMenu props: items ([]NavigationMenuItem), value (the current link or item), openValue
// (the open item), onValueChange(string), onOpenValueChange(func(*string)), id, style.
func NavigationMenu(p Props) *VNode { return jsx(navigationMenuType, p) }

// NavigationMenu renders where the compiler reaches it, so it has its own direction.
var navigationMenuType = &controlType{render: navigationMenu}

func navigationMenu(p Props, at place) Child {
	p = copyProps(p)
	items, _ := p["items"].([]NavigationMenuItem)
	value, hasValue := p["value"].(string)
	openValue, hasOpen := p["openValue"].(string)
	onValueChange, _ := p["onValueChange"].(func(string))
	onOpenValueChange, _ := p["onOpenValueChange"].(func(*string))
	values := make([]string, len(items))
	var selectable []string
	for i, item := range items {
		values[i] = item.Value
		if len(item.Links) == 0 {
			selectable = append(selectable, item.Value)
		}
		for _, link := range item.Links {
			selectable = append(selectable, link.Value)
		}
	}
	assertUniqueValues("NavigationMenu item", values)
	seen := map[string]bool{}
	for _, v := range selectable {
		if seen[v] {
			panic("tarve: NavigationMenu selectable values must be unique")
		}
		seen[v] = true
	}
	if hasValue && !seen[value] {
		panic("tarve: NavigationMenu value must reference a selectable item")
	}
	if hasOpen {
		found := false
		for _, item := range items {
			found = found || (item.Value == openValue && len(item.Links) > 0)
		}
		if !found {
			panic("tarve: NavigationMenu openValue must reference an item with links")
		}
	}
	id, style := str(p, "id"), styleOf(p)
	without(p, "items", "value", "openValue", "onValueChange", "onOpenValueChange", "style")
	if id == "" {
		delete(p, "id")
	}
	setValue := func(v string) {
		if onValueChange != nil {
			onValueChange(v)
		}
	}
	setOpen := func(v *string) {
		if onOpenValueChange != nil {
			onOpenValueChange(v)
		}
	}
	// Content opens under its trigger's inline start: its right edge right to left.
	start := "left"
	if at.direction(style["textDirection"]) == "rtl" {
		start = "right"
	}
	children := make([]Child, len(items))
	for i, item := range items {
		open := hasOpen && openValue == item.Value
		direct := len(item.Links) == 0
		current := hasValue && value == item.Value
		if !direct {
			current = false
			for _, link := range item.Links {
				current = current || (hasValue && link.Value == value)
			}
		}
		control := S{"role": "menuitem", "label": item.Label, "expanded": open}
		onClick := func() {
			if open {
				setOpen(nil)
			} else {
				v := item.Value
				setOpen(&v)
			}
		}
		if direct {
			control = S{"role": "menuitem", "label": item.Label, "checked": hasValue && value == item.Value}
			onClick = func() {
				setValue(item.Value)
				setOpen(nil)
			}
		}
		right, background := 8, transparent
		if direct {
			right = 12
		}
		if open || current {
			background = T.Muted
		}
		color := T.Foreground
		if item.Disabled {
			color = T.DisabledForeground
		}
		var chevron Child
		if !direct {
			name := "chevron-down"
			if open {
				name = "chevron-up"
			}
			chevron = Icon(Props{"name": name, "size": 14, "color": T.MutedForeground})
		}
		var content Child
		if open && !direct {
			links := make([]Child, len(item.Links))
			for j, link := range item.Links {
				var desc Child
				if link.Description != "" {
					desc = Text(Props{"size": 12, "color": T.MutedForeground, "children": link.Description})
				}
				linkBackground := transparent
				if hasValue && value == link.Value {
					linkBackground = T.Muted
				}
				links[j] = Pressable(idProps(id, "-link-"+link.Value, Props{"key": link.Value, "disabled": trueOrNil(link.Disabled),
					"control": S{"role": "menuitem", "label": link.Label, "checked": hasValue && value == link.Value},
					"onClick": func() {
						setValue(link.Value)
						setOpen(nil)
					},
					"style":    S{"minHeight": 40, "padding": 8, "radius": RadiusSm, "hover": S{"background": T.Muted}, "background": linkBackground},
					"children": Column(Props{"gap": 2, "children": []Child{Text(Props{"weight": 500, "children": link.Label}), desc}})}))
			}
			content = Column(idProps(id, "-content-"+item.Value, Props{"portal": true, "dismissOnOutside": true,
				"onOutsideClick": func() { setOpen(nil) }, "onEscape": func() { setOpen(nil) }, "gap": 2,
				"style": S{"position": "absolute", "top": "100%", start: 0, "margin": S{"top": 6}, "minWidth": 240, "padding": 6, "background": T.Card,
					"borderWidth": 1, "borderColor": T.Border, "radius": RadiusMd, "zIndex": 1000, "pointerEvents": "block",
					"positionTryFallbacks": "flip-block, flip-inline, flip-block flip-inline"},
				"children": links}))
		}
		children[i] = Column(Props{"key": item.Value, "style": S{"position": "relative"}, "children": []Child{
			Pressable(idProps(id, "-trigger-"+item.Value, Props{"disabled": trueOrNil(item.Disabled), "control": control, "onClick": onClick,
				"style": S{"minHeight": 36, "padding": S{"left": 12, "right": right}, "direction": "row", "gap": 4, "align": "center",
					"justify": "center", "radius": RadiusSm, "background": background, "hover": S{"background": T.Muted}},
				"children": []Child{Text(Props{"weight": 500, "color": color, "children": item.Label}), chevron}})),
			content}})
	}
	p["control"], p["gap"] = S{"role": "navigation", "orientation": "horizontal"}, 4
	p["style"] = merge(S{"position": "relative"}, style)
	p["children"] = children
	return Row(p)
}

// Resizable props: orientation ("horizontal"), size (the first panel's percent), min (10), max
// (90), step (1), first, second, label ("Resize panels"), disabled, onSizeChange(float64), id, style.
func Resizable(p Props) *VNode {
	p = copyProps(p)
	orientation := orString(p["orientation"], "horizontal")
	size, lo, hi, step := numOr(p, "size", math.NaN()), numOr(p, "min", 10), numOr(p, "max", 90), numOr(p, "step", 1)
	if !finite(size, lo, hi, step) || lo < 0 || hi > 100 || lo >= hi || step <= 0 {
		panic("tarve: Resizable requires finite size/min/max/step, 0 <= min < max <= 100 and step > 0")
	}
	first, second := p["first"], p["second"]
	label := orString(p["label"], "Resize panels")
	disabled, onSizeChange := p["disabled"], p["onSizeChange"]
	id, style := str(p, "id"), styleOf(p)
	without(p, "orientation", "size", "min", "max", "step", "first", "second", "label", "disabled", "onSizeChange", "style")
	if id == "" {
		delete(p, "id")
	}
	clamped := math.Max(lo, math.Min(size, hi))
	horizontal := orientation == "horizontal"
	panel := func(amount float64) S {
		if horizontal {
			return S{"flex": amount, "minWidth": 0, "height": "100%"}
		}
		return S{"flex": amount, "minHeight": 0, "width": "100%"}
	}
	handle := S{"width": "100%", "height": 10, "shrink": 0, "background": T.Border, "hover": S{"background": T.MutedForeground}, "active": S{"background": T.Primary}}
	if horizontal {
		handle = S{"width": 10, "height": "100%", "shrink": 0, "background": T.Border, "hover": S{"background": T.MutedForeground}, "active": S{"background": T.Primary}}
	}
	p["gap"] = 0
	p["style"] = merge(S{"width": "100%"}, style)
	p["children"] = []Child{
		View(idProps(id, "-first", Props{"style": panel(clamped), "children": first})),
		jsx("splitter", idProps(id, "-handle", Props{"disabled": disabled, "onValueChange": onSizeChange,
			"control": S{"role": "slider", "label": label, "orientation": orientation, "value": clamped, "min": lo, "max": hi, "step": step}, "style": handle})),
		View(idProps(id, "-second", Props{"style": panel(100 - clamped), "children": second})),
	}
	if horizontal {
		return Row(p)
	}
	return Column(p)
}

// SidebarItem is one item of a Sidebar: Icon is an icon name, Badge shows at its end.
type SidebarItem struct {
	Value, Label, Icon string
	Disabled           bool
	Badge              Child
}

// Sidebar props: items ([]SidebarItem), value, collapsed, width (248), collapsedWidth (64),
// header, footer, onValueChange(string), onCollapsedChange(bool), id, style.
func Sidebar(p Props) *VNode {
	p = copyProps(p)
	items, _ := p["items"].([]SidebarItem)
	values := make([]string, len(items))
	for i, item := range items {
		values[i] = item.Value
	}
	assertUniqueValues("Sidebar item", values)
	value := str(p, "value")
	collapsed := p["collapsed"] == true
	width, collapsedWidth := numOr(p, "width", 248), numOr(p, "collapsedWidth", 64)
	if !finite(width, collapsedWidth) || width <= 0 || collapsedWidth <= 0 {
		panic("tarve: Sidebar widths must be finite and greater than zero")
	}
	header, footer := p["header"], p["footer"]
	onValueChange, _ := p["onValueChange"].(func(string))
	onCollapsedChange, _ := p["onCollapsedChange"].(func(bool))
	id, style := str(p, "id"), styleOf(p)
	without(p, "items", "value", "collapsed", "width", "collapsedWidth", "header", "footer", "onValueChange", "onCollapsedChange", "style")
	if id == "" {
		delete(p, "id")
	}
	rows := make([]Child, len(items))
	for i, item := range items {
		foreground := T.Foreground
		if item.Disabled {
			foreground = T.DisabledForeground
		}
		var icon Child
		if item.Icon != "" {
			icon = Icon(idProps(id, "-icon-"+item.Value, Props{"name": item.Icon, "size": 16, "color": foreground}))
		}
		var leading Child
		if collapsed {
			leading = icon
			if icon == nil {
				initial := ""
				if r := []rune(item.Label); len(r) > 0 {
					initial = strings.ToUpper(string(r[0]))
				}
				leading = Text(Props{"weight": 500, "color": foreground, "children": initial})
			}
		} else {
			leading = Row(Props{"gap": 8, "children": []Child{icon, Text(Props{"weight": 500, "color": foreground, "children": item.Label})}})
		}
		var badge Child
		pad, justify := 10, "between"
		if collapsed {
			pad, justify = 6, "center"
		} else {
			badge = item.Badge
		}
		background := transparent
		if item.Value == value {
			background = T.Muted
		}
		rows[i] = Pressable(idProps(id, "-item-"+item.Value, Props{"key": item.Value, "disabled": trueOrNil(item.Disabled),
			"control": S{"role": "toggle", "label": item.Label, "checked": item.Value == value},
			"onClick": func() {
				if onValueChange != nil {
					onValueChange(item.Value)
				}
			},
			"style": S{"minHeight": 38, "padding": S{"left": pad, "right": pad}, "align": "center", "justify": justify, "direction": "row",
				"background": background, "hover": S{"background": T.Muted}},
			"children": []Child{leading, badge}}))
	}
	toggle := ">"
	if !collapsed {
		toggle = "<"
	}
	var head, foot Child
	if !collapsed {
		head, foot = header, footer
	}
	w := width
	if collapsed {
		w = collapsedWidth
	}
	p["gap"] = 8
	p["style"] = merge(S{"width": w, "height": "100%", "padding": 8, "background": T.Card, "borderWidth": S{"right": 1}, "borderColor": T.Border, "shrink": 0}, style)
	p["children"] = []Child{
		Row(Props{"justify": "between", "gap": 8, "children": []Child{head,
			Button(idProps(id, "-toggle", Props{"variant": "ghost", "size": "sm", "onClick": func() {
				if onCollapsedChange != nil {
					onCollapsedChange(!collapsed)
				}
			}, "children": toggle}))}}),
		Scroll(idProps(id, "-items", Props{"flex": 1, "style": S{"width": "100%"},
			"children": Column(Props{"gap": 2, "style": S{"width": "100%", "shrink": 0}, "children": rows})})),
		foot,
	}
	return Column(p)
}

// QuestionnaireQuestion is one question of a Questionnaire: Type "text", "single" or "multiple"
// (the last two with Options).
type QuestionnaireQuestion struct {
	ID, Title, Description, Type string
	Options                      []RadioOption
	Required                     bool
	Placeholder                  string
}

// Questionnaire props: questions ([]QuestionnaireQuestion), values (map[string]any: a string, or
// []string for "multiple"), current, previousLabel ("Previous"), nextLabel ("Next"), submitLabel
// ("Submit"), onCurrentChange(int), onValueChange(func(questionID string, value any)), onSubmit, id, style.
func Questionnaire(p Props) *VNode {
	p = copyProps(p)
	questions, _ := p["questions"].([]QuestionnaireQuestion)
	values, _ := p["values"].(map[string]any)
	if len(questions) == 0 {
		panic("tarve: Questionnaire requires at least one question")
	}
	current := int(numOr(p, "current", math.NaN()))
	if f := numOr(p, "current", math.NaN()); f != math.Trunc(f) || current < 0 || current >= len(questions) {
		panic("tarve: Questionnaire current must reference a question")
	}
	ids := make([]string, len(questions))
	for i, q := range questions {
		ids[i] = q.ID
	}
	seenIDs := map[string]bool{}
	for _, v := range ids {
		if seenIDs[v] {
			panic("tarve: Questionnaire question ids must be unique")
		}
		seenIDs[v] = true
	}
	hasOption := func(q QuestionnaireQuestion, v string) bool {
		for _, o := range q.Options {
			if o.Value == v {
				return true
			}
		}
		return false
	}
	for _, q := range questions {
		if (q.Type == "single" || q.Type == "multiple") && len(q.Options) == 0 {
			panic("tarve: Questionnaire question " + q.ID + " requires options")
		}
		seen := map[string]bool{}
		for _, o := range q.Options {
			if seen[o.Value] {
				panic("tarve: Questionnaire question " + q.ID + " option values must be unique")
			}
			seen[o.Value] = true
		}
		answer, ok := values[q.ID]
		if !ok || answer == nil {
			continue
		}
		switch q.Type {
		case "text":
			if _, ok := answer.(string); !ok {
				panic("tarve: Questionnaire answer " + q.ID + " must be a string")
			}
		case "single":
			s, ok := answer.(string)
			if !ok || (s != "" && !hasOption(q, s)) {
				panic("tarve: Questionnaire answer " + q.ID + " must reference an option")
			}
		default:
			list, ok := answer.([]string)
			chosen := map[string]bool{}
			for _, v := range list {
				ok = ok && !chosen[v] && hasOption(q, v)
				chosen[v] = true
			}
			if !ok {
				panic("tarve: Questionnaire answer " + q.ID + " must contain unique option values")
			}
		}
	}
	previousLabel, nextLabel, submitLabel := orString(p["previousLabel"], "Previous"), orString(p["nextLabel"], "Next"), orString(p["submitLabel"], "Submit")
	onCurrentChange, _ := p["onCurrentChange"].(func(int))
	onValueChange, _ := p["onValueChange"].(func(string, any))
	onSubmit, _ := p["onSubmit"].(func())
	id, style := str(p, "id"), styleOf(p)
	without(p, "questions", "values", "current", "previousLabel", "nextLabel", "submitLabel", "onCurrentChange", "onValueChange", "onSubmit", "style")
	if id == "" {
		delete(p, "id")
	}
	question := questions[current]
	answer := values[question.ID]
	text, isText := answer.(string)
	list, isList := answer.([]string)
	hasAnswer := false
	switch question.Type {
	case "text":
		hasAnswer = isText && strings.TrimSpace(text) != ""
	case "single":
		hasAnswer = isText && hasOption(question, text)
	default:
		hasAnswer = isList && len(list) > 0
	}
	canContinue := !question.Required || hasAnswer
	answerWith := func(v any) {
		if onValueChange != nil {
			onValueChange(question.ID, v)
		}
	}
	var control Child
	switch question.Type {
	case "text":
		ip := idProps(id, "-input-"+question.ID, Props{"value": text, "onChange": func(v string) { answerWith(v) }})
		if question.Placeholder != "" {
			ip["placeholder"] = question.Placeholder
		}
		control = E(Input, ip)
	case "single":
		control = E(RadioGroup, idProps(id, "-single-"+question.ID, Props{"value": text, "options": question.Options, "onValueChange": func(v string) { answerWith(v) }}))
	default:
		boxes := make([]Child, len(question.Options))
		for i, o := range question.Options {
			boxes[i] = E(Checkbox, idProps(id, "-multiple-"+question.ID+"-"+o.Value, Props{"key": o.Value, "checked": containsString(list, o.Value),
				"label": o.Label, "disabled": trueOrNil(o.Disabled), "onCheckedChange": func(checked bool) {
					if checked {
						answerWith(append(append([]string(nil), list...), o.Value))
						return
					}
					var next []string
					for _, v := range list {
						if v != o.Value {
							next = append(next, v)
						}
					}
					answerWith(next)
				}}))
		}
		control = Column(Props{"gap": 6, "children": boxes})
	}
	last := current == len(questions)-1
	finalLabel, finalSuffix := nextLabel, "-next"
	if last {
		finalLabel, finalSuffix = submitLabel, "-submit"
	}
	fp := idProps(id, "-field-"+question.ID, Props{"label": question.Title, "required": trueOrNil(question.Required), "children": control})
	if question.Description != "" {
		fp["description"] = question.Description
	}
	p["gap"] = 16
	p["style"] = merge(S{"width": "100%"}, style)
	p["children"] = []Child{
		Row(Props{"justify": "between", "children": []Child{
			Text(Props{"size": 12, "color": T.MutedForeground, "children": strconv.Itoa(current+1) + " / " + strconv.Itoa(len(questions))}),
			Text(Props{"size": 12, "color": T.MutedForeground, "children": formatNumber(math.Round(float64(current+1)/float64(len(questions))*100)) + "%"}),
		}}),
		Field(fp),
		Row(Props{"justify": "between", "children": []Child{
			Button(idProps(id, "-previous", Props{"variant": "outline", "disabled": current == 0, "onClick": func() {
				if onCurrentChange != nil {
					onCurrentChange(current - 1)
				}
			}, "children": previousLabel})),
			Button(idProps(id, finalSuffix, Props{"disabled": !canContinue, "onClick": func() {
				if last {
					if onSubmit != nil {
						onSubmit()
					}
				} else if onCurrentChange != nil {
					onCurrentChange(current + 1)
				}
			}, "children": finalLabel})),
		}}),
	}
	return Column(p)
}
