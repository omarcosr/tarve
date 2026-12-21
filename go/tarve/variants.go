package tarve

import (
	"math"
	"regexp"
	"strconv"
	"strings"
)

// Style variants folded by the compiler, as @tarve/core foldVariants: first/last/odd/even by
// position among element siblings, sm…2xl by window width, portrait/landscape by its shape,
// pointerCoarse/pointerFine and motionReduce/motionSafe by the system (viewport.go), rtl/ltr by
// the node's direction, dark by the window theme. Logical properties go to their physical sides last.

type position struct{ index, count int }

var breakpoints = []struct {
	name  string
	width float64
}{{"sm", 640}, {"md", 768}, {"lg", 1024}, {"xl", 1280}, {"2xl", 1536}}

func hasVariants(style S) bool {
	for _, k := range variantKeys {
		if style[k] != nil {
			return true
		}
	}
	for _, k := range logicalStates {
		if m, ok := asMap(style[k]); ok && hasLogical(m) {
			return true
		}
	}
	return false
}

// logicalStates are the state styles whose logical keys resolve as the base style's do.
var logicalStates = []string{"hover", "focus", "focusVisible", "active", "disabled", "focusWithin", "groupHover", "groupActive"}

func hasLogical(style S) bool {
	for k := range style {
		if _, ok := logical[k]; ok {
			return true
		}
	}
	return false
}

// physicalSides are the keys that set sides a logical key also lands on.
var physicalSides = []string{"margin", "padding", "borderWidth", "borderColors", "borderColor", "radius", "top", "right", "bottom", "left"}

func setsSides(style S) bool {
	for _, k := range physicalSides {
		if style[k] != nil {
			return true
		}
	}
	for _, k := range logicalStates {
		if m, ok := asMap(style[k]); ok && setsSides(m) {
			return true
		}
	}
	return false
}

// mergeStyle is @tarve/core Style.merge: later styles win; state styles merge key by key.
func mergeStyle(base, over S) S {
	out := merge(base)
	for k, v := range over {
		if v == nil {
			delete(out, k)
			continue
		}
		if isStateKey(k) {
			if m, ok := asMap(v); ok {
				prev, _ := asMap(base[k])
				out[k] = merge(prev, m)
				continue
			}
		}
		out[k] = v
	}
	return out
}

// combineSides keeps the other sides of a base padding/margin/border/radius that a variant sets one side of.
func combineSides(base, variant S) S {
	out := S{}
	for _, k := range []string{"padding", "margin", "borderWidth"} {
		a, b := base[k], variant[k]
		bm, ok := asMap(b)
		if a == nil || !ok {
			continue
		}
		var expanded S
		if am, ok := asMap(a); ok {
			expanded = merge(am)
		} else {
			expanded = S{"top": a, "right": a, "bottom": a, "left": a}
		}
		out[k] = merge(expanded, bm)
	}
	if a, b := base["radius"], variant["radius"]; a != nil {
		if bm, ok := asMap(b); ok {
			var expanded S
			if am, ok := asMap(a); ok {
				expanded = merge(am)
			} else {
				expanded = S{"topLeft": a, "topRight": a, "bottomRight": a, "bottomLeft": a}
			}
			out["radius"] = merge(expanded, bm)
		}
	}
	return out
}

type variantContext struct {
	pos          *position
	width        float64
	height       float64
	usedViewport *bool
	usedPosition *bool
	// direction is the textDirection the node inherits (left-to-right when nil); its own wins.
	direction any
}

// logicalSide is a logical key's physical style and the side it lands on left-to-right and
// right-to-left (block sides are the same both ways: Tarve lays text out horizontally).
type logicalSide struct{ group, ltr, rtl string }

