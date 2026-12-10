// Package rustpeer builds the Rust MLS peer fixture for Go integration tests. Only _test.go files import it.
package rustpeer

import (
	"bufio"
	"bytes"
	"encoding/json"
	"os/exec"
	"testing"
)

const stderrTail = 4000

// BuildFixture compiles the native_bot_group_peer_fixture test binary and returns its executable path. The build
// is bound only by the test's context: it may wait for cargo's target-dir build lock and compile dilla-core, so
// callers run it before starting any startup deadline. Running the returned binary directly avoids a second
// cargo invocation, which would take the build lock again for its freshness check.
// Diagnostics are rendered to stderr (json-render-diagnostics) so a failed compile shows them; artifacts stay on stdout.
func BuildFixture(t testing.TB, repoRoot string) string {
	t.Helper()
	cmd := exec.CommandContext(t.Context(), "cargo", "test", "-p", "dilla-core", "--test", "native_bot_group_peer_fixture", "--no-run", "--locked", "--message-format=json-render-diagnostics")
	cmd.Dir = repoRoot
	var stdout, stderr bytes.Buffer
	cmd.Stdout, cmd.Stderr = &stdout, &stderr
	if err := cmd.Run(); err != nil {
		t.Fatalf("build Rust peer fixture: %v\n%s", err, tail(stderr.Bytes()))
	}
	var executable string
	scanner := bufio.NewScanner(&stdout)
	scanner.Buffer(make([]byte, 0, 1<<20), 64<<20)
	for scanner.Scan() {
		var line struct {
			Reason string `json:"reason"`
			Target struct {
				Name string `json:"name"`
			} `json:"target"`
			Executable *string `json:"executable"`
		}
		if json.Unmarshal(scanner.Bytes(), &line) != nil {
			continue
		}
		if line.Reason == "compiler-artifact" && line.Target.Name == "native_bot_group_peer_fixture" && line.Executable != nil {
			executable = *line.Executable
		}
	}
	if err := scanner.Err(); err != nil {
		t.Fatalf("read cargo output: %v", err)
	}
	if executable == "" {
		t.Fatalf("cargo built no native_bot_group_peer_fixture executable\n%s", tail(stderr.Bytes()))
	}
	return executable
}

func tail(b []byte) []byte {
	if len(b) > stderrTail {
		return b[len(b)-stderrTail:]
	}
	return b
}
