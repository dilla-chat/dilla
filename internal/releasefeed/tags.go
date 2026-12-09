package releasefeed

import (
	"regexp"
	"strconv"
)

// serverLine reads a version's major and minor.
var serverLine = regexp.MustCompile(`^([0-9]+)\.([0-9]+)\.`)

// ServerTag is the release tag of server version (the tag without its prefix, as cmd/dillad's Version holds it). The
// release split (2026-12-09) moved the server's tags from v<version> to server-v<version> at 0.2.0: a version below
// 0.2.0 keeps the old v tag, so a 0.1.x release names the tag it was published under; 0.2.0 and later, and a version
// that does not parse, get server-v.
func ServerTag(version string) string {
	if m := serverLine.FindStringSubmatch(version); m != nil {
		major, err := strconv.ParseUint(m[1], 10, 64)
		minor, err2 := strconv.ParseUint(m[2], 10, 64)
		if err == nil && err2 == nil && major == 0 && minor < 2 {
			return "v" + version
		}
	}
	return "server-v" + version
}
