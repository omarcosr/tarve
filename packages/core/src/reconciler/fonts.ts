/** CSS font inheritance: what a node passes to its descendants and what it takes from its parent. */
import { theme } from "../theme";

/**
 * Font properties a node passes to its descendants, as CSS inherits them. The
 * theme font is the initial value at the root; Code, Diff and `<code>` set
 * monospace explicitly, like the user-agent style sheet.
 */
export const INHERITED_FONT = ["fontFamily", "fontStyle", "letterSpacing", "wordSpacing", "fontVariantNumeric", "fontFeatureSettings", "fontSize", "fontWeight", "lineHeight", "foreground", "textAlign", "textTransform", "whiteSpace", "textShadow", "wordBreak", "overflowWrap", "textIndent"] as const;
/**
 * What a node passes to its descendants: the font, and CSS `direction` (`textDirection`), which
 * every kind takes (it mirrors layout), not only text.
 */
export const INHERITED_FONT_SET: ReadonlySet<string> = new Set([...INHERITED_FONT, "textDirection"]);
/** The computed value of `text-align: match-parent` under a parent whose computed value is `parent` and direction `direction`. */
export function matchParentTextAlign(parent: unknown, direction?: unknown): string {
  const rtl = direction === "rtl";
  if (parent === undefined || parent === "start" || parent === "match-parent") return rtl ? "right" : "left";
  if (parent === "end") return rtl ? "left" : "right";
  return String(parent);
}
/** Inherited font values that controls (buttons, inputs, code) take too. */
export const CONTROL_FONT = ["fontFamily", "fontStyle", "letterSpacing", "wordSpacing", "textTransform"] as const;
/** Kinds whose text takes every inherited value; controls keep their own size, weight and colour. */
export const INHERITING_TEXT = new Set(["text", "markdown"]);
export const TEXT_KINDS = new Set(["text", "button", "input", "textarea", "markdown", "code", "diff"]);

/**
 * A node's resolved style with what it inherits written in (CSS inherited font properties,
 * `text-align: match-parent`), and the inherited font its children get.
 */
export function finishStyle(
  fontStyle: Record<string, unknown>, parentFont: Record<string, unknown>, fontClass: "inherit" | "control" | "none",
  /** The CSS initial font values (the theme's), for what nothing above sets. */
  initialFont: () => Record<string, unknown>,
): Record<string, unknown> {
  // CSS `text-align: match-parent` computes to the parent's value, with start/end resolved against the
  // parent's direction, so descendants inherit left/right.
  if (fontStyle.textAlign === "match-parent") fontStyle.textAlign = matchParentTextAlign(parentFont.textAlign, parentFont.textDirection);
  // Right-to-left is written into every descendant: native reads a node's own style alone. (Left-to-right
  // is native's initial value, so it is not.)
  if (parentFont.textDirection === "rtl" && fontStyle.textDirection === undefined) fontStyle.textDirection = "rtl";
  if (fontClass === "inherit") {
    const initial = initialFont();
    for (let index = 0; index < INHERITED_FONT.length; index++) {
      const key = INHERITED_FONT[index]!;
      if (fontStyle[key] !== undefined) continue;
      const value = parentFont[key] ?? initial[key];
      if (value !== undefined) fontStyle[key] = value;
    }
  } else if (fontClass === "control") {
    for (const key of CONTROL_FONT) {
      if (fontStyle[key] === undefined && parentFont[key] !== undefined) fontStyle[key] = parentFont[key];
    }
    fontStyle.fontFamily ??= theme.font.family;
  }
  let ownFont = parentFont;
  // A style has a few keys; INHERITED_FONT has seventeen.
  for (const key in fontStyle) {
    if (!INHERITED_FONT_SET.has(key)) continue;
    const value = fontStyle[key];
    if (value !== undefined && value !== parentFont[key]) {
      if (ownFont === parentFont) ownFont = { ...parentFont };
      ownFont[key] = value;
    }
  }
  return ownFont;
}
