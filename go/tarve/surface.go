package tarve

import (
	"errors"
	"runtime"
	"strconv"
	"unsafe"

	"github.com/ebitengine/purego"
)

// SurfaceEvent is a <surface>'s report (onSurface): Type is "ready", "resize" or "destroyed";
// Width, Height the device pixels to render at; Scale device pixels per layout pixel. On "ready",
// Handle (decimal) is what a producer presents through and HandleType its kind:
// "ISwapChainPanelNative" (Windows, D3D11 renderer: SurfaceController.Target, the library's
// tarve_surface_target(handle), gives the producer its own reference to the panel, 0 once the
// surface is gone), "TarveGL" (Linux, Vulkan renderer: OpenGL into
// images the UI composes), "TarveFrames" (pictures the UI composes: Present or
// tarve_surface_present) or "X11Window" (Linux on X11 with native: a child window above the UI);
// Message says why the view asked for could not be made. "frame" is the frame a native producer
// asked for with tarve_surface_request_frame, sent at the start of the display frame its delay
// ends in, with the other producers due in it, once the surface shows and the last picture
// presented has been shown.
type SurfaceEvent struct {
	Type               string
	Width, Height      float64
	Scale              float64
	Handle, HandleType string
	Message            string
}

func surfaceEvent(ev map[string]any) SurfaceEvent {
	e := SurfaceEvent{Width: fnum(ev["width"]), Height: fnum(ev["height"]), Scale: fnum(ev["scale"])}
	e.Type, _ = ev["event"].(string)
	e.Handle, _ = ev["handle"].(string)
	e.HandleType, _ = ev["handleType"].(string)
	e.Message, _ = ev["message"].(string)
	return e
}

// PinchEvent is a two-finger pinch over a node (onPinch): Phase "start", "move" or "end", Scale
// since the start, X, Y its centre in the node.
type PinchEvent struct {
	Phase       string
	Scale, X, Y float64
}

// Surface is <surface>: a box another renderer presents into, as WinUI's SwapChainPanel or
// Android's SurfaceView (libmpv, a game engine, a plugin's GPU code). Props: id, onSurface
// (func(SurfaceEvent)), focusable, autoFocus, onEscape, onKeyDown, native (Linux on X11: an
// X11Window child the producer draws into), frames (TarveFrames whatever the renderer: pictures
// with transparency the UI composes), style, children (drawn on top, except over an X11Window).
func Surface(p Props, kids ...Child) *VNode { return jsx("surface", props(p, kids)) }

// SurfacePixelFormat is a Present picture's pixel layout: "rgba" (default), "bgra", "rgbx" or "bgrx".
type SurfacePixelFormat string

var surfaceFormats = map[SurfacePixelFormat]uintptr{"": 0, "rgba": 0, "bgra": 1, "rgbx": 2, "bgrx": 3}

// SurfaceController hands a producer's pictures or swap chain to a <surface> (App.Surface).
type SurfaceController struct {
	app *App
	id  string
}

// Surface drives the <surface> with this id.
func (a *App) Surface(id string) SurfaceController { return SurfaceController{a, id} }

// Attach shows the composition IDXGISwapChain* swapChain (a pointer of this process) in the surface (Windows).
func (s SurfaceController) Attach(swapChain uintptr) {
	if !s.app.ended {
		s.app.sendPublic(S{"type": "surface", "id": s.id, "action": "attach", "swapChain": strconv.FormatUint(uint64(swapChain), 10)})
	}
}

// Detach stops showing the attached swap chain.
func (s SurfaceController) Detach() {
	if !s.app.ended {
		s.app.sendPublic(S{"type": "surface", "id": s.id, "action": "detach"})
	}
}

// PresentOptions: Stride is bytes per row (packed by default); Format "rgbx"/"bgrx" show opaque.
type PresentOptions struct {
	Stride int
	Format SurfacePixelFormat
}

// Present shows one picture in a TarveFrames surface (copied before it returns); false once the
// surface is gone or before it is ready. Safe from any goroutine.
func (s SurfaceController) Present(pixels []byte, width, height int, options ...PresentOptions) (bool, error) {
	handle, ok := s.app.surfaceHandle(s.id)
	lib := nativeLibrary(s.app.bridge)
	if !ok || lib == nil || lib.surfacePresent == 0 {
		return false, nil
	}
	var o PresentOptions
	if len(options) > 0 {
		o = options[0]
	}
	stride := o.Stride
	if stride == 0 {
		stride = width * 4
	}
	format, known := surfaceFormats[o.Format]
	if !known || width <= 0 || height <= 0 || len(pixels) < stride*(height-1)+width*4 {
		return false, errors.New("tarve: surface present: " + strconv.Itoa(len(pixels)) + " bytes for " + strconv.Itoa(width) + "×" + strconv.Itoa(height) + " at stride " + strconv.Itoa(stride))
	}
	r, _, _ := purego.SyscallN(lib.surfacePresent, uintptr(handle), uintptr(unsafe.Pointer(unsafe.SliceData(pixels))), uintptr(width), uintptr(height), uintptr(stride), format)
	runtime.KeepAlive(pixels)
	switch status(r) {
	case 0:
		return true, nil
	case -2:
		return false, errors.New("tarve: surface present: invalid size, stride or format")
	}
	return false, nil
}

