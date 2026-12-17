package tarve

import (
	"math"
	"regexp"
	"strconv"
	"strings"
)

// colorFilters are the CSS filter colour functions by their style key.
var colorFilters = map[string]string{
	"grayscale": "grayscale", "sepia": "sepia", "saturate": "saturate", "hue-rotate": "hueRotate",
	"invert": "invert", "brightness": "brightness", "contrast": "contrast", "opacity": "opacity",
}

var filterAmount = regexp.MustCompile(`(?i)^\+?((?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(%)?$`)
var filterAngle = regexp.MustCompile(`(?i)^([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(deg|rad|grad|turn)?$`)
var filterAngleDegrees = map[string]float64{"deg": 1, "rad": 180 / math.Pi, "grad": 0.9, "turn": 360}

// cssFilterAmount is a colour function's amount: a number or a percentage (1 when empty);
// hue-rotate() an angle in degrees (0 when empty).
func cssFilterAmount(name, arg, what string) float64 {
	if name == "hue-rotate" {
		if arg == "" {
			return 0
		}
		m := filterAngle.FindStringSubmatch(arg)
		v := 0.0
		if m != nil {
			v, _ = strconv.ParseFloat(m[1], 64)
		}
		if m == nil || (m[2] == "" && v != 0) {
			panic("tarve: " + what + " hue-rotate() needs an angle, got \"" + arg + "\"")
		}
		if m[2] != "" {
			v *= filterAngleDegrees[strings.ToLower(m[2])]
		}
		return v
	}
	if arg == "" {
		return 1
	}
	m := filterAmount.FindStringSubmatch(arg)
	if m == nil {
		panic("tarve: " + what + " " + name + "() needs a number or percentage that is not negative, got \"" + arg + "\"")
	}
	v, _ := strconv.ParseFloat(m[1], 64)
	if m[2] != "" {
		v /= 100
	}
	return v
}

// cssCalls splits a CSS function list into top-level name(args) calls, nested parentheses kept.
func cssCalls(value, what string) [][2]string {
	var calls [][2]string
	input := strings.TrimSpace(value)
	for i := 0; i < len(input); {
		for i < len(input) && input[i] == ' ' {
			i++
		}
		if i >= len(input) {
			break
		}
		open := strings.IndexByte(input[i:], '(')
		name := ""
		if open >= 0 {
			open += i
			name = strings.TrimSpace(input[i:open])
		}
		if !cssFunctionName.MatchString(name) {
			panic("tarve: invalid " + what + ": " + value)
		}
		depth, end := 0, open
		for ; end < len(input); end++ {
			if input[end] == '(' {
				depth++
			} else if input[end] == ')' {
				depth--
				if depth == 0 {
					break
				}
			}
		}
		if depth != 0 {
			panic("tarve: invalid " + what + ": " + value)
		}
		calls = append(calls, [2]string{name, strings.TrimSpace(input[open+1 : end])})
		i = end + 1
	}
	return calls
}

var cssFunctionName = regexp.MustCompile(`^[a-z-]+$`)

// parseCssFilter reads a CSS filter list in order: blur(), drop-shadow() and the colour functions.
func parseCssFilter(value, what string, t *Theme) []S {
	if strings.TrimSpace(value) == "none" {
		return nil
	}
	var out []S
	for _, call := range cssCalls(value, what) {
		name, args := call[0], call[1]
		switch {
		case name == "blur":
			blur := 0.0
			if args != "" {
				blur = cssPx(args, what+" blur()")
			}
			out = append(out, S{"blur": blur})
		case name == "drop-shadow":
			out = append(out, S{"dropShadow": parseDropShadow(args, t)})
		case colorFilters[name] != "":
			out = append(out, S{colorFilters[name]: cssFilterAmount(name, args, what)})
		default:
			panic("tarve: " + what + " supports blur(), drop-shadow() and the colour functions only, got " + name + "()")
		}
	}
	return out
}

var cssPxValue = regexp.MustCompile(`^(-?\d*\.?\d+)(px|rem|em)?$`)

// cssPx is a px length, or rem/em at the 16 px root size.
func cssPx(value, what string) float64 {
	m := cssPxValue.FindStringSubmatch(strings.TrimSpace(value))
	v := 0.0
	if m != nil {
		v, _ = strconv.ParseFloat(m[1], 64)
	}
	if m == nil || (m[2] == "" && v != 0) {
		panic("tarve: " + what + " needs a px length, got \"" + value + "\"")
	}
	if m[2] == "rem" || m[2] == "em" {
		v *= 16
	}
	return v
}

// nativeFilter is the native form of a filter list: { blur, dropShadow } where that object
// says the same (one function, or a shadow then a blur), else the list. A zero blur does nothing.
func nativeFilter(list []S) any {
	var steps []any
	var kinds []string
	for _, step := range list {
		if b, ok := step["blur"]; ok && b == 0.0 {
			continue
		}
		steps = append(steps, step)
		for k := range step {
			kinds = append(kinds, k)
		}
	}
	switch strings.Join(kinds, " ") {
	case "":
		return nil
	case "blur", "dropShadow", "dropShadow blur":
		obj := S{}
		for _, step := range steps {
			for k, v := range step.(S) {
				obj[k] = v
			}
		}
		return obj
	}
	return steps
}

