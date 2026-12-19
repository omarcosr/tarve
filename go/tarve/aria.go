package tarve

import (
	"fmt"
	"strconv"
	"strings"
)

type ariaKind uint8

const (
	ariaString ariaKind = iota
	ariaFlag
	ariaToken
	ariaNumber
	ariaIDs
)

type ariaAttribute struct {
	key  string
	kind ariaKind
}

// ariaAttributes are HTML's aria-* attributes: the "aria" key each sets and how its value reads,
// as the TypeScript reconciler reads them.
var ariaAttributes = map[string]ariaAttribute{
	"aria-label": {"label", ariaString}, "aria-description": {"description", ariaString}, "aria-roledescription": {"roleDescription", ariaString},
	"aria-keyshortcuts": {"keyShortcuts", ariaString}, "aria-placeholder": {"placeholder", ariaString}, "aria-valuetext": {"valueText", ariaString},
	"aria-live": {"live", ariaString}, "aria-relevant": {"relevant", ariaString}, "aria-orientation": {"orientation", ariaString}, "aria-sort": {"sort", ariaString},
	"aria-checked": {"checked", ariaToken}, "aria-pressed": {"pressed", ariaToken}, "aria-current": {"current", ariaToken}, "aria-invalid": {"invalid", ariaToken},
	"aria-haspopup": {"hasPopup", ariaToken},
	"aria-selected": {"selected", ariaFlag}, "aria-expanded": {"expanded", ariaFlag}, "aria-busy": {"busy", ariaFlag}, "aria-required": {"required", ariaFlag},
	"aria-readonly": {"readOnly", ariaFlag}, "aria-disabled": {"disabled", ariaFlag}, "aria-hidden": {"hidden", ariaFlag}, "aria-modal": {"modal", ariaFlag},
	"aria-multiselectable": {"multiselectable", ariaFlag}, "aria-multiline": {"multiline", ariaFlag}, "aria-atomic": {"atomic", ariaFlag},
	"aria-level": {"level", ariaNumber}, "aria-posinset": {"posInSet", ariaNumber}, "aria-setsize": {"setSize", ariaNumber}, "aria-rowindex": {"rowIndex", ariaNumber},
	"aria-colindex": {"colIndex", ariaNumber}, "aria-rowcount": {"rowCount", ariaNumber}, "aria-colcount": {"colCount", ariaNumber}, "aria-rowspan": {"rowSpan", ariaNumber},
	"aria-colspan": {"colSpan", ariaNumber}, "aria-valuenow": {"valueNow", ariaNumber}, "aria-valuemin": {"valueMin", ariaNumber}, "aria-valuemax": {"valueMax", ariaNumber},
	"aria-labelledby": {"labelledBy", ariaIDs}, "aria-describedby": {"describedBy", ariaIDs}, "aria-controls": {"controls", ariaIDs}, "aria-owns": {"owns", ariaIDs},
	"aria-flowto": {"flowTo", ariaIDs}, "aria-details": {"details", ariaIDs}, "aria-errormessage": {"errorMessage", ariaString}, "aria-activedescendant": {"activeDescendant", ariaString},
	"ariaLabel": {"label", ariaString},
}

func ariaText(v any) string {
	if s, ok := v.(string); ok {
		return s
	}
	return fmt.Sprint(v)
}

func ariaValue(v any, kind ariaKind) any {
	switch kind {
	case ariaFlag:
		return v == true || v == "true"
	case ariaToken:
		switch v {
		case true, "true":
			return true
		case false, "false":
			return false
		}
		return ariaText(v)
	case ariaNumber:
		if n, ok := num(v); ok {
			return n
		}
		s := strings.TrimSpace(ariaText(v))
		if s == "" {
			return 0.0
		}
		// Not a number: null, as JSON writes TypeScript's NaN.
		if n, err := strconv.ParseFloat(s, 64); err == nil {
			return n
		}
		return nil
	case ariaIDs:
		switch ids := v.(type) {
		case []string:
			return ids
		case []any:
			out := make([]string, len(ids))
			for i, id := range ids {
				out[i] = ariaText(id)
			}
			return out
		}
		return strings.Fields(ariaText(v))
	}
	return ariaText(v)
}

// AccessibleActionEvent is an action assistive technology asked of a virtual accessible node
// (Props "aria": S{"nodes": ...}), or of the element itself by its "aria": S{"actions": ...} (a
// slider drawn from views: []string{"increment", "decrement", "setValue"}): Node is the virtual
// node's id, or the element's own; Action one of focus, click, increment, decrement, setValue,
// scrollIntoView; Value the value a setValue asked for (a float64 or string).
type AccessibleActionEvent struct {
	Node   string
	Action string
	Value  any
}

// AnnounceOptions are Announce's options: Politeness "assertive" interrupts what the screen
// reader is saying; the default, "polite", waits for it.
type AnnounceOptions struct {
	Politeness string
}

// Announce has screen readers speak text (a live region native exposes on each platform), as
// app.announce in TypeScript. Nothing is said while no assistive technology is running.
func (a *App) Announce(text string, options ...AnnounceOptions) {
	if text == "" {
		return
	}
	c := S{"type": "announce", "text": text}
	if len(options) > 0 && options[0].Politeness == "assertive" {
		c["politeness"] = "assertive"
	}
	a.sendAfterRender(c)
}