var logical = map[string]logicalSide{
	"marginInlineStart": {"margin", "left", "right"}, "marginInlineEnd": {"margin", "right", "left"},
	"marginBlockStart": {"margin", "top", "top"}, "marginBlockEnd": {"margin", "bottom", "bottom"},
	"paddingInlineStart": {"padding", "left", "right"}, "paddingInlineEnd": {"padding", "right", "left"},
	"paddingBlockStart": {"padding", "top", "top"}, "paddingBlockEnd": {"padding", "bottom", "bottom"},
	"insetInlineStart": {"inset", "left", "right"}, "insetInlineEnd": {"inset", "right", "left"},
	"insetBlockStart": {"inset", "top", "top"}, "insetBlockEnd": {"inset", "bottom", "bottom"},
	"borderInlineStartWidth": {"borderWidth", "left", "right"}, "borderInlineEndWidth": {"borderWidth", "right", "left"},
	"borderBlockStartWidth": {"borderWidth", "top", "top"}, "borderBlockEndWidth": {"borderWidth", "bottom", "bottom"},
	"borderInlineStartColor": {"borderColors", "left", "right"}, "borderInlineEndColor": {"borderColors", "right", "left"},
	"borderBlockStartColor": {"borderColors", "top", "top"}, "borderBlockEndColor": {"borderColors", "bottom", "bottom"},
	"borderStartStartRadius": {"radius", "topLeft", "topRight"}, "borderStartEndRadius": {"radius", "topRight", "topLeft"},
	"borderEndStartRadius": {"radius", "bottomLeft", "bottomRight"}, "borderEndEndRadius": {"radius", "bottomRight", "bottomLeft"},
}

var logicalKeys = func() []string {
	keys := make([]string, 0, len(logical))
	for k := range logical {
		keys = append(keys, k)
	}
	return keys
}()

// resolveLogical writes the logical keys of style and of its state styles to the physical sides
// rtl maps them to; each wins over that side.
func resolveLogical(style S, rtl bool) S {
	var out S
	for _, k := range logicalStates {
		if m, ok := asMap(style[k]); ok && hasLogical(m) {
			if out == nil {
				out = merge(style)
			}
			out[k] = resolveLogical(m, rtl)
		}
	}
	for k, v := range style {
		side, ok := logical[k]
		if !ok {
			continue
		}
		if out == nil {
			out = merge(style)
		}
		delete(out, k)
		if v == nil {
			continue
		}
		at := side.ltr
		if rtl {
			at = side.rtl
		}
		if side.group == "inset" {
			out[at] = v
			continue
		}
		var expanded S
		switch current := out[side.group]; {
		case current == nil || side.group == "borderColors" && !isMap(current):
			// A single borderColor stays the colour of the sides borderColors leaves out.
			expanded = S{}
		case isMap(current):
			m, _ := asMap(current)
			expanded = merge(m)
		case side.group == "radius":
			expanded = S{"topLeft": current, "topRight": current, "bottomRight": current, "bottomLeft": current}
		default:
			expanded = S{"top": current, "right": current, "bottom": current, "left": current}
		}
		expanded[at] = v
		out[side.group] = expanded
	}
	if out == nil {
		return style
	}
	return out
}

func isMap(v any) bool {
	_, ok := asMap(v)
	return ok
}

// viewportUnit is a CSS viewport length: 50vh, 100vw, 10vmin, 10vmax (and dvh/svh/lvh forms).
var viewportUnit = regexp.MustCompile(`^(-?\d*\.?\d+)(?:d|s|l)?(vh|vw|vmin|vmax)$`)

// viewportLength resolves a viewport unit to px for the window; other values pass.
func viewportLength(v any, ctx variantContext) (any, bool) {
	text, ok := v.(string)
	if !ok {
		return v, false
	}
	text = strings.TrimSpace(text)
	// Every style string passes here: one that does not end as a unit (vh, vw, vmin, vmax) is none.
	if n := len(text); n < 3 || text[n-1] != 'h' && text[n-1] != 'w' && text[n-1] != 'n' && text[n-1] != 'x' {
		return v, false
	}
	m := viewportUnit.FindStringSubmatch(text)
	if m == nil {
		return v, false
	}
	n, err := strconv.ParseFloat(m[1], 64)
	if err != nil {
		return v, false
	}
	if ctx.usedViewport != nil {
		*ctx.usedViewport = true
	}
	base := math.Max(ctx.width, ctx.height)
	switch m[2] {
	case "vh":
		base = ctx.height
	case "vw":
		base = ctx.width
	case "vmin":
		base = math.Min(ctx.width, ctx.height)
	}
	return n * base / 100, true
}

// resolveViewportUnits turns viewport units into px (reading them re-renders on resize).
func resolveViewportUnits(style S, ctx variantContext) S {
	var out S
	for k, v := range style {
		if next, ok := viewportLength(v, ctx); ok {
			if out == nil {
				out = merge(style)
			}
			out[k] = next
			continue
		}
		if k != "padding" && k != "margin" && k != "inset" && k != "borderWidth" {
			continue
		}
		sides, ok := asMap(v)
		if !ok {
			continue
		}
		var resolved S
		for side, raw := range sides {
			if next, ok := viewportLength(raw, ctx); ok {
				if resolved == nil {
					resolved = merge(sides)
				}
				resolved[side] = next
			}
		}
		if resolved != nil {
			if out == nil {
				out = merge(style)
			}
			out[k] = resolved
		}
	}
	if out == nil {
		return style
	}
	return out
}