// parseShadow reads CSS box-shadow/text-shadow layers: "x y [blur] [spread] colour [inset]".
func parseShadow(value string, box bool, t *Theme) []S {
	if strings.TrimSpace(value) == "none" {
		return nil
	}
	var out []S
	for _, layer := range splitTopLevel(value, isComma) {
		var lengths []float64
		colour, inset := "#000000", false
		for _, token := range splitTopLevel(layer, isSpace) {
			if token == "inset" && box {
				inset = true
			} else if v, err := strconv.ParseFloat(strings.TrimSuffix(token, "px"), 64); err == nil {
				lengths = append(lengths, v)
			} else {
				colour = token
			}
		}
		if len(lengths) < 2 || len(lengths) > 4 || (!box && len(lengths) > 3) {
			panic("tarve: invalid shadow: " + layer)
		}
		shadow := S{"x": lengths[0], "y": lengths[1], "color": resolveThemeColor(cssColor(colour), t)}
		// As @tarve/core: a box shadow always carries blur and spread (0 when omitted); a text shadow a non-zero blur only.
		if box {
			shadow["blur"], shadow["spread"] = 0.0, 0.0
		}
		if len(lengths) > 2 && (box || lengths[2] != 0) {
			shadow["blur"] = lengths[2]
		}
		if len(lengths) > 3 {
			shadow["spread"] = lengths[3]
		}
		if inset {
			shadow["inset"] = true
		}
		out = append(out, shadow)
	}
	return out
}

// parseDropShadow reads "x y [blur] [colour]" into the protocol's dropShadow; without a colour,
// CSS casts the shadow in currentcolor.
func parseDropShadow(args string, t *Theme) S {
	var lengths []float64
	colour := "currentColor"
	for _, token := range regexp.MustCompile(`\S+\([^)]*\)|\S+`).FindAllString(args, -1) {
		if v, err := strconv.ParseFloat(strings.TrimSuffix(token, "px"), 64); err == nil {
			lengths = append(lengths, v)
		} else {
			colour = token
		}
	}
	if len(lengths) < 2 {
		panic("tarve: drop-shadow() needs an x and a y offset: " + args)
	}
	blur := 0.0
	if len(lengths) > 2 {
		blur = lengths[2]
	}
	if strings.EqualFold(colour, "currentColor") {
		colour = "currentColor"
	} else {
		colour = resolveThemeColor(cssColor(colour), t)
	}
	return S{"x": lengths[0], "y": lengths[1], "blur": blur, "color": colour}
}

// resolveCssLayers is @tarve/core resolveCssLayers: backdropBlur/backdropFilter become a
// plain glass blur with its colour functions, a filter string an object or a list of
// functions, and backgroundLayers colours resolve.
func resolveCssLayers(style S, t *Theme) S {
	if style["backdropBlur"] == nil && style["backdropFilter"] == nil && style["filter"] == nil && style["backgroundLayers"] == nil {
		return style
	}
	out := merge(style)
	if out["backdropBlur"] != nil || out["backdropFilter"] != nil {
		var steps []S
		if f, ok := out["backdropFilter"].(string); ok {
			steps = parseCssFilter(f, "backdropFilter", t)
		}
		for _, step := range steps {
			if step["dropShadow"] != nil {
				panic("tarve: backdropFilter supports blur() and the colour functions only, got drop-shadow()")
			}
		}
		// The blurs before any colour function are the glass's own, one blur whose variance is
		// theirs added; the rest run after it in order (a later blur composes with it natively).
		lead, variance := 0, 0.0
		for ; lead < len(steps); lead++ {
			b, ok := steps[lead]["blur"]
			if !ok {
				break
			}
			variance += b.(float64) * b.(float64)
		}
		var rest []any
		for _, step := range steps[lead:] {
			if b, ok := step["blur"]; ok && b.(float64) == 0 {
				continue
			}
			rest = append(rest, step)
		}
		blur, hasBlur := 0.0, false
		if lead > 0 {
			blur, hasBlur = math.Sqrt(variance), true
		}
		if b, ok := num(out["backdropBlur"]); ok {
			blur, hasBlur = b, true
		}
		if hasBlur || len(rest) > 0 {
			glass := S{"blur": blur}
			// A lone saturate() after the blur keeps the glass's own saturate; more functions run as a list.
			if sat, ok := func() (any, bool) {
				if len(rest) != 1 {
					return nil, false
				}
				v, ok := rest[0].(S)["saturate"]
				return v, ok
			}(); ok {
				glass["saturate"] = sat
			} else if len(rest) > 0 {
				glass["filter"] = rest
			}
			if own, ok := asMap(out["glass"]); ok {
				glass = merge(glass, own)
			}
			out["glass"] = glass
		}
		delete(out, "backdropBlur")
		delete(out, "backdropFilter")
	}
	if f, ok := out["filter"].(string); ok {
		if filter := nativeFilter(parseCssFilter(f, "filter", t)); filter != nil {
			out["filter"] = filter
		} else {
			delete(out, "filter")
		}
	}
	if layers, ok := out["backgroundLayers"].([]any); ok {
		resolved := make([]any, len(layers))
		for i, layer := range layers {
			if s, ok := layer.(string); ok {
				resolved[i] = resolveStyleString("background", s, t)
			} else {
				resolved[i] = layer
			}
		}
		out["backgroundLayers"] = resolved
	}
	return out
}
