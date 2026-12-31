package ds_test

import (
	"bytes"
	"errors"
	"log/slog"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/mlswasi"
)

// A stored state that the guest refuses for two keys that are one key is logged, without the key or the group; any other
// refusal is not.
func TestAStateWhoseKeysMeetIsLoggedWithoutItsKey(t *testing.T) {
	var out bytes.Buffer
	log := slog.New(slog.NewTextHandler(&out, nil))
	detail := "two stored keys are one key"
	ds.LogStateRefusalForTest(log, errors.Join(errors.New("import"), &mlswasi.ABIError{Code: mlswasi.CodeStateKeys, Detail: detail}))
	if !strings.Contains(out.String(), "level=ERROR") || !strings.Contains(out.String(), "cannot be loaded") || !strings.Contains(out.String(), "report it") {
		t.Fatalf("logged %q, want the error line", out.String())
	}
	if strings.Count(out.String(), "\n") != 1 || strings.Contains(out.String(), "=") && strings.Count(out.String(), "=") != 3 {
		t.Errorf("the line carries more than its time, level and message: %q", out.String())
	}
	out.Reset()
	for _, err := range []error{&mlswasi.ABIError{Code: "E_ABI_STATE"}, errors.New("other")} {
		ds.LogStateRefusalForTest(log, err)
	}
	if out.Len() != 0 {
		t.Errorf("another refusal was logged: %q", out.String())
	}
}
