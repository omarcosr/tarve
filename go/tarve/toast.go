package tarve

import (
	"strconv"
	"sync"
	"time"
)

// ToastAction is a toast's one button; pressing it also dismisses a ShowToast toast.
type ToastAction struct {
	Label   string
	OnClick func()
}

// ToastItem is one toast of a Toaster. Variant is "default", "success" or "destructive".
type ToastItem struct {
	ID, Title, Description, Variant string
	Action                          *ToastAction
}

// Toast props: id, title, description, variant ("default", "success", "destructive"), action
// (*ToastAction), onDismiss (func(id string)), style, and the base props.
func Toast(p Props) *VNode {
	p = copyProps(p)
	id, title, description := str(p, "id"), p["title"], str(p, "description")
	variant := orString(p["variant"], "default")
	action, _ := p["action"].(*ToastAction)
	onDismiss, _ := p["onDismiss"].(func(string))
	style := styleOf(p)
	without(p, "title", "description", "variant", "action", "onDismiss", "style")
	accent := map[string]string{"default": T.Border, "success": T.Success, "destructive": T.Destructive}[variant]
	var desc, button, dismiss Child
	if description != "" {
		desc = Text(Props{"size": 13, "color": T.MutedForeground, "children": description})
	}
	if action != nil {
		button = Button(Props{"variant": "outline", "size": "sm", "onClick": action.OnClick, "children": action.Label})
	}
	if onDismiss != nil {
		dismiss = Pressable(Props{"id": id + "-dismiss", "control": S{"role": "button", "label": "Dismiss notification"},
			"onClick": func() { onDismiss(id) },
			"style": S{"width": 28, "height": 28, "radius": RadiusSm, "align": "center", "justify": "center", "background": "#00000000",
				"hover": S{"background": T.Muted}},
			"children": Icon(Props{"name": "x", "size": 14, "color": T.MutedForeground})})
	}
	p["id"], p["gap"] = id, 12
	p["style"] = merge(S{"width": 360, "minHeight": 72, "padding": 14, "align": "start", "background": T.Card, "borderWidth": 1,
		"borderColor": accent, "radius": RadiusMd}, style)
	p["children"] = []Child{
		Column(Props{"gap": 3, "flex": 1, "children": []Child{Text(Props{"weight": 600, "children": title}), desc}}),
		button, dismiss,
	}
	return Row(p)
}

// Toaster is a render-driven toaster: the caller owns the toast list and removes items in
// onDismiss. Props: toasts ([]ToastItem), position ("top-left", "top-right", "bottom-left",
// "bottom-right" by default), onDismiss (func(id string)), style, id, and the base props.
func Toaster(p Props) *VNode {
	p = copyProps(p)
	toasts, _ := p["toasts"].([]ToastItem)
	position := orString(p["position"], "bottom-right")
	onDismiss := p["onDismiss"]
	style := styleOf(p)
	without(p, "toasts", "position", "onDismiss", "style")
	if p["id"] == "" {
		delete(p, "id")
	}
	place := S{"position": "absolute", "zIndex": 1000}
	if len(position) >= 3 && position[:3] == "top" {
		place["top"] = 16
	} else {
		place["bottom"] = 16
	}
	if len(position) >= 4 && position[len(position)-4:] == "left" {
		place["left"] = 16
	} else {
		place["right"] = 16
	}
	children := make([]Child, len(toasts))
	for i, t := range toasts {
		tp := Props{"key": t.ID, "id": t.ID, "title": t.Title, "onDismiss": onDismiss}
		if t.Description != "" {
			tp["description"] = t.Description
		}
		if t.Variant != "" {
			tp["variant"] = t.Variant
		}
		if t.Action != nil {
			tp["action"] = t.Action
		}
		children[i] = Toast(tp)
	}
	p["portal"], p["gap"] = true, 8
	p["style"] = merge(place, style)
	p["children"] = children
	return Column(p)
}

// ToastOptions is ShowToast's options. Tone is "ok" (success accent), "error" (destructive
// accent) or "default". Duration is how long it stays on screen (nil: 4 s, 6 s for "error");
// Persistent keeps it until it is dismissed. Action is one button; pressing it also dismisses the
// toast. ID replaces the toast with this id if it is still shown (a progress message updated in place).
type ToastOptions struct {
	Description string
	Tone        string
	Duration    *time.Duration
	Persistent  bool
	Action      *ToastAction
	ID          string
}

// ToastHandle is a toast ShowToast shows; Dismiss removes it early.
type ToastHandle struct{ ID string }

