package tarve

import (
	"fmt"
	"math"
)

// ControlGlass is the glass prop of Toggle, ToggleGroup and Select as options: Variant ("regular",
// "clear", "tinted"), Tint (the glass's colour, its alpha the strength) and Appearance ("light",
// "dark", or "" to follow the theme). The prop also takes true (regular) or a variant string.
type ControlGlass struct{ Variant, Tint, Appearance string }

// resolveGlass is a glass prop as options; ok is false for no glass.
func resolveGlass(glass any) (ControlGlass, bool) {
	switch g := glass.(type) {
	case bool:
		return ControlGlass{Variant: "regular"}, g
	case string:
		return ControlGlass{Variant: g}, g != ""
	case ControlGlass:
		if g.Variant == "" {
			g.Variant = "regular"
		}
		return g, true
	case *ControlGlass:
		if g == nil {
			return ControlGlass{}, false
		}
		return resolveGlass(*g)
	}
	return ControlGlass{}, false
}

// controlMaterial: controls are small lenses, less frost and a deeper bend than a bar.
var controlMaterial = map[string]S{
	"regular": {"blur": 10, "saturate": 1.6, "refraction": 30, "highlight": 1, "magnify": 0.1},
	"clear":   {"blur": 3, "saturate": 1.35, "refraction": 34, "highlight": 1, "magnify": 0.14},
	"tinted":  {"blur": 8, "saturate": 1.5, "refraction": 26, "highlight": 0.9, "magnify": 0.08},
}

var controlVeils = map[string]map[string]string{
	"light": {"regular": "#ffffff38", "clear": "#ffffff0d", "tinted": "#ffffff24"},
	"dark":  {"regular": "#00000059", "clear": "#0000001a", "tinted": "#00000038"},
}

var autoVeil = map[string]float64{"regular": 22, "clear": 5, "tinted": 14}

const pressGlow = "radial-gradient(circle at 50% 50%, #ffffff47, #ffffff00 72%)"

// swell is the material one or two steps more liquid: the hover and press response of a control.
func swell(material S, step float64) S {
	out := merge(material)
	out["refraction"] = fnum(material["refraction"]) + 6*step
	out["magnify"] = fnum(material["magnify"]) + 0.03*step
	highlight := 1.0
	if h, ok := num(material["highlight"]); ok {
		highlight = h
	}
	out["highlight"] = math.Min(1, highlight+0.2*step)
	return out
}

func controlVeil(g ControlGlass, boost float64) string {
	if g.Appearance != "" {
		veil := controlVeils[g.Appearance][g.Variant]
		if boost != 0 {
			wash := "#ffffff1f"
			if g.Appearance == "dark" {
				wash = "#ffffff0f"
			}
			return over(wash, veil)
		}
		return veil
	}
	return T.Card + "/" + formatNumber(math.Min(100, autoVeil[g.Variant]+boost))
}

// glassInk is the ink of text and icons on the glass.
func glassInk(g ControlGlass) string {
	switch {
	case g.Tint != "":
		return "#ffffff"
	case g.Appearance == "dark":
		return "#ffffff"
	case g.Appearance == "light":
		return "#1c1c1e"
	}
	return T.Foreground
}

// glassWash is the ink of the glass at percent opacity: secondary text, hover washes, tracks.
func glassWash(g ControlGlass, percent float64) string {
	if g.Appearance != "" || g.Tint != "" {
		base := "#1c1c1e"
		if glassInk(g) == "#ffffff" {
			base = "#ffffff"
		}
		return base + fmt.Sprintf("%02x", int(math.Round(percent*2.55)))
	}
	return T.Foreground + "/" + formatNumber(percent)
}

// glassControl is the surface of a glass control: veil (or tint), control material, a soft shadow
// and the liquid press, where the lens swells a little under the pointer.
func glassControl(g ControlGlass, radius float64, shadow, press bool) S {
	tinted := g.Tint != ""
	veil := controlVeil(g, 0)
	background := veil
	variant := g.Variant
	if tinted {
		background, variant = over(g.Tint, veil), "tinted"
	}
	material := merge(controlMaterial[variant])
	if g.Appearance == "dark" {
		material["highlight"] = 0.6
	}
	shadowColor := "#00000012"
	if g.Appearance == "dark" {
		shadowColor = "#00000040"
	}
	shadows := []any{}
	if shadow {
		shadows = []any{S{"y": 4, "blur": 18, "color": shadowColor}}
	}
	hover := S{"glass": swell(material, 1)}
	if !tinted {
		hover["background"] = controlVeil(g, 12)
	}
	if press {
		hover["transform"] = "scale(1.02)"
	}
	out := S{"background": background, "radius": radius, "glass": material, "borderWidth": 0, "boxShadow": shadows, "foreground": glassInk(g),
		"transition": S{"transform": S{"duration": 520, "easing": "spring"}, "glass": S{"duration": 520, "easing": "spring"}, "background": S{"duration": 240}},
		"hover":      hover}
	if press {
		out["active"] = S{"glass": swell(material, 2), "transform": "scale(1.07)", "backgroundLayers": []any{pressGlow}}
	}
	return out
}

// hoverLens is the drop of glass the pointer raises over an item of a glass control: the item's
// first child, the item marked group. inside is the frostier surface it sits in (veil, blur), if any.
func hoverLens(g ControlGlass, radius float64, insideVeil string, insideBlur float64) *VNode {
	lens := glassLens(g.Appearance, false)
	style := S{"position": "absolute", "top": 0, "left": 0, "right": 0, "bottom": 0, "radius": radius, "pointerEvents": "none"}
	for k, v := range lens {
		style[k] = v
	}
	if insideVeil != "" {
		style["background"] = over("#ffffff1f", insideVeil)
		style["glass"] = merge(lens["glass"].(S), S{"blur": insideBlur})
	}
	style["opacity"], style["transform"] = 0, S{"scale": 0.86}
	style["groupHover"] = S{"opacity": 1, "transform": S{"scale": 1}}
	style["transition"] = S{"opacity": S{"duration": 220, "easing": "easeOut"}, "transform": S{"duration": 520, "easing": "spring"}}
	return container("view", Props{"style": style}, nil)
}

const popupBlur = 26

// popupVeil is the veil of a popup's glass.
func popupVeil(g ControlGlass) string {
	switch g.Appearance {
	case "dark":
		return "#1c1c1e73"
	case "light":
		return "#ffffff66"
	}
	return T.Card + "/40"
}

// glassPopup is the glass of a popup (a select's list, a menu): frostier than a control.
func glassPopup(g ControlGlass, radius float64) S {
	highlight, deep := 1.0, "#00000029"
	if g.Appearance == "dark" {
		highlight, deep = 0.6, "#00000073"
	}
	return S{"background": popupVeil(g), "radius": radius,
		"glass":       S{"blur": popupBlur, "saturate": 1.4, "refraction": 18, "highlight": highlight, "magnify": 0.04},
		"borderWidth": 0, "boxShadow": []any{S{"y": 14, "blur": 40, "color": deep}, S{"y": 2, "blur": 6, "color": "#0000001a"}},
		"foreground": glassInk(ControlGlass{Variant: g.Variant, Appearance: g.Appearance})}
}
