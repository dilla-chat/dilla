package api_test

import (
	"bytes"
	"log/slog"
	"net/http"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

func TestHumanWarningRequiresModeratorAndReturnsAcceptedAction(t *testing.T) {
	e, cid, ownerTok := channelEnv(t)
	api.NewMemberWarnings(e.Repo, e.Clk, slog.New(slog.DiscardHandler)).Register(e.Mux)
	target, targetTok := e.NewUser("warning-target")
	joinCommunity(t, e, cid, targetTok)
	path := "/v1/communities/" + cid.String() + "/members/" + target.String() + "/warning"
	requestID := id.New()
	if status, _ := e.Do(http.MethodPost, path, targetTok, []any{requestID}); status != http.StatusForbidden {
		t.Fatalf("member warning POST = %d, want forbidden", status)
	}
	status, body := e.Do(http.MethodPost, path, ownerTok, []any{requestID})
	if status != http.StatusOK {
		t.Fatalf("owner warning POST = %d (%x), want 200", status, body)
	}
	var receipt []any
	if err := cborx.Unmarshal(body, &receipt); err != nil || len(receipt) != 4 {
		t.Fatal(err)
	}
	request, rok := receipt[0].([]byte)
	action, aok := receipt[1].([]byte)
	revision, vok := receipt[2].(uint64)
	accepted, tok := receipt[3].(uint64)
	if !rok || !aok || !vok || !tok || string(request) != string(requestID[:]) || len(action) != 16 || revision == 0 || accepted == 0 {
		t.Fatalf("warning receipt = %#v", receipt)
	}
	status, retryBody := e.Do(http.MethodPost, path, ownerTok, []any{requestID})
	var retry []any
	if status != http.StatusOK || cborx.Unmarshal(retryBody, &retry) != nil || len(retry) != 4 || retry[1] == nil || string(retry[1].([]byte)) != string(action) || retry[2] != revision || retry[3] != accepted {
		t.Fatalf("identical warning retry = %d %#v", status, retry)
	}
	page, err := e.Repo.ListBotStructuralEvents(t.Context(), cid, 0, 10)
	if err != nil || len(page.Events) < 1 {
		t.Fatalf("warning events = %d, %v", len(page.Events), err)
	}
	var actionID id.ID
	copy(actionID[:], action)
	var event protocol.Event
	for _, candidate := range page.Events {
		if candidate.ID == actionID {
			event = candidate
			break
		}
	}
	if event.Kind != protocol.EventModeration || event.ID != actionID || event.Sequence != revision || len(event.Data) != 9 {
		t.Fatalf("warning event = %+v", event)
	}
	rows, err := e.Repo.ListAudit(t.Context(), 0, 20)
	count := 0
	for _, row := range rows {
		if row.Action == "member.warn" {
			count++
		}
	}
	if err != nil || count != 1 {
		t.Fatalf("warning audit count = %d, %v; rows=%+v", count, err, rows)
	}
	other, otherToken := e.NewUser("warning-other")
	joinCommunity(t, e, cid, otherToken)
	otherPath := "/v1/communities/" + cid.String() + "/members/" + other.String() + "/warning"
	if status, _ := e.Do(http.MethodPost, otherPath, ownerTok, []any{requestID}); status != http.StatusConflict {
		t.Fatalf("reused request id for a different target = %d, want conflict", status)
	}
}

func TestHumanWarningCannotTargetEqualOrHigherRole(t *testing.T) {
	e, cid, ownerTok := channelEnv(t)
	api.NewMemberWarnings(e.Repo, e.Clk, slog.New(slog.DiscardHandler)).Register(e.Mux)
	api.NewRoles(e.Repo, e.Clk, "dilla.example", slog.New(slog.DiscardHandler)).Register(e.Mux)
	moderator, modTok := e.NewUser("warning-mod")
	joinCommunity(t, e, cid, modTok)
	target, targetTok := e.NewUser("warning-peer")
	joinCommunity(t, e, cid, targetTok)
	role := createRole(t, e, cid, ownerTok, "peer-moderators", 5, api.PermModerateMembers)
	grant(t, e, cid, ownerTok, moderator, role, http.StatusNoContent)
	grant(t, e, cid, ownerTok, target, role, http.StatusNoContent)
	path := "/v1/communities/" + cid.String() + "/members/" + target.String() + "/warning"
	if status, _ := e.Do(http.MethodPost, path, modTok, []any{id.New()}); status != http.StatusForbidden {
		t.Fatalf("equal rank warning POST = %d, want forbidden", status)
	}
}

// A retry whose first answer was lost gets the receipt that request made, whatever permission the moderator lost since: a
// 403 means that the request recorded nothing, so the client may drop its case. (The permission is looked at first for a
// request without a receipt of its own, also when the id is another member's.)
func TestHumanWarningRetryIsAnsweredBeforeThePermission(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		e, cid, ownerTok := channelEnvOn(t, repo)
		api.NewMemberWarnings(e.Repo, e.Clk, slog.New(slog.DiscardHandler)).Register(e.Mux)
		api.NewRoles(e.Repo, e.Clk, "dilla.example", slog.New(slog.DiscardHandler)).Register(e.Mux)
		moderator, modTok := e.NewUser("warning-mod")
		joinCommunity(t, e, cid, modTok)
		target, targetTok := e.NewUser("warning-target")
		joinCommunity(t, e, cid, targetTok)
		role := createRole(t, e, cid, ownerTok, "moderators", 5, api.PermModerateMembers)
		grant(t, e, cid, ownerTok, moderator, role, http.StatusNoContent)
		path := "/v1/communities/" + cid.String() + "/members/" + target.String() + "/warning"
		request := id.New()
		status, first := e.Do(http.MethodPost, path, modTok, []any{request})
		if status != http.StatusOK {
			t.Fatalf("warning POST = %d (%x), want 200", status, first)
		}
		rolePath := "/v1/communities/" + cid.String() + "/members/" + moderator.String() + "/roles/" + role.String()
		if status, body := e.Do(http.MethodDelete, rolePath, ownerTok, nil); status != http.StatusNoContent {
			t.Fatalf("role DELETE = %d (%x), want 204", status, body)
		}
		if status, again := e.Do(http.MethodPost, path, modTok, []any{request}); status != http.StatusOK || !bytes.Equal(again, first) {
			t.Fatalf("retry without the permission = %d (%x), want the first receipt %x", status, again, first)
		}
		if status, _ := e.Do(http.MethodPost, path, modTok, []any{id.New()}); status != http.StatusForbidden {
			t.Fatalf("new warning without the permission = %d, want forbidden", status)
		}
		if status, _ := e.Do(http.MethodPost, path, targetTok, []any{request}); status != http.StatusForbidden {
			t.Fatalf("another member's request id = %d, want forbidden", status)
		}
	})
}

