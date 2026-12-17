package tarve

import (
	"sort"
	"strings"
	"sync"
	"unicode/utf8"
)

// TypeAheadEvent is text typed while Target (a control that is no text field) has focus, which
// reaches the nearest container with onTypeAhead: Query is everything typed with no pause over
// 500 ms, a space inside it included. A collection moves focus or its value to the next item
// Query names (TypeAheadMatch).
type TypeAheadEvent struct {
	Query  string
	Target string
}

// typeAheadTurkic tells whether the app's locale (the system's, as JavaScript's default locale)
// lowercases I to ı, as Turkish and Azerbaijani do; read once.
var typeAheadTurkic = sync.OnceValue(func() bool { return turkicLocale(systemLocale()) })

// turkicLocale tells whether a locale (tr-TR, az_AZ.UTF-8) is Turkish or Azerbaijani.
func turkicLocale(tag string) bool {
	language, _, _ := strings.Cut(strings.ToLower(tag), "-")
	language, _, _ = strings.Cut(language, "_")
	language, _, _ = strings.Cut(language, ".")
	return language == "tr" || language == "az"
}

// foldAt is what r, at byte i of text, folds to (its lower case, final sigma as sigma, its
// canonical decomposition less its marks), -1 when the fold drops it. In a Turkic locale I is ı,
// or i before a combining dot above.
func foldAt(text string, i int, r rune, turkic bool) rune {
	if r < 0x80 {
		if r == 'I' && turkic {
			if next, _ := utf8.DecodeRuneInString(text[i+1:]); next != 0x307 {
				return 'ı'
			}
		}
		if 'A' <= r && r <= 'Z' {
			return r + 0x20
		}
		return r
	}
	if i := sort.Search(len(foldRemoved), func(i int) bool { return foldRemoved[i].hi >= r }); i < len(foldRemoved) && foldRemoved[i].lo <= r {
		return -1
	}
	if i := sort.Search(len(foldTable), func(i int) bool { return foldTable[i].from >= r }); i < len(foldTable) && foldTable[i].from == r {
		return foldTable[i].to
	}
	return r
}

// compose is the one code point first and second compose into (NFC), and whether they do.
func compose(first, second rune) (rune, bool) {
	const sBase, lBase, vBase, tBase, vCount, tCount, sCount = 0xAC00, 0x1100, 0x1161, 0x11A7, 21, 28, 11172
	if l, v := first-lBase, second-vBase; 0 <= l && l < 19 && 0 <= v && v < vCount {
		return sBase + (l*vCount+v)*tCount, true
	}
	if s, t := first-sBase, second-tBase; 0 <= s && s < sCount && s%tCount == 0 && 0 < t && t < tCount {
		return first + t, true
	}
	i := sort.Search(len(foldCompose), func(i int) bool {
		c := foldCompose[i]
		return c.second > second || (c.second == second && c.first >= first)
	})
	if i < len(foldCompose) && foldCompose[i].first == first && foldCompose[i].second == second {
		return foldCompose[i].to, true
	}
	return 0, false
}

// foldName is a name as type-ahead compares it, as the TypeScript foldName folds it: lower case
// in the app's locale, final sigma as sigma, without diacritics ("Émile" and "emile" are the
// same), composed (NFC).
func foldName(text string, turkic bool) []rune {
	out := make([]rune, 0, len(text))
	for i, r := range text {
		if r = foldAt(text, i, r, turkic); r < 0 {
			continue
		}
		if n := len(out); n > 0 {
			if c, ok := compose(out[n-1], r); ok {
				out[n-1] = c
				continue
			}
		}
		out = append(out, r)
	}
	return out
}

// foldedHasPrefix tells whether name folded (foldName) starts with needle, folded and not empty,
// folding no more of name than that takes: a code point is final once the next one does not
// compose with it.
func foldedHasPrefix(name string, needle []rune, turkic bool) bool {
	k, last := -1, rune(0)
	for i, r := range name {
		if r = foldAt(name, i, r, turkic); r < 0 {
			continue
		}
		if k >= 0 {
			if c, ok := compose(last, r); ok {
				last = c
				continue
			}
			if last != needle[k] {
				return false
			}
			if k == len(needle)-1 {
				return true
			}
		}
		k, last = k+1, r
	}
	return k == len(needle)-1 && last == needle[k]
}

// TypeAheadMatch is the item a type-ahead query names (WAI-ARIA APG), of count items whose names
// label gives ("" for an item focus cannot reach, a disabled one): the next one from from (the item
// with focus or the value, -1 for none) whose name starts with query, ignoring case (in the app's
// locale) and diacritics, wrapping past the end. A query of one character, or of one character
// over and over, starts after from and so cycles through the items with that initial; a longer one
// starts at from, so the item it named stays while it still names it. -1 when none does.
func TypeAheadMatch(query string, count int, label func(int) string, from int) int {
	return typeAheadMatch(query, count, label, from, typeAheadTurkic())
}

func typeAheadMatch(query string, count int, label func(int) string, from int, turkic bool) int {
	needle := foldName(query, turkic)
	if len(needle) == 0 || count <= 0 {
		return -1
	}
	repeated := true
	for _, r := range needle {
		repeated = repeated && r == needle[0]
	}
	if repeated {
		needle = needle[:1]
	}
	start := 0
	if from >= 0 && from < count {
		start = from
		if repeated {
			start = from + 1
		}
	}
	for step := 0; step < count; step++ {
		index := (start + step) % count
		if name := label(index); name != "" && foldedHasPrefix(name, needle, turkic) {
			return index
		}
	}
	return -1
}
