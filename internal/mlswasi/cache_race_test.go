package mlswasi

import (
	"os"
	"os/exec"
	"sync"
	"testing"
)

// The first compilation cache in a process fills wazero's version variable, unlocked inside wazero v1.12.0. A
// fresh process (this test binary re-run) has an empty variable, so eight caches built at once race on it unless
// newCompilationCache serialises them; under -race that race fails the child.
func TestCachesBuiltAtOnceInAFreshProcessDoNotRace(t *testing.T) {
	if os.Getenv("DILLA_MLSWASI_CACHE_CHILD") == "1" {
		dir := t.TempDir()
		var wg sync.WaitGroup
		for range 8 {
			wg.Go(func() {
				if _, err := newCompilationCache(dir); err != nil {
					t.Error(err)
				}
			})
		}
		wg.Wait()
		return
	}
	cmd := exec.CommandContext(t.Context(), os.Args[0], "-test.run=^TestCachesBuiltAtOnceInAFreshProcessDoNotRace$", "-test.count=1")
	cmd.Env = append(os.Environ(), "DILLA_MLSWASI_CACHE_CHILD=1")
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("the fresh process failed: %v\n%s", err, out)
	}
}
