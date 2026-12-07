package botstrings

// ReleaseRunning is the line the Bot posts once the server runs tag.
func ReleaseRunning(tag string) string {
	return "This server now runs " + tag
}

// ReleaseCut is the line that stands where a release's notes were cut to fit one message.
func ReleaseCut() string {
	return "The full notes are on the release page."
}
