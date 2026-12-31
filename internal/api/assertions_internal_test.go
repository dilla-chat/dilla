package api

import (
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/id"
)

// The session route asks for a new password before it spends a login, so no request gets here with an unspent backup code.
// If one ever does, it is no complete login.
func TestALoginWithAnUnspentBackupCodeIsNotComplete(t *testing.T) {
	a := NewAssertions(clock.NewFake(time.Unix(1_700_000_000, 0)), time.Minute)
	for _, held := range [][]byte{nil, {1}} {
		token := a.upgrade(assertion{userID: id.ID{1}, needs: needsCode, heldCode: held})
		if _, owes, ok := a.Spend(token); !ok || owes != (held != nil) {
			t.Errorf("a login that holds %x: owes %v, ok %v", held, owes, ok)
		}
	}
}
