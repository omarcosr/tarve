package tarve

import (
	"strings"
)

// Chat controls of @tarve/core (chat-controls.ts).

// Attachment props: name, size, status ("ready", "uploading", "error"), progress (0–100), leading,
// removeLabel ("Remove"), onRemove, id, style.
func Attachment(p Props) *VNode {
	p = copyProps(p)
	name, size := p["name"], str(p, "size")
	status := orString(p["status"], "ready")
	progress := numOr(p, "progress", 0)
	if !finite(progress) || progress < 0 || progress > 100 {
		panic("tarve: Attachment progress must be between 0 and 100")
	}
	leading, removeLabel, onRemove := p["leading"], orString(p["removeLabel"], "Remove"), p["onRemove"]
	id, style := str(p, "id"), styleOf(p)
	without(p, "name", "size", "status", "progress", "leading", "removeLabel", "onRemove", "style")
	if id == "" {
		delete(p, "id")
	}
	statusColor, border := T.Foreground, T.Border
	switch status {
	case "error":
		statusColor, border = T.Destructive, T.Destructive
	case "uploading":
		statusColor = T.MutedForeground
	}
	var sizeText, remove, bar, failed Child
	if size != "" {
		sizeText = Text(Props{"size": 11, "color": T.MutedForeground, "children": size})
	}
	if onRemove != nil {
		remove = Button(idProps(id, "-remove", Props{"variant": "ghost", "size": "sm", "onClick": onRemove, "children": removeLabel}))
	}
	if status == "uploading" {
		label, _ := jsString(name)
		bar = Progress(idProps(id, "-progress", Props{"value": progress, "max": 100, "label": label + " upload progress"}))
	}
	if status == "error" {
		failed = Text(idProps(id, "-error", Props{"size": 11, "color": T.DestructiveText, "children": "Upload failed"}))
	}
	p["gap"] = 6
	p["style"] = merge(S{"minWidth": 180, "padding": 10, "background": T.Card, "borderWidth": 1, "borderColor": border, "radius": RadiusMd}, style)
	p["children"] = []Child{
		Row(Props{"gap": 8, "justify": "between", "children": []Child{leading,
			Column(Props{"gap": 2, "style": S{"shrink": 1, "minWidth": 0}, "children": []Child{Text(Props{"weight": 500, "color": statusColor, "children": name}), sizeText}}),
			remove}}),
		bar, failed,
	}
	return Column(p)
}

// bubbleText gives a bubble's text the bubble's foreground, unless it sets its own.
func bubbleText(children Child, foreground string) Child {
	if _, ok := jsString(children); ok {
		return Text(Props{"color": foreground, "children": children})
	}
	switch v := children.(type) {
	case []Child:
		out := make([]Child, len(v))
		for i, c := range v {
			out[i] = bubbleText(c, foreground)
		}
		return out
	case *VNode:
		if v == nil {
			return children
		}
		switch v.Type {
		case "text":
			if style := styleOf(v.Props); style["foreground"] == nil {
				p := copyProps(v.Props)
				p["style"] = merge(style, S{"foreground": foreground})
				return &VNode{Type: v.Type, Props: p, Key: v.Key, native: v.native, intrinsic: v.intrinsic}
			}
		case "view", "row", "column", "scroll":
			if v.Props["children"] != nil {
				p := copyProps(v.Props)
				p["children"] = bubbleText(v.Props["children"], foreground)
				return &VNode{Type: v.Type, Props: p, Key: v.Key, native: v.native, intrinsic: v.intrinsic}
			}
		}
	}
	return children
}

// Bubble props: side ("incoming", "outgoing"), variant ("default", "secondary", "destructive"),
// maxWidth ("80%"), style, children.
func Bubble(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	side, variant := orString(p["side"], "incoming"), orString(p["variant"], "default")
	maxWidth := p["maxWidth"]
	if maxWidth == nil {
		maxWidth = "80%"
	}
	if w, ok := num(maxWidth); ok && (!finite(w) || w <= 0) {
		panic("tarve: Bubble maxWidth must be greater than zero")
	}
	children, style := p["children"], styleOf(p)
	without(p, "side", "variant", "maxWidth", "children", "style")
	background, foreground := T.Muted, T.Foreground
	switch {
	case variant == "secondary":
		background, foreground = T.Secondary, T.SecondaryForeground
	case variant == "destructive":
		background, foreground = T.Destructive, T.DestructiveForeground
	case side == "outgoing":
		background, foreground = T.Primary, T.PrimaryForeground
	}
	p["style"] = merge(S{"maxWidth": maxWidth, "padding": S{"left": 12, "right": 12, "top": 8, "bottom": 8}, "radius": RadiusLg,
		"background": background, "foreground": foreground}, style)
	p["children"] = bubbleText(children, foreground)
	return View(p)
}

