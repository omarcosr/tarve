package tarve

var nativeKinds = set("window", "titlebar", "view", "row", "column", "text", "markdown", "code", "diff", "button", "image", "svg", "scroll", "input", "textarea", "pressable", "slider", "splitter", "video", "surface", "canvas",
	"scene", "group", "camera", "light", "mesh", "model", "instances", "buffer", "texture", "compute")
var interactiveKinds = set("button", "input", "textarea", "pressable", "slider", "splitter")
var focusTargetKinds = set("view", "row", "column", "scroll", "surface")

const (
	notScene int8 = iota
	sceneEntity
	sceneRoot
)

// sceneKind is sceneRoot for <scene>, sceneEntity for what a scene holds (at any depth) and
// notScene for the rest; a switch, as every node asks.
func sceneKind(kind string) int8 {
	switch kind {
	case "scene":
		return sceneRoot
	case "group", "camera", "light", "mesh", "model", "instances", "buffer", "texture", "compute":
		return sceneEntity
	}
	return notScene
}

var handlerProps = set("onClick", "onMarkdownLink", "onToggleFile", "onShowMore", "onLineClick", "onHighlight", "onContextMenu", "onOutsideClick", "onChange", "onSubmit",
	"onPaste", "onValueChange", "onScroll", "onScrollPosition", "onVirtualListLayout", "onVirtualListScrollToItem", "onVirtualListFocus", "onEscape", "onKeyDown", "onBlur", "onFocus",
	"onFocusEnter", "onFocusLeave", "onTypeAhead", "onCloseRequest", "onTransitionEnd", "onMotionSettled", "onDragStart", "onDragMove", "onDragEnd", "onDragEnter", "onDragLeave", "onDrop", "onFileDragEnter", "onFileDragLeave", "onFileDrop", "onDataDragEnter", "onDataDragOver", "onDataDragLeave", "onDataDrop",
	"onSize", "onPointerMove", "onPointerLeave", "onHover", "onError", "onLoad", "onPointerDown", "onPointerUp", "onPointerCancel", "onDoubleClick", "onWheel",
	"onSelectionChange", "onPasteText", "onAccessibleAction", "onLongPress", "onPinch", "onSurface", "onSceneLoad", "onSceneError",
	"onTextInput", "onComposition", "onTextCommand", "onTextKey")
var inheritedFont = []string{"fontFamily", "fontStyle", "letterSpacing", "wordSpacing", "fontVariantNumeric", "fontFeatureSettings", "fontSize", "fontWeight", "lineHeight", "foreground", "textAlign", "textTransform", "whiteSpace", "wordBreak", "overflowWrap", "textIndent"}

// inheritedFontSet is what a node passes to its descendants: the font, and CSS direction
// (textDirection), which every kind takes (it mirrors layout), not only text.
var inheritedFontSet = set(append([]string{"textDirection"}, inheritedFont...)...)

// matchParentTextAlign is the computed value of text-align: match-parent under a parent
// whose computed value is parent and direction direction.
func matchParentTextAlign(parent, direction any) any {
	rtl := direction == "rtl"
	switch parent {
	case nil, "start", "match-parent":
		if rtl {
			return "right"
		}
		return "left"
	case "end":
		if rtl {
			return "left"
		}
		return "right"
	}
	return parent
}

var controlFont = []string{"fontFamily", "fontStyle", "letterSpacing", "wordSpacing", "textTransform"}
var variantKeys = append([]string{"first", "last", "odd", "even", "sm", "md", "lg", "xl", "2xl", "portrait", "landscape", "pointerCoarse", "pointerFine", "motionReduce", "motionSafe", "dark", "rtl", "ltr",
	"contrastMore", "forcedColors", "notForcedColors"}, logicalKeys...)

func set(keys ...string) map[string]bool {
	m := make(map[string]bool, len(keys))
	for _, k := range keys {
		m[k] = true
	}
	return m
}
