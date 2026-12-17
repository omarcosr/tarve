//go:build !windows

package tarve

import "os"

// systemLocale is the POSIX locale JavaScript's default locale comes from (ICU reads LC_ALL,
// LC_MESSAGES, then LANG); "" for none.
func systemLocale() string {
	for _, key := range []string{"LC_ALL", "LC_MESSAGES", "LANG"} {
		if value := os.Getenv(key); value != "" {
			return value
		}
	}
	return ""
}
