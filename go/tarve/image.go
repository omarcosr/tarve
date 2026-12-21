package tarve

import (
	"sync"
)

// Image props: src (path or URL), width, height, fit, style.
// failedImages holds string sources that failed, for Image's fallbackSrc.
var failedImages sync.Map

// ClearFailedImages forgets the failures, so fallbackSrc images try their src again.
func ClearFailedImages() { failedImages.Clear() }

// ImageLoadEvent is what an image's onLoad hears: the source drawn and its natural size in pixels.
type ImageLoadEvent struct {
	Src           string
	Width, Height int
}

// Image props: src, width, height, fit, style, onError(src, message string) when the source
// fails to load, onLoad(ImageLoadEvent) the first time its pixels of each source are drawn
// (at opacity 0 too, which then loads it so it can fade in),
// and fallbackSrc shown instead once a string src failed. An animated GIF, APNG or WebP plays
// while it is on screen; paused: true holds the frame it shows.
func Image(p Props) *VNode {
	if fallback, ok := p["fallbackSrc"]; ok && fallback != nil {
		return jsx(fallbackImageType, p)
	}
	return image(p, nil)
}

// An Image with a fallbackSrc renders where the compiler reaches it: the failure of its src
// renders its scope again, with the fallback.
var fallbackImageType = &controlType{render: func(p Props, at place) Child { return image(p, at.scope) }}

func image(p Props, scope *renderScope) *VNode {
	rest := Props{}
	for k, v := range p {
		if k != "width" && k != "height" && k != "style" && k != "fallbackSrc" {
			rest[k] = v
		}
	}
	if fallback, ok := p["fallbackSrc"]; ok && fallback != nil {
		src, _ := p["src"].(string)
		if _, failed := failedImages.Load(src); failed && src != "" {
			rest["src"] = fallback
		} else {
			user, _ := p["onError"].(func(src, message string))
			rest["onError"] = func(failedSrc, message string) {
				if src != "" {
					failedImages.Store(src, true)
					scope.requestRender()
				}
				if user != nil {
					user(failedSrc, message)
				}
			}
		}
	}
	rest["style"] = merge(S{"width": p["width"], "height": p["height"], "radius": RadiusMd, "placeholderBackground": T.ImagePlaceholder}, styleOf(p))
	return jsx("image", rest)
}

var inputTypes = set("text", "password", "email", "number", "search", "tel", "url")