// Marker props: label, style, children (in place of the label): a line with a label in its middle.
func Marker(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	content := p["children"]
	if content == nil {
		content = p["label"]
	}
	style := styleOf(p)
	without(p, "label", "children", "style")
	if _, ok := jsString(content); ok {
		content = Text(Props{"size": 11, "color": T.MutedForeground, "children": content})
	}
	line := func() Child { return View(Props{"flex": 1, "style": S{"height": 1, "background": T.Border}}) }
	p["gap"], p["align"] = 10, "center"
	p["style"] = merge(S{"width": "100%"}, style)
	p["children"] = []Child{line(), content, line()}
	return Row(p)
}

// Message props: side ("incoming", "outgoing"), author, avatarSrc, avatarFallback, timestamp,
// actions, bubbleVariant ("default"), id, style, children.
func Message(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	side := orString(p["side"], "incoming")
	author, avatarSrc, avatarFallback, timestamp := str(p, "author"), str(p, "avatarSrc"), str(p, "avatarFallback"), str(p, "timestamp")
	actions, bubbleVariant := p["actions"], orString(p["bubbleVariant"], "default")
	id, children, style := str(p, "id"), p["children"], styleOf(p)
	without(p, "side", "author", "avatarSrc", "avatarFallback", "timestamp", "actions", "bubbleVariant", "children", "style")
	if id == "" {
		delete(p, "id")
	}
	var avatar Child
	if avatarSrc != "" || avatarFallback != "" || author != "" {
		fallback := avatarFallback
		if fallback == "" {
			r := []rune(author)
			fallback = strings.ToUpper(string(r[:min(2, len(r))]))
			if author == "" {
				fallback = "?"
			}
		}
		ap := idProps(id, "-avatar", Props{"fallback": fallback, "size": 32})
		if avatarSrc != "" {
			ap["src"] = avatarSrc
		}
		avatar = Avatar(ap)
	}
	justify := "start"
	if side == "outgoing" {
		justify = "end"
	}
	var meta, actionRow Child
	if author != "" || timestamp != "" {
		var who, when Child
		if author != "" {
			who = Text(Props{"size": 11, "weight": 600, "children": author})
		}
		if timestamp != "" {
			when = Text(Props{"size": 11, "color": T.MutedForeground, "children": timestamp})
		}
		meta = Row(Props{"gap": 6, "justify": justify, "children": []Child{who, when}})
	}
	if truthy(actions) {
		actionRow = Row(Props{"gap": 4, "justify": justify, "children": actions})
	}
	body := Column(Props{"gap": 4, "style": S{"maxWidth": "80%"}, "children": []Child{meta,
		Bubble(idProps(id, "-bubble", Props{"side": side, "variant": bubbleVariant, "maxWidth": "100%", "children": children})), actionRow}})
	p["gap"], p["align"], p["justify"] = 8, "start", justify
	p["style"] = merge(S{"width": "100%"}, style)
	if side == "outgoing" {
		p["children"] = []Child{body, avatar}
	} else {
		p["children"] = []Child{avatar, body}
	}
	return Row(p)
}

// MessageScroller props: height (360), gap (12), onScroll, style, children.
func MessageScroller(p Props, kids ...Child) *VNode {
	p = props(p, kids)
	height, gap := numOr(p, "height", 360), numOr(p, "gap", 12)
	if !finite(height) || height <= 0 {
		panic("tarve: MessageScroller height must be greater than zero")
	}
	if !finite(gap) || gap < 0 {
		panic("tarve: MessageScroller gap must be finite and non-negative")
	}
	style := styleOf(p)
	without(p, "height", "style")
	p["gap"] = gap
	p["style"] = merge(S{"width": "100%", "height": height, "padding": 12}, style)
	return Scroll(p)
}
