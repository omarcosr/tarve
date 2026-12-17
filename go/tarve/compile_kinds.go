package tarve

var nativeKinds = set("window", "titlebar", "view", "row", "column", "text", "markdown", "code", "diff", "button", "image", "svg", "scroll", "input", "textarea", "pressable", "slider", "splitter", "video")
var interactiveKinds = set("button", "input", "textarea", "pressable", "slider", "splitter")
var focusTargetKinds = set("view", "row", "column", "surface")
var handlerProps = set("onClick", "onMarkdownLink", "onToggleFile", "onShowMore", "onLineClick", "onHighlight", "onContextMenu", "onOutsideClick", "onChange", "onSubmit",
	"onPaste", "onValueChange", "onScroll", "onScrollPosition", "onVirtualListLayout", "onVirtualListScrollToItem", "onVirtualListFocus", "onEscape", "onKeyDown", "onBlur", "onFocus",
	"onFocusEnter", "onFocusLeave", "onTypeAhead", "onCloseRequest", "onTransitionEnd", "onDragStart", "onDragMove", "onDragEnd", "onDragEnter", "onDragLeave", "onDrop", "onFileDragEnter", "onFileDragLeave", "onFileDrop", "onDataDragEnter", "onDataDragOver", "onDataDragLeave", "onDataDrop",
	"onSize", "onPointerMove", "onPointerLeave", "onHover", "onError", "onPointerDown", "onPointerUp", "onPointerCancel", "onDoubleClick", "onWheel",
	"onSelectionChange")
var inheritedFont = []string{"fontFamily", "fontStyle", "letterSpacing", "wordSpacing", "fontVariantNumeric", "fontFeatureSettings", "fontSize", "fontWeight", "lineHeight", "foreground", "textAlign", "textTransform", "whiteSpace", "wordBreak", "overflowWrap", "textIndent"}
var inheritedFontSet = set(inheritedFont...)

// matchParentTextAlign is the computed value of text-align: match-parent under a parent
// whose computed value is parent.
func matchParentTextAlign(parent any) any {
	switch parent {
	case nil, "start", "match-parent":
		return "left"
	case "end":
		return "right"
	}
	return parent
}
var controlFont = []string{"fontFamily", "fontStyle", "letterSpacing", "wordSpacing", "textTransform"}
var variantKeys = []string{"first", "last", "odd", "even", "sm", "md", "lg", "xl", "2xl", "portrait", "landscape", "pointerCoarse", "pointerFine", "motionReduce", "motionSafe", "dark"}

func set(keys ...string) map[string]bool {
	m := make(map[string]bool, len(keys))
	for _, k := range keys {
		m[k] = true
	}
	return m
}
