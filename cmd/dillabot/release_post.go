//go:build linux

package main

// The releases channel (Task 18): the Bot posts what dillad hands it as feed kind 12 (feed.go) into the community's
// releases channel, and confirms each post once it is sent.
//
// Each post is an episode in state area 8 under releaseStatePrefix, keyed by its operation id (the community, channel,
// tag and event). It is written before the send, holding the text, the reply and the time, so a repeat of the post (a
// restart, a replay by dillad) sends the same immutable attempt: the coordinator finds the server's receipt and posts
// nothing again. Its value is the canonical CBOR array
//
//	[status (0 frozen, 1 sent, 2 given up), message_id|null, original_now, reply_to|null, text, attempt]
//
// where attempt counts the attempts the server closed without accepting (a closed one moves the post to a successor
// that names it, up to releaseMaxAttempts) and message_id is the post's message id when the Bot sealed it. A crash between the send and the write that records
// it leaves the id unknown (null): a running post then carries the notes itself instead of replying.
//
// The Bot confirms to dillad only after the post is sent and recorded; a post refused (not a Bot channel, the group not
// joined yet, busy) stays unconfirmed and is tried again. A post given up (status 2) is confirmed to dillad as given
// up instead (ruling R11), so dillad retires it. Logs carry outcomes only: never an id, a URL or a text.