// Dismiss removes the toast (DismissToast).
func (h ToastHandle) Dismiss() { DismissToast(h.ID) }

// toastQueue is ShowToast's toasts: every open app (not the windows it opened) draws them through
// a Toaster appended to its Window.
var toastQueue = struct {
	sync.Mutex
	shown     []ToastItem
	position  string
	next      int
	timers    map[string]*time.Timer
	listeners listenerList[func()]
}{position: "bottom-right", next: 1, timers: map[string]*time.Timer{}}

var toastTones = map[string]string{"default": "default", "ok": "success", "error": "destructive"}

// ShowToast shows title in the corner of every open app's window, a message that dismisses itself
// without the app owning a toast list (toast() in TypeScript). Safe from any goroutine.
func ShowToast(title string, options ...ToastOptions) ToastHandle {
	var o ToastOptions
	if len(options) > 0 {
		o = options[0]
	}
	tone := o.Tone
	if tone == "" {
		tone = "default"
	}
	variant, ok := toastTones[tone]
	if !ok {
		panic("tarve: unknown toast tone: " + tone)
	}
	duration := 4 * time.Second
	if tone == "error" {
		duration = 6 * time.Second
	}
	if o.Duration != nil {
		duration = *o.Duration
		if duration < 0 {
			panic("tarve: toast duration must be a non-negative duration")
		}
	}
	q := &toastQueue
	q.Lock()
	id := o.ID
	if id == "" {
		id = "toast-" + strconv.Itoa(q.next)
		q.next++
	}
	item := ToastItem{ID: id, Title: title, Description: o.Description, Variant: variant}
	if o.Action != nil {
		action := *o.Action
		item.Action = &ToastAction{Label: action.Label, OnClick: func() {
			DismissToast(id)
			if action.OnClick != nil {
				action.OnClick()
			}
		}}
	}
	shown := make([]ToastItem, 0, len(q.shown)+1)
	replaced := false
	for _, existing := range q.shown {
		if existing.ID == id {
			existing, replaced = item, true
		}
		shown = append(shown, existing)
	}
	if !replaced {
		shown = append(shown, item)
	}
	q.shown = shown
	if t := q.timers[id]; t != nil {
		t.Stop()
		delete(q.timers, id)
	}
	if !o.Persistent {
		q.timers[id] = time.AfterFunc(duration, func() { DismissToast(id) })
	}
	q.Unlock()
	toastsChanged()
	return ToastHandle{ID: id}
}

// DismissToast removes a toast ShowToast shows; unknown ids are ignored. Safe from any goroutine.
func DismissToast(id string) {
	q := &toastQueue
	q.Lock()
	if t := q.timers[id]; t != nil {
		t.Stop()
		delete(q.timers, id)
	}
	next := make([]ToastItem, 0, len(q.shown))
	for _, item := range q.shown {
		if item.ID != id {
			next = append(next, item)
		}
	}
	changed := len(next) != len(q.shown)
	if changed {
		q.shown = next
	}
	q.Unlock()
	if changed {
		toastsChanged()
	}
}

// SetToastPosition is the corner ShowToast's toasts stack in ("bottom-right" by default).
func SetToastPosition(position string) {
	q := &toastQueue
	q.Lock()
	changed := position != q.position
	q.position = position
	showing := len(q.shown) > 0
	q.Unlock()
	if changed && showing {
		toastsChanged()
	}
}

// ActiveToasts are the toasts ShowToast shows now, oldest first.
func ActiveToasts() []ToastItem {
	q := &toastQueue
	q.Lock()
	defer q.Unlock()
	return append([]ToastItem(nil), q.shown...)
}

func onToastsChange(listener func()) func() {
	q := &toastQueue
	q.Lock()
	defer q.Unlock()
	remove := q.listeners.add(listener)
	return func() {
		q.Lock()
		defer q.Unlock()
		remove()
	}
}

func toastsChanged() {
	q := &toastQueue
	q.Lock()
	listeners := q.listeners.snapshot()
	q.Unlock()
	for _, l := range listeners {
		l()
	}
}

// ToasterID is the id of the Toaster ShowToast's toasts are drawn in.
const ToasterID = "tarve-toaster"

// shownToasts are ShowToast's toasts and where they show, for the Toaster over the first window.
func shownToasts() ([]ToastItem, string) {
	q := &toastQueue
	q.Lock()
	defer q.Unlock()
	return append([]ToastItem(nil), q.shown...), q.position
}