// Target is the ISwapChainPanelNative* of an ISwapChainPanelNative surface (Windows, D3D11
// renderer) as a reference of the caller's own, which it releases (IUnknown::Release); 0 before
// ready, once the surface is gone (destroyed, or its window closed) and for the other kinds. Safe
// from any goroutine.
func (s SurfaceController) Target() uintptr {
	handle, ok := s.app.surfaceHandle(s.id)
	lib := nativeLibrary(s.app.bridge)
	if !ok || lib == nil || lib.surfaceTarget == 0 {
		return 0
	}
	return lib.target(handle)
}

// target is tarve_surface_target(handle): a reference of the caller's own to the panel whose
// ready handle is handle, 0 when there is none.
func (l *library) target(handle uint64) uintptr {
	r, _, _ := purego.SyscallN(l.surfaceTarget, uintptr(handle))
	return r
}

// SurfaceGL is OpenGL rendering into a TarveGL surface on the calling thread (lock it with
// runtime.LockOSThread): MakeCurrent before creating GL resources (libmpv: ProcAddress as
// get_proc_address), then per picture Begin → render into the FBO → End. It never blocks: the
// newest finished picture shows.
type SurfaceGL struct{ c SurfaceController }

// GL is the surface's OpenGL side.
func (s SurfaceController) GL() SurfaceGL { return SurfaceGL{s} }

// MakeCurrent makes Tarve's GL context current on this thread; false when none can be made.
func (g SurfaceGL) MakeCurrent() bool {
	lib := nativeLibrary(g.c.app.bridge)
	if lib == nil || lib.glMakeCurrent == 0 {
		return false
	}
	r, _, _ := purego.SyscallN(lib.glMakeCurrent)
	return status(r) == 0
}

// ProcAddress is eglGetProcAddress as a void *(*)(void *ctx, const char *name) pointer (libmpv's get_proc_address).
func (g SurfaceGL) ProcAddress() uintptr {
	lib := nativeLibrary(g.c.app.bridge)
	if lib == nil || lib.glProcAddress == 0 {
		return 0
	}
	r, _, _ := purego.SyscallN(lib.glProcAddress)
	return r
}

// GLTarget is the FBO Begin binds and the size to render all of; its first row is the top.
type GLTarget struct{ FBO, Width, Height uint32 }

// Begin binds an FBO over a free image; ok is false when none is free yet (try again in a few
// milliseconds) or the surface is gone.
func (g SurfaceGL) Begin() (target GLTarget, ok bool) {
	handle, known := g.c.app.surfaceHandle(g.c.id)
	lib := nativeLibrary(g.c.app.bridge)
	if !known || lib == nil || lib.glBegin == 0 {
		return GLTarget{}, false
	}
	var out [3]uint32
	r, _, _ := purego.SyscallN(lib.glBegin, uintptr(handle), uintptr(unsafe.Pointer(&out[0])), uintptr(unsafe.Pointer(&out[1])), uintptr(unsafe.Pointer(&out[2])))
	if status(r) != 0 {
		return GLTarget{}, false
	}
	return GLTarget{out[0], out[1], out[2]}, true
}

// End hands the picture to the UI once the GPU has drawn it (returns at once).
func (g SurfaceGL) End() bool {
	handle, known := g.c.app.surfaceHandle(g.c.id)
	lib := nativeLibrary(g.c.app.bridge)
	if !known || lib == nil || lib.glEnd == 0 {
		return false
	}
	r, _, _ := purego.SyscallN(lib.glEnd, uintptr(handle))
	return status(r) == 0
}

// trackSurface keeps the handles producers call with (frames, GL, panel) of the live surfaces, by
// id, from their events.
func (a *App) trackSurface(ev map[string]any) {
	id, _ := ev["id"].(string)
	kind, _ := ev["handleType"].(string)
	handle, _ := ev["handle"].(string)
	a.surfaceMu.Lock()
	defer a.surfaceMu.Unlock()
	if ev["event"] == "ready" && (kind == "TarveFrames" || kind == "TarveGL" || kind == "ISwapChainPanelNative") && handle != "" {
		if h, err := strconv.ParseUint(handle, 10, 64); err == nil {
			if a.surfaces == nil {
				a.surfaces = map[string]uint64{}
			}
			a.surfaces[id] = h
			return
		}
	}
	if ev["event"] == "ready" || ev["event"] == "destroyed" {
		delete(a.surfaces, id)
	}
}

func (a *App) surfaceHandle(id string) (uint64, bool) {
	a.surfaceMu.Lock()
	defer a.surfaceMu.Unlock()
	h, ok := a.surfaces[id]
	return h, ok
}