import (
	"context"
	"crypto/sha256"
	"encoding/binary"
	"errors"
	"net/url"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/service"
	botstrings "github.com/dilla-chat/dilla/internal/bot/strings"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// maxReleaseBody is the longest release post: what a Bot-authored message may carry (native groups.go).
const maxReleaseBody = service.MaxReleaseText

const (
	releaseStateArea   uint64 = 8
	releaseStatePrefix        = "dilla.bot.releases.v1/"
	releaseFrozen      uint64 = 0
	releaseSent        uint64 = 1
	releaseFailed      uint64 = 2
	// releaseMaxAttempts bounds the attempts of one post, as the welcome worker bounds its own.
	releaseMaxAttempts        = 8
	releaseRunningKind uint64 = 1 // event: 0 published, 1 running
)

// releaseEvent is a kind 12: one release post dillad owes the channel. Event is 0 published or 1 running, Kind is 0
// server or 1 desktop. A running post whose tag dillad's feed does not list has an empty Title and Body.
type releaseEvent struct {
	Community, Channel id.ID
	Event, Kind        uint64
	Tag, Title, Body   string
	Snapshot           bool
}

// releaseOperationID names one post: SHA-256("dilla.bot.release.v1\x00" || community || channel || tag || 0x00 ||
// event)[:16], the event as 8 big-endian bytes.
func releaseOperationID(community, channel id.ID, tag string, event uint64) id.ID {
	var n [8]byte
	binary.BigEndian.PutUint64(n[:], event)
	h := sha256.New()
	h.Write([]byte("dilla.bot.release.v1\x00"))
	h.Write(community[:])
	h.Write(channel[:])
	h.Write([]byte(tag))
	h.Write([]byte{0})
	h.Write(n[:])
	var out id.ID
	copy(out[:], h.Sum(nil)[:id.Size])
	return out
}

// releaseDefang makes release text inert: it pings no member, role or everyone, and carries no marker a client draws a
// card from.
func releaseDefang(s string) string {
	return service.DefangMarkers(webhookMentions(s, false))
}

// releaseText is a release's head and notes, defanged: "# {title}\n\n{body}". The release-page link is not part of it;
// fitRelease appends it, once.
func releaseText(e releaseEvent) string {
	title, body := releaseDefang(e.Title), releaseDefang(e.Body)
	switch {
	case title == "":
		return body
	case body == "":
		return "# " + title
	}
	return "# " + title + "\n\n" + body
}

// releaseFooter is the release-page link, set apart by a blank line.
func releaseFooter(tag string) string {
	return "\n\n[Release page](https://github.com/dilla-chat/dilla/releases/tag/" + url.PathEscape(tag) + ")"
}

// fitRelease is text followed by footer when they fit one post. Otherwise text is cut at the last line break that
// leaves room for the rest, a code fence the cut left open is closed, and ReleaseCut and the footer follow. With no
// line break to cut at, the cut is at a rune boundary.
func fitRelease(text, footer string) string {
	if len(text)+len(footer) <= maxReleaseBody {
		return text + footer
	}
	cutLine := "\n\n" + botstrings.ReleaseCut()
	budget := max(maxReleaseBody-len(footer)-len(cutLine)-maxFenceCloser, 0)
	budget = min(budget, len(text))
	head := text[:budget]
	switch i := strings.LastIndexByte(head, '\n'); {
	case budget < len(text) && text[budget] == '\n':
		// the line ends exactly at the budget: keep it whole
	case i >= 0:
		head = head[:i]
	default:
		for budget > 0 && budget < len(text) && !utf8.RuneStart(text[budget]) {
			budget--
		}
		head = text[:budget]
	}
	head = strings.TrimRight(head, " \t\n")
	if head == "" {
		return strings.TrimPrefix(cutLine, "\n\n") + footer
	}
	return head + openFence(head) + cutLine + footer
}

// maxFenceRun is the longest fence run openFence recognises; maxFenceCloser is the room fitRelease keeps for the
// closer it may add ("\n" and a full run).
const (
	maxFenceRun    = 32
	maxFenceCloser = 1 + maxFenceRun
)

// fenceLine reads a line as a fence (CommonMark): at most three spaces of indent, then a run of at least three
// backticks or tildes. rest is what follows the run.
func fenceLine(line string) (char byte, run int, rest string, ok bool) {
	trimmed := strings.TrimLeft(line, " ")
	if len(line)-len(trimmed) > 3 || len(trimmed) < 3 || (trimmed[0] != '`' && trimmed[0] != '~') {
		return 0, 0, "", false
	}
	char = trimmed[0]
	for run < len(trimmed) && trimmed[run] == char {
		run++
	}
	if run < 3 || run > maxFenceRun {
		return 0, 0, "", false
	}
	return char, run, trimmed[run:], true
}

// openFence is the line that closes the fenced code block text ends inside ("\n" and the fence's run), or "" when
// text ends outside one. A fence closes only with the same character and at least as long a run, and a backtick fence's
// opening line may not carry a backtick after its run (so a ```x``` line is code in a line, not a fence).
func openFence(text string) string {
	var char byte
	var length int
	for _, line := range strings.Split(text, "\n") {
		c, run, rest, ok := fenceLine(line)
		switch {
		case !ok:
		case length == 0:
			if c != '`' || !strings.Contains(rest, "`") {
				char, length = c, run
			}
		case c == char && run >= length && strings.TrimSpace(rest) == "":
			length = 0
		}
	}
	if length == 0 {
		return ""
	}
	return "\n" + strings.Repeat(string(char), length)
}

// releaseSender is service.ReleaseSender as the poster uses it.
type releaseSender interface {
	Send(context.Context, service.ReleaseSendRequest) (service.ReleaseSendResult, error)
}

// releaseConfirmer is client.Session's confirm route, with its two outcomes: posted, or given up (ruling R11).
type releaseConfirmer interface {
	ConfirmReleasePost(ctx context.Context, community, channel id.ID, tag string, event uint64) error
	GiveUpReleasePost(ctx context.Context, community, channel id.ID, tag string, event uint64) error
}

// releaseStore is the helper's state, as native.Client serves it.
type releaseStore interface {
	StateGet(context.Context, uint64, []byte) (native.StateValue, error)
	StateTransaction(context.Context, id.ID, []native.StateChange) ([]uint64, error)
}

// newReleaseHandler is the feed's release handler for one installation: the post, then the confirmation. The send goes
// through the same coordinator as every Bot post (the native outbox keeps its ciphertext), and a channel that is not a
// Bot channel, or whose group the Bot has not joined, refuses before anything is sealed.
func newReleaseHandler(n *native.Client, session *client.Session, authority *client.Client, community id.ID) (func(context.Context, releaseEvent) error, error) {
	if n == nil || session == nil || authority == nil || community.IsZero() {
		return nil, errors.New("missing release runtime dependency")
	}
	sender := service.ReleaseSender{Native: n, Authority: authority, Session: session, Community: community,
		Destination: service.WelcomeDestinationResolver{Session: session, Native: n, Feature: "releases"}}
	poster := newReleasePoster(community, n, sender, session, time.Now)
	return poster.post, nil
}

// releasePoster posts release events one at a time (the feed serializes its runs).
type releasePoster struct {
	community id.ID
	store     releaseStore
	sender    releaseSender
	confirm   releaseConfirmer
	now       func() time.Time
}

func newReleasePoster(community id.ID, store releaseStore, sender releaseSender, confirm releaseConfirmer, now func() time.Time) *releasePoster {
	return &releasePoster{community: community, store: store, sender: sender, confirm: confirm, now: now}
}

type releaseEpisode struct {
	revision    uint64
	status      uint64
	message     *id.ID
	originalNow uint64
	reply       *id.ID
	text        string
	// attempt is how many attempts the server closed without accepting: the attempt the next send uses.
	attempt uint32
}

var errReleaseEpisode = errors.New("release episode is malformed")

// errReleaseGaveUp is a post that can never be sent: every attempt was closed, or its receipt is unknown after a
// restore. dillad has been told it was given up (R11), so it retires the post and lets the running post held behind it
// go, and the feed drops it from its queue.
var errReleaseGaveUp = errors.New("release post given up")

func releaseKey(op id.ID) []byte { return []byte(releaseStatePrefix + op.String()) }

func (p *releasePoster) load(ctx context.Context, op id.ID) (releaseEpisode, bool, error) {
	v, err := p.store.StateGet(ctx, releaseStateArea, releaseKey(op))
	if err != nil {
		return releaseEpisode{}, false, err
	}
	if v.Revision == 0 || v.Tombstone || v.Value == nil {
		return releaseEpisode{revision: v.Revision}, false, nil
	}
	var row []any
	if cborx.Unmarshal(v.Value, &row) != nil || len(row) != 6 {
		return releaseEpisode{}, false, errReleaseEpisode
	}
	attempt, ok6 := row[5].(uint64)
	status, ok1 := row[0].(uint64)
	now, ok2 := row[2].(uint64)
	text, ok3 := row[4].(string)
	message, ok4 := optionalID(row[1])
	reply, ok5 := optionalID(row[3])
	if !ok1 || !ok2 || !ok3 || !ok4 || !ok5 || !ok6 || status > releaseFailed || attempt > releaseMaxAttempts {
		return releaseEpisode{}, false, errReleaseEpisode
	}
	return releaseEpisode{revision: v.Revision, status: status, message: message, originalNow: now, reply: reply, text: text, attempt: uint32(attempt)}, true, nil
}

func optionalID(v any) (*id.ID, bool) {
	if v == nil {
		return nil, true
	}
	b, ok := v.([]byte)
	if !ok || len(b) != id.Size {
		return nil, false
	}
	var out id.ID
	copy(out[:], b)
	return &out, true
}

func (p *releasePoster) write(ctx context.Context, op id.ID, ep releaseEpisode, expected uint64) (uint64, error) {
	var message, reply any
	if ep.message != nil {
		message = append([]byte(nil), ep.message[:]...)
	}
	if ep.reply != nil {
		reply = append([]byte(nil), ep.reply[:]...)
	}
	value, err := cborx.Marshal([]any{ep.status, message, ep.originalNow, reply, ep.text, uint64(ep.attempt)})
	if err != nil {
		return 0, err
	}
	revisions, err := p.store.StateTransaction(ctx, id.New(), []native.StateChange{{Area: releaseStateArea, Key: releaseKey(op), ExpectedRevision: expected, Value: value}})
	if err != nil {
		return 0, err
	}
	if len(revisions) != 1 {
		return 0, errReleaseEpisode
	}
	return revisions[0], nil
}

// compose decides what a post says and what it answers, once: the choice is then kept in the episode.
func (p *releasePoster) compose(ctx context.Context, ev releaseEvent) (text string, reply *id.ID, err error) {
	footer := releaseFooter(ev.Tag)
	notes := releaseText(ev)
	if ev.Event != releaseRunningKind {
		if notes == "" {
			return strings.TrimPrefix(footer, "\n\n"), nil, nil
		}
		return fitRelease(notes, footer), nil, nil
	}
	running := releaseDefang(botstrings.ReleaseRunning(ev.Tag))
	// The upgrade line answers the publish post when the Bot made it and knows its id.
	published, found, err := p.load(ctx, releaseOperationID(ev.Community, ev.Channel, ev.Tag, 0))
	if err != nil && !errors.Is(err, errReleaseEpisode) {
		return "", nil, err
	}
	if found && published.status == releaseSent {
		// The notes are already in the channel. Without the id (a replay that only found the receipt) the line stands
		// alone rather than repeating them.
		return running, published.message, nil
	}
	if notes == "" {
		return running, nil, nil
	}
	return fitRelease(running+"\n\n"+notes, footer), nil, nil
}

// post sends ev and confirms it. It returns nil once dillad has the confirmation, and an error while the post is still
// owed (the caller tries it again).
func (p *releasePoster) post(ctx context.Context, ev releaseEvent) error {
	if ev.Community != p.community || ev.Channel.IsZero() || ev.Tag == "" {
		return errors.New("release event is not for this community")
	}
	op := releaseOperationID(ev.Community, ev.Channel, ev.Tag, ev.Event)
	ep, found, err := p.load(ctx, op)
	if err != nil {
		return err
	}
	if !found {
		text, reply, err := p.compose(ctx, ev)
		if err != nil {
			return err
		}
		// A tombstone's revision is the one the new row must replace.
		ep = releaseEpisode{revision: ep.revision, status: releaseFrozen, originalNow: uint64(max(p.now().Unix(), 1)), reply: reply, text: text}
		if ep.revision, err = p.write(ctx, op, ep, ep.revision); err != nil {
			return err
		}
	}
	if ep.status == releaseFailed {
		return p.giveUp(ctx, ev)
	}
	if ep.status == releaseFrozen {
		sent, err := p.sender.Send(ctx, service.ReleaseSendRequest{OperationID: op, Channel: ev.Channel, Text: ep.text, ReplyTo: ep.reply, Attempt: ep.attempt, OriginalNow: ep.originalNow})
		switch {
		case errors.Is(err, service.ErrReleaseNotAccepted):
			// The server closed this attempt (a lost POST): repeating it can only be closed again, so the episode moves
			// to a successor that names it, up to releaseMaxAttempts (the welcome worker's bound).
			ep.attempt++
			if ep.attempt >= releaseMaxAttempts {
				ep.status = releaseFailed
			}
			if _, werr := p.write(ctx, op, ep, ep.revision); werr != nil {
				return werr
			}
			if ep.status == releaseFailed {
				return p.giveUp(ctx, ev)
			}
			return err
		case errors.Is(err, service.ErrSendTerminal):
			// Unknown after a restore: no successor can follow it.
			ep.status = releaseFailed
			if _, werr := p.write(ctx, op, ep, ep.revision); werr != nil {
				return werr
			}
			return p.giveUp(ctx, ev)
		case err != nil:
			return err
		}
		ep.status = releaseSent
		if !sent.MessageID.IsZero() {
			message := sent.MessageID
			ep.message = &message
		}
		if _, err = p.write(ctx, op, ep, ep.revision); err != nil {
			return err
		}
	}
	return p.confirm.ConfirmReleasePost(ctx, ev.Community, ev.Channel, ev.Tag, ev.Event)
}

// giveUp tells dillad a stored given-up post was given up (R11) and answers errReleaseGaveUp once it has, or the
// error while it has not: the post then stays owed, and the next run tells dillad again without sending anything.
func (p *releasePoster) giveUp(ctx context.Context, ev releaseEvent) error {
	if err := p.confirm.GiveUpReleasePost(ctx, ev.Community, ev.Channel, ev.Tag, ev.Event); err != nil {
		return err
	}
	return errReleaseGaveUp
}
