package tarve

import (
	"encoding/json"
	"errors"
	"runtime"
	"unsafe"

	"github.com/ebitengine/purego"
)

// library holds the C ABI entry points of native/include/tarve.h. Calls go straight through
// purego.SyscallN (no cgo, no reflection wrapper).
type library struct {
	abi, start, send, wait, lastError, join uintptr
	bytesPut, bytesRelease                  uintptr
	// prewarm, appearance, contrast and lifecycle are optional (0 in older libraries).
	prewarm, appearance, contrast, lifecycle uintptr
	// The direct calls of <surface> producers and canvas text measuring (0 when absent).
	surfacePresent, surfaceTarget, glMakeCurrent, glProcAddress, glBegin, glEnd, measureText uintptr
	// macOS: the main thread's loop the window runs on (main_darwin.go); 0 elsewhere.
	mainClaim, mainLoop, mainQuit uintptr
}

func openLibrary(path string) (*library, error) {
	handle, err := dlopen(path)
	if err != nil {
		return nil, err
	}
	l := &library{}
	for _, s := range []struct {
		name string
		addr *uintptr
	}{
		{"tarve_abi_version", &l.abi}, {"tarve_start", &l.start}, {"tarve_send", &l.send},
		{"tarve_wait_event", &l.wait}, {"tarve_last_error", &l.lastError}, {"tarve_join", &l.join},
		{"tarve_bytes_put", &l.bytesPut}, {"tarve_bytes_release", &l.bytesRelease},
	} {
		if *s.addr, err = dlsym(handle, s.name); err != nil {
			return nil, err
		}
	}
	l.prewarm, _ = dlsym(handle, "tarve_prewarm")
	l.appearance, _ = dlsym(handle, "tarve_system_appearance")
	l.contrast, _ = dlsym(handle, "tarve_contrast")
	l.lifecycle, _ = dlsym(handle, "tarve_lifecycle")
	l.surfacePresent, _ = dlsym(handle, "tarve_surface_present")
	l.surfaceTarget, _ = dlsym(handle, "tarve_surface_target")
	l.glMakeCurrent, _ = dlsym(handle, "tarve_surface_gl_make_current")
	l.glProcAddress, _ = dlsym(handle, "tarve_surface_gl_proc_address_fn")
	l.glBegin, _ = dlsym(handle, "tarve_surface_gl_begin")
	l.glEnd, _ = dlsym(handle, "tarve_surface_gl_end")
	l.measureText, _ = dlsym(handle, "tarve_canvas_measure_text")
	l.mainClaim, _ = dlsym(handle, "tarve_main_claim")
	l.mainLoop, _ = dlsym(handle, "tarve_main_loop")
	l.mainQuit, _ = dlsym(handle, "tarve_main_quit")
	return l, nil
}

// nativeLibrary is the library an app's bridge loaded; nil for a bridge without one (tests).
func nativeLibrary(b nativeBridge) *library {
	switch v := b.(type) {
	case *lazyBridge[loaded]:
		if v.load() != nil {
			return nil
		}
		return v.lib
	case libBridge:
		return v.lib
	case windowBridge:
		return nativeLibrary(v.parent)
	}
	return nil
}

// systemAppearance is tarve_system_appearance's answer (the system's colour scheme, accent colour
// and contrast); from then on the window sends "systemAppearance" events. Nil without one.
func (l *library) systemAppearance() map[string]any {
	return l.askJSON(l.appearance)
}

// systemContrast is tarve_contrast's answer: the system's contrast settings (highContrast,
// forcedColors), read on a native thread since tarve_prewarm. Nil while the system asks for
// neither more contrast nor a palette.
func (l *library) systemContrast() map[string]any {
	return l.askJSON(l.contrast)
}

// lifecycleState is tarve_lifecycle's answer: "active", "inactive" or "background" (Android's
// activity; always "active" elsewhere). Empty without one.
func (l *library) lifecycleState() string {
	if l.lifecycle == 0 {
		return ""
	}
	r, _, _ := purego.SyscallN(l.lifecycle)
	if state := status(r); state >= 0 && int(state) < len(lifecycleStates) {
		return lifecycleStates[state]
	}
	return ""
}

// lifecycleStates are tarve_lifecycle's answers, by number.
var lifecycleStates = [...]string{"active", "inactive", "background"}

// askJSON is the JSON object an entry point writes into a buffer; nil when it is absent, fails or
// writes nothing.
func (l *library) askJSON(fn uintptr) map[string]any {
	if fn == 0 {
		return nil
	}
	buf := make([]byte, 1024)
	n := l.bytesCall(fn, buf)
	if n < -1 {
		buf = make([]byte, -n)
		n = l.bytesCall(fn, buf)
	}
	var answer map[string]any
	if n <= 0 || json.Unmarshal(buf[:n], &answer) != nil {
		return nil
	}
	return answer
}

func status(r uintptr) int32 { return int32(uint32(r)) }

func (l *library) bytesCall(fn uintptr, b []byte) int32 {
	var p uintptr
	if len(b) > 0 {
		p = uintptr(unsafe.Pointer(unsafe.SliceData(b)))
	}
	r, _, _ := purego.SyscallN(fn, p, uintptr(len(b)))
	runtime.KeepAlive(b)
	return status(r)
}

func (l *library) abiVersion() uint32 {
	r, _, _ := purego.SyscallN(l.abi)
	return uint32(r)
}

func (l *library) err() error {
	buf := make([]byte, 4096)
	if n := l.bytesCall(l.lastError, buf); n > 0 {
		return errors.New(string(buf[:n]))
	}
	return errors.New("tarve: native call failed")
}

func (l *library) call(fn uintptr, payload []byte) error {
	if l.bytesCall(fn, payload) != 0 {
		return l.err()
	}
	return nil
}

// waitEvent blocks until native queues an event; buf grows when an event is larger.
func (l *library) waitEvent(buf []byte) ([]byte, []byte, error) {
	for {
		switch n := l.bytesCall(l.wait, buf); {
		case n < -1:
			buf = make([]byte, -n)
		case n < 0:
			return buf, nil, l.err()
		default:
			return buf, buf[:n], nil
		}
	}
}

// putBytes copies b into native under a handle a document or command names in place of base64.
func (l *library) putBytes(b []byte) (uint32, error) {
	var p uintptr
	if len(b) > 0 {
		p = uintptr(unsafe.Pointer(unsafe.SliceData(b)))
	}
	r, _, _ := purego.SyscallN(l.bytesPut, p, uintptr(len(b)))
	runtime.KeepAlive(b)
	if handle := uint32(r); handle != 0 {
		return handle, nil
	}
	return 0, l.err()
}

func (l *library) releaseBytes(handle uint32) { purego.SyscallN(l.bytesRelease, uintptr(handle)) }

func (l *library) joinThread() error {
	r, _, _ := purego.SyscallN(l.join)
	if status(r) != 0 {
		return l.err()
	}
	return nil
}

// prewarmRenderer starts the GPU device on a native thread while Go builds the first document.
func (l *library) prewarmRenderer(renderer string) {
	if l.prewarm == 0 {
		return
	}
	code := uintptr(0)
	switch renderer {
	case "gpu":
		code = 1
	case "cpu":
		code = 2
	}
	purego.SyscallN(l.prewarm, code)
}
