package client

import (
	"context"
	"errors"
	"net/http"
	"strings"
	"testing"
	"time"
)

// A history envelope (upload class 2, Part C wave 4; protocol/02 § Upload class) is a row of a Bot channel's group as
// soon as a member shares history with a newcomer there, as the releases channel's owner does (releases plan, Task 21).
// The page reads it like the native helper does; a class above 2 is still refused.
func TestAGroupPageReadsAHistoryEnvelopeRow(t *testing.T) {
	for _, tc := range []struct {
		class uint64
		ok    bool
	}{{0, true}, {1, true}, {2, true}, {3, false}} {
		row := []any{uint64(1), uint64(0), testID(2), nil, nil, make([]byte, 32), uint64(100), uint64(0), tc.class}
		c := newTestClient(t, func(w http.ResponseWriter, r *http.Request) {
			switch {
			case r.URL.Path == "/v1/instance":
				reply(w, 200, discovery(testID(99)))
			case strings.HasSuffix(r.URL.Path, "/messages"):
				reply(w, 200, []any{row})
			default:
				reply(w, 404, []any{"E_NOT_FOUND", "", nil})
			}
		}, time.Second)
		s, _ := c.Session("device")
		page, err := s.GroupPage(context.Background(), testID(7), "messages", 0, 10)
		if tc.ok && (err != nil || len(page.Rows) != 1) {
			t.Fatalf("class %d: page=%v err=%v", tc.class, page, err)
		}
		if !tc.ok && !errors.Is(err, ErrProtocol) {
			t.Fatalf("class %d: err=%v, want ErrProtocol", tc.class, err)
		}
	}
}