func foldVariants(style S, t *Theme, ctx variantContext) S {
	return resolveViewportUnits(foldStyleVariants(style, t, ctx), ctx)
}

func foldStyleVariants(style S, t *Theme, ctx variantContext) S {
	if !hasVariants(style) {
		return style
	}
	out := S{}
	for k, v := range style {
		switch k {
		case "first", "last", "odd", "even", "sm", "md", "lg", "xl", "2xl", "portrait", "landscape", "pointerCoarse", "pointerFine", "motionReduce", "motionSafe", "dark", "rtl", "ltr",
			"contrastMore", "forcedColors", "notForcedColors":
		default:
			out[k] = v
		}
	}
	apply := func(v any) {
		m, ok := asMap(v)
		if !ok {
			return
		}
		// A variant comes later in the cascade: the logical values its physical sides override land first.
		if setsSides(m) {
			direction := out["textDirection"]
			if direction == nil {
				direction = ctx.direction
			}
			out = resolveLogical(out, direction == "rtl")
		}
		sides := combineSides(out, m)
		out = mergeStyle(out, m)
		for k, v := range sides {
			out[k] = v
		}
	}
	if ctx.pos != nil && (style["first"] != nil || style["last"] != nil || style["odd"] != nil || style["even"] != nil) && ctx.usedPosition != nil {
		*ctx.usedPosition = true
	}
	if ctx.pos != nil {
		nth := ctx.pos.index + 1
		if nth == 1 {
			apply(style["first"])
		}
		if nth == ctx.pos.count {
			apply(style["last"])
		}
		if nth%2 == 1 {
			apply(style["odd"])
		} else {
			apply(style["even"])
		}
	}
	responsive := false
	for _, b := range breakpoints {
		if truthy(style[b.name]) {
			responsive = true
		}
	}
	if responsive && ctx.usedViewport != nil {
		*ctx.usedViewport = true
	}
	for _, b := range breakpoints {
		if ctx.width >= b.width {
			apply(style[b.name])
		}
	}
	used := func() {
		if ctx.usedViewport != nil {
			*ctx.usedViewport = true
		}
	}
	if style["portrait"] != nil || style["landscape"] != nil {
		used()
		if ctx.height > ctx.width {
			apply(style["portrait"])
		} else {
			apply(style["landscape"])
		}
	}
	if style["pointerCoarse"] != nil || style["pointerFine"] != nil || style["motionReduce"] != nil || style["motionSafe"] != nil {
		// Memoized subtrees key on the environment through the viewport (viewportKey).
		used()
		system := readEnvironment()
		if system.pointer == "coarse" {
			apply(style["pointerCoarse"])
		} else {
			apply(style["pointerFine"])
		}
		if system.reducedMotion {
			apply(style["motionReduce"])
		} else {
			apply(style["motionSafe"])
		}
	}
	direction := out["textDirection"]
	if direction == nil {
		direction = ctx.direction
	}
	rtl := direction == "rtl"
	if rtl {
		apply(style["rtl"])
	} else {
		apply(style["ltr"])
	}
	// A wrapper variant's own rtl/ltr (md: {rtl: …}), merged with it above.
	if nestedRtl, nestedLtr := out["rtl"], out["ltr"]; nestedRtl != nil || nestedLtr != nil {
		delete(out, "rtl")
		delete(out, "ltr")
		if rtl {
			apply(nestedRtl)
		} else {
			apply(nestedLtr)
		}
	}
	if dark, ok := asMap(style["dark"]); ok && ThemeColorScheme(t) == "dark" {
		out = foldStyleVariants(mergeStyle(out, dark), t, ctx)
	}
	// The system's contrast settings fold last, over everything else.
	if style["contrastMore"] != nil || style["forcedColors"] != nil || style["notForcedColors"] != nil {
		used()
		system := readContrast()
		if system.highContrast {
			apply(style["contrastMore"])
		}
		if system.forcedColors != nil {
			apply(style["forcedColors"])
		} else {
			apply(style["notForcedColors"])
		}
	}
	return resolveLogical(out, rtl)
}

func breakpointOf(width float64) int {
	n := 0
	for _, b := range breakpoints {
		if width >= b.width {
			n++
		}
	}
	return n
}
