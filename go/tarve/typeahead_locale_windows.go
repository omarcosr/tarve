//go:build windows

package tarve

import (
	"syscall"
	"unsafe"
)

var procGetUserDefaultLocaleName = syscall.NewLazyDLL("kernel32.dll").NewProc("GetUserDefaultLocaleName")

// systemLocale is the user's locale (tr-TR), which JavaScript's default locale comes from on
// Windows; "" when Windows does not say.
func systemLocale() string {
	var name [85]uint16 // LOCALE_NAME_MAX_LENGTH
	if n, _, _ := procGetUserDefaultLocaleName.Call(uintptr(unsafe.Pointer(&name[0])), uintptr(len(name))); n > 1 {
		return syscall.UTF16ToString(name[:n-1])
	}
	return ""
}
