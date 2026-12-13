package testkit_test

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/dilla-chat/dilla/internal/testkit"
)

// Soundboard plan Task 11: the three wire-8 chaos scenarios (protocol/02 § Testkit scenario DSL) against a real
// instance with the production ACL and the in-process SFU: real communities, the assets group, asset references, a
// community voice call and its sound plays. A joiner while every other device is offline, a remove racing a play, and
// a kick during a call with a play in flight. The instance logs at debug level, so the log check of the plan (no id
// of these runs in the instance's output) reads everything it says.
func TestTheAssetsScenariosRunGreen(t *testing.T) {
	for _, name := range []string{
		"assets-joiner-offline.scn", "assets-remove-races-play.scn", "assets-kick-during-call.scn",
	} {
		t.Run(name, func(t *testing.T) {
			path := filepath.Join("..", "..", "testkit", "scenarios", name)
			if _, err := os.Stat(path); err != nil {
				t.Fatalf("scenario %s is missing: %v", name, err)
			}
			h := testkit.Start(t, testkit.Options{
				DataDir: t.TempDir(), ProductionACL: true, SFU: true, LogLevel: "debug",
			})
			t.Cleanup(h.Stop)
			result := h.Run(t, path)
			if result.Err != nil {
				t.Fatalf("%s failed: %v\nstdout:\n%s\nstderr:\n%s", result.Name, result.Err, result.Stdout, result.Stderr)
			}
			if result.Steps == 0 {
				t.Fatal("the scenario ran no steps")
			}
			t.Logf("%s", result.Stdout)
		})
	}
}
