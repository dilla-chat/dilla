package obs

import (
	"net/netip"
	"regexp"
	"strings"
)

// addrPattern finds what may be a network address: an IPv6 literal in brackets; one with an embedded IPv4, such as
// the IPv4-mapped ::ffff:203.0.113.7 netip prints; a plain IPv4 one; an IPv6 one with "::", leading groups included; or
// one with at least five groups. Each takes an optional %zone and port. The embedded-IPv4 form comes before plain IPv4,
// so no octet survives. A client's connection error, a pion ICE or DTLS error and net/http's own lines carry them.
// isAddr then refuses the matches that are only text.
var addrPattern = regexp.MustCompile(`\[[0-9a-fA-F:.]*:[0-9a-fA-F:.]*(?:%[\w.]+)?\](?::\d{1,5})?` +
	`|(?:[0-9a-fA-F]{0,4}:){2,6}(?:\d{1,3}\.){3}\d{1,3}(?:%[\w.]+)?(?::\d{1,5})?` +
	`|(?:\d{1,3}\.){3}\d{1,3}(?::\d{1,5})?` +
	`|(?:[0-9a-fA-F]{1,4}(?::[0-9a-fA-F]{1,4})*)?::(?:[0-9a-fA-F]{1,4}(?::[0-9a-fA-F]{1,4})*)?(?:%[\w.]+)?` +
	`|(?:[0-9a-fA-F]{1,4}:){4,7}[0-9a-fA-F]{1,4}(?:%[\w.]+)?`)

const (
	maskedAddr = "[addr]"
	// longHex is the shortest run of hex characters taken for an identifier or a digest: an id's 32.
	longHex = 32
)

// MaskAddrs replaces every IPv4 and IPv6 address in s, with its port and zone, by [addr]. A version (0.5.4), a duration,
// a clock time (10:22:31) and a Rust or C++ path (std::io) are not addresses and stay. A version of four numbers
// (1.2.3.4) cannot be told from an address and is masked.
func MaskAddrs(s string) string {
	if addr, _ := suspects(s); !addr {
		return s
	}
	var b strings.Builder
	kept := 0 // s[:kept] is in b already
	for from := 0; from < len(s); {
		loc := addrPattern.FindStringIndex(s[from:])
		if loc == nil {
			break
		}
		start, end := from+loc[0], from+loc[1]
		if !isAddr(s, start, end) {
			if from = end; s[start] == '[' {
				from = start + 1 // what the brackets hold may still contain one
			}
			continue
		}
		for end < len(s) && s[end] >= '0' && s[end] <= '9' {
			end++ // the rest of a port written after a bare IPv6 address
		}
		b.WriteString(s[kept:start])
		b.WriteString(maskedAddr)
		kept, from = end, end
	}
	if kept == 0 {
		return s
	}
	b.WriteString(s[kept:])
	return b.String()
}

// isAddr tells an address from text addrPattern also matches: "[10:22:31]", or the "e::def" of core::default.
func isAddr(s string, start, end int) bool {
	m := s[start:end]
	if m[0] == '[' {
		_, err := netip.ParseAddr(m[1:strings.IndexByte(m, ']')])
		return err == nil
	}
	if !strings.Contains(m, "::") || strings.Contains(m, ".") {
		return true
	}
	groups := strings.FieldsFunc(m, func(r rune) bool { return r == ':' })
	if len(groups) == 0 {
		return false // a bare "::" names nobody
	}
	inWord := (start > 0 && isWord(s[start-1])) || (end < len(s) && isWord(s[end]))
	return !inWord || len(groups) >= 3
}

func isWord(c byte) bool {
	return c == '_' || c >= '0' && c <= '9' || c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z'
}

func isHex(c byte) bool {
	return c >= '0' && c <= '9' || c >= 'a' && c <= 'f' || c >= 'A' && c <= 'F'
}

// suspects is the one pass every logged string takes. It answers whether s can hold an address (three dots between
// digits, "::", or four colons, within one run of address characters) and whether it holds a long run of hex. Almost
// no ordinary string does, so the pattern does not run for them.
func suspects(s string) (addr, hex bool) {
	dots, colons, run := 0, 0, 0
	for i := 0; i < len(s); i++ {
		switch c := s[i]; {
		case isHex(c):
			if run++; run >= longHex {
				hex = true
			}
			continue
		case c == '.':
			if run > 0 && i+1 < len(s) && s[i+1] >= '0' && s[i+1] <= '9' {
				if dots++; dots >= 3 {
					addr = true
				}
			}
		case c == ':':
			if colons++; colons >= 4 || i > 0 && s[i-1] == ':' {
				addr = true
			}
		default:
			dots, colons = 0, 0
		}
		run = 0
	}
	return addr, hex
}

// scrub is what the redactor does to every string it can read: addresses are masked, and a run of 32 or more hex
// characters (an id in its written form, a digest) keeps its first eight, as every *_id does.
func scrub(s string) string {
	addr, hex := suspects(s)
	if addr {
		s = MaskAddrs(s)
	}
	if hex {
		s = cutHex(s)
	}
	return s
}

func cutHex(s string) string {
	var b strings.Builder
	for i := 0; i < len(s); {
		j := i
		for j < len(s) && isHex(s[j]) {
			j++
		}
		switch {
		case j-i >= longHex:
			b.WriteString(s[i : i+8])
		case j == i:
			j++
			b.WriteByte(s[i])
		default:
			b.WriteString(s[i:j])
		}
		i = j
	}
	return b.String()
}