// A 500 of the warning route leaves a line that says what failed, and names nobody.
func TestAWarningsStoreFaultIsLogged(t *testing.T) {
	onEachEngine(t, func(t *testing.T, repo store.Repository) {
		logs, fault := &bytes.Buffer{}, &storeFault{}
		e, cid, ownerTok := channelEnvOn(t, faultyStore{repo, fault})
		api.NewMemberWarnings(e.Repo, e.Clk, slog.New(slog.NewTextHandler(logs, nil))).Register(e.Mux)
		target, targetTok := e.NewUser("warning-target")
		joinCommunity(t, e, cid, targetTok)
		path := "/v1/communities/" + cid.String() + "/members/" + target.String() + "/warning"
		for what, f := range map[string]storeFault{
			"the caller's membership": {read: "membership"},
			"the prior warning":       {read: "warning"},
		} {
			logs.Reset()
			*fault = f
			status, body := e.Do(http.MethodPost, path, ownerTok, []any{id.New()})
			*fault = storeFault{}
			if line := logs.String(); status != http.StatusInternalServerError || !strings.Contains(line, errStoreFault.Error()) || strings.Contains(line, target.String()) || strings.Contains(line, cid.String()) {
				t.Errorf("a warning while the store cannot read %s = %d (%x), log %q; want 500 and a line with the cause and no id", what, status, body, line)
			}
		}
		// A refusal is not logged.
		logs.Reset()
		if status, _ := e.Do(http.MethodPost, path, targetTok, []any{id.New()}); status != http.StatusForbidden || logs.Len() != 0 {
			t.Errorf("a refused warning = %d, log %q; want 403 and no line", status, logs.String())
		}
	})
}
