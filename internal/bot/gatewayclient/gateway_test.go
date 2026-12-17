package gatewayclient

import (
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/cborx"
)

func TestDecodeServerFrameValidatesOpcodeShapeAndScope(t *testing.T) {
	instance := make([]byte, 16)
	instance[0] = 1
	validHello, err := cborx.Marshal([]any{uint64(OpHello), uint64(0), nil, []any{
		[]any{uint64(7)}, []any{uint64(1)}, []any{uint64(1)}, uint64(30000), uint64(131584), instance, uint64(1), uint64(300), uint64(300),
	}})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := DecodeServerFrame(validHello, MaxGatewayFrameBytes); err != nil {
		t.Fatalf("valid hello rejected: %v", err)
	}
	// dillad's hello has nine elements; a tenth array element is tolerated, anything else refused.
	classes := []any{[]any{uint64(0), []any{uint64(0), uint64(1), uint64(2)}}, []any{uint64(1), []any{uint64(3), uint64(4)}}}
	for _, c := range []struct {
		name  string
		tenth any
		ok    bool
	}{{"upload_classes", classes, true}, {"a text tenth element", "x", false}} {
		raw, err := cborx.Marshal([]any{uint64(OpHello), uint64(0), nil, []any{
			[]any{uint64(10)}, []any{uint64(1)}, []any{uint64(1)}, uint64(30000), uint64(131584), instance, uint64(1), uint64(300), uint64(300), c.tenth,
		}})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := DecodeServerFrame(raw, MaxGatewayFrameBytes); (err == nil) != c.ok {
			t.Fatalf("%s: err %v, want ok %v", c.name, err, c.ok)
		}
	}
	tests := []struct {
		name  string
		frame []any
	}{
		{"unknown opcode", []any{uint64(13), uint64(0), nil, []any{}}},
		{"wrong arity", []any{uint64(OpHeartbeatAck), uint64(0), nil, []any{uint64(1), uint64(2)}}},
		{"wrong scope", []any{uint64(OpHeartbeatAck), uint64(0), make([]byte, 16), []any{uint64(1)}}},
		{"server rejects client opcode", []any{uint64(OpIdentify), uint64(0), nil, []any{"", uint64(10), uint64(1), uint64(1), uint64(0)}}},
		{"heartbeat ack requires uint", []any{uint64(OpHeartbeatAck), uint64(0), nil, []any{"1"}}},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			b, err := cborx.Marshal(tc.frame)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := DecodeServerFrame(b, MaxGatewayFrameBytes); err == nil {
				t.Fatal("malformed server frame accepted")
			}
		})
	}
}

func TestDecodeAcceptsConfiguredCiphertextAboveDefaultFrameSize(t *testing.T) {
	group, uploader := make([]byte, 16), make([]byte, 16)
	group[0], uploader[0] = 1, 2
	blob := make([]byte, 200<<10)
	raw, err := cborx.Marshal([]any{uint64(OpMessageCT), uint64(1), group, []any{uint64(1), uint64(0), uploader, blob, make([]byte, 32), uint64(1), nil}})
	if err != nil {
		t.Fatal(err)
	}
	if uint64(len(raw)) <= 131584 {
		t.Fatalf("fixture frame is only %d bytes", len(raw))
	}
	if _, err := DecodeServerFrame(raw, MaxGatewayFrameBytes); err != nil {
		t.Fatalf("configured large frame rejected: %v", err)
	}
	if _, err := DecodeServerFrame(raw, 131584); err == nil {
		t.Fatal("frame above advertised limit accepted")
	}
}

// Part C wave 4 (Task 22b): a history envelope travels as upload class 2, so an op 19 frame of class 2 decodes
// like any other; the Bot's core ignores the envelope inside. Wire 8 adds classes 3 to 5 (sound plays and stops in a
// call group, asset messages); a class above 5 names no class and is refused.
func TestMessageCTAcceptsTheHistoryClass(t *testing.T) {
	group, uploader := make([]byte, 16), make([]byte, 16)
	group[0], uploader[0] = 1, 2
	frame := func(class any) []byte {
		raw, err := cborx.Marshal([]any{uint64(OpMessageCT), uint64(1), group, []any{uint64(1), uint64(0), uploader, []byte{1}, make([]byte, 32), uint64(1), class}})
		if err != nil {
			t.Fatal(err)
		}
		return raw
	}
	for _, class := range []uint64{0, 1, 2, 3, 4, 5, 6} {
		got, err := DecodeServerFrame(frame(class), MaxGatewayFrameBytes)
		if err != nil || got.MessageCT == nil || got.MessageCT.Class != class || got.MessageCT.ClassNull {
			t.Fatalf("class %d: %#v %v", class, got.MessageCT, err)
		}
	}
	if got, err := DecodeServerFrame(frame(nil), MaxGatewayFrameBytes); err != nil || got.MessageCT == nil || !got.MessageCT.ClassNull {
		t.Fatalf("a null class: %#v %v", got.MessageCT, err)
	}
	if _, err := DecodeServerFrame(frame(uint64(7)), MaxGatewayFrameBytes); err == nil {
		t.Fatal("class 7 accepted")
	}
}

func TestAckRejectsSocketReceiptBeforeTheNextDurableFrame(t *testing.T) {
	c := &Client{streamID: 1, state: resumeState{}, ackAvailable: map[uint64][32]byte{1: {}, 2: {}}}
	first := Delivery{Frame: Frame{N: 1}, client: c, stream: 1, ackN: 1}
	second := Delivery{Frame: Frame{N: 2}, client: c, stream: 1, ackN: 2}
	if err := second.Ack(); !errors.Is(err, ErrAckOrder) {
		t.Fatalf("out-of-order ack error=%v", err)
	}
	if err := first.Ack(); err != nil {
		t.Fatalf("ack first durable frame: %v", err)
	}
	if err := second.Ack(); err != nil {
		t.Fatalf("ack second durable frame: %v", err)
	}
}

func TestStaleDeliveryCannotAckFreshStreamWithReusedN(t *testing.T) {
	c := &Client{streamID: 2, state: resumeState{}, ackAvailable: map[uint64][32]byte{1: {}}}
	old := Delivery{Frame: Frame{N: 1}, client: c, stream: 1, ackN: 1}
	if err := old.Ack(); !errors.Is(err, ErrStaleDelivery) {
		t.Fatalf("stale delivery ack error=%v", err)
	}
}

func TestUnackedDeliveryLimitIncludesItemsAlreadyReadByConsumer(t *testing.T) {
	c := &Client{events: make(chan Delivery, 1), streamID: 1, ackAvailable: make(map[uint64][32]byte)}
	queued, err := c.enqueueEvent(Frame{Op: OpMessagePlain, N: 1}, []byte{1})
	if err != nil || !queued {
		t.Fatalf("enqueue first delivery = %t, %v", queued, err)
	}
	first := <-c.events // consumer owns it, but has not durably handled it
	if queued, err = c.enqueueEvent(Frame{Op: OpMessagePlain, N: 2}, []byte{2}); !errors.Is(err, ErrBackpressure) || queued {
		t.Fatalf("second unacked delivery = %t, %v, want bounded backpressure", queued, err)
	}
	if err := first.Ack(); err != nil {
		t.Fatalf("ack first delivery: %v", err)
	}
	if queued, err = c.enqueueEvent(Frame{Op: OpMessagePlain, N: 2}, []byte{2}); err != nil || !queued {
		t.Fatalf("enqueue after durable ack = %t, %v", queued, err)
	}
}

func TestIdenticalPendingReplayIsDeduplicated(t *testing.T) {
	c := &Client{events: make(chan Delivery, 2), streamID: 1, ackAvailable: make(map[uint64][32]byte)}
	frame := Frame{Op: OpMessagePlain, N: 1}
	if queued, err := c.enqueueEvent(frame, []byte("same-frame")); err != nil || !queued {
		t.Fatalf("initial enqueue = %t, %v", queued, err)
	}
	<-c.events
	if queued, err := c.enqueueEvent(frame, []byte("same-frame")); err != nil || queued {
		t.Fatalf("duplicate replay enqueue = %t, %v, want skipped", queued, err)
	}
	if len(c.events) != 0 {
		t.Fatalf("duplicate replay queued %d deliveries", len(c.events))
	}
}

func TestServerErrorCodesAreClassifiedWithoutFatalHintsBeingQueued(t *testing.T) {
	tests := []struct {
		code      string
		handshake bool
		want      error
	}{
		{"E_VERSION", true, ErrVersion},
		{"E_UNAUTHENTICATED", true, ErrTerminal},
		{"E_FRAME_SHAPE", true, ErrProtocol},
		{"E_NOT_FOUND", true, ErrTerminal},
		{"E_VERSION", false, ErrVersion},
		{"E_UNAUTHENTICATED", false, ErrTerminal},
		{"E_FRAME_TYPE", false, ErrProtocol},
		{"E_NOT_FOUND", false, nil},
		{"E_RATE_LIMITED", false, nil},
		{"E_PRIVATE_UNKNOWN", false, ErrProtocol},
	}
	for _, tc := range tests {
		t.Run(tc.code+map[bool]string{true: "/handshake", false: "/live"}[tc.handshake], func(t *testing.T) {
			if got := classifyServerError(tc.code, tc.handshake); !errors.Is(got, tc.want) {
				t.Fatalf("classifyServerError(%q, %t)=%v, want %v", tc.code, tc.handshake, got, tc.want)
			}
		})
	}
}

// The instance pushes app_build (op 56) to every wire 5+ connection, the Bot's included. The Bot drops it; reading it as a
// protocol error ended the socket in a reconnect loop and the Bot never reached ready (Bot v2 task 5, found by the Bot e2e).
func TestTheAppBuildNoticeIsDroppedNotAProtocolError(t *testing.T) {
	raw, err := cborx.Marshal([]any{uint64(56), uint64(0), nil, []any{"/assets/index-abc.js"}})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := DecodeServerFrame(raw, MaxGatewayFrameBytes); err == nil {
		t.Fatal("the decoder reads app_build as a frame; the test would not pin the drop")
	}
	if !dropMalformedEphemeral(raw) {
		t.Fatal("app_build is not dropped; the read loop ends the socket with a protocol error")
	}
}

// Bot v2 Task 17 fix round 2: op 62 bot_reply reaches the Bot (its health probe's answer). Before this it ended the
// Bot's socket as a protocol error. It is ringed, or unringed when the server's ring had no room for it.
func TestBotReplyFrameDecodes(t *testing.T) {
	request := make([]byte, 16)
	request[15] = 7
	for _, tc := range []struct {
		name    string
		n       uint64
		payload []any
		ok      bool
	}{
		{"ringed", 3, []any{request, uint64(0), []byte{0x83}, uint64(1)}, true},
		{"over the ring budget", 0, []any{request, uint64(2), []byte{0x83}, uint64(0)}, true},
		{"zero request id", 3, []any{make([]byte, 16), uint64(0), []byte{0x83}, uint64(1)}, false},
		{"seq over 32 bits", 3, []any{request, uint64(1 << 32), []byte{0x83}, uint64(1)}, false},
		{"empty sealed", 3, []any{request, uint64(0), []byte{}, uint64(1)}, false},
		{"final 2", 3, []any{request, uint64(0), []byte{0x83}, uint64(2)}, false},
		{"three elements", 3, []any{request, uint64(0), []byte{0x83}}, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			raw, err := cborx.Marshal([]any{uint64(OpBotReply), tc.n, nil, tc.payload})
			if err != nil {
				t.Fatal(err)
			}
			f, err := DecodeServerFrame(raw, 197120)
			if (err == nil) != tc.ok {
				t.Fatalf("decode err %v, want ok %v", err, tc.ok)
			}
			if tc.ok && (f.BotReply == nil || f.BotReply.RequestID[15] != 7 || f.BotReply.Seq != uint32(tc.payload[1].(uint64)) ||
				f.BotReply.Final != (tc.payload[3] == uint64(1)) || len(f.BotReply.Sealed) != 1) {
				t.Fatalf("decoded %+v", f.BotReply)
			}
		})
	}
}

// Bot v2 Task 12: op 64 bot_command and op 65 bot_event reach the Bot runtime's connection. Op 64 is
// ringed (n != 0); op 65 is ringed live and unringed (n = 0) inside a cold-start snapshot. The client
// decodes both and hands them to its consumer, which acknowledges the ringed ones in order (the op 65
// consumer itself is Task 14's). Before this, either opcode ended the socket as a protocol error.
func TestBotCommandAndBotEventFramesDecode(t *testing.T) {
	id16 := make([]byte, 16)
	for _, tc := range []struct {
		name    string
		op      Opcode
		n       uint64
		payload []any
		ok      bool
	}{
		{"ringed bot_command", OpBotCommand, 3, []any{id16, id16, id16, id16, []byte{0x85}}, true},
		{"unringed bot_command", OpBotCommand, 0, []any{id16, id16, id16, id16, []byte{0x85}}, false},
		{"ringed bot_event", OpBotEvent, 4, []any{uint64(2), []any{id16, id16, uint64(1), []any{}}}, true},
		{"snapshot bot_event", OpBotEvent, 0, []any{uint64(6), []any{id16}}, true},
		{"bot_event of three elements", OpBotEvent, 4, []any{uint64(2), []any{}, uint64(0)}, false},
		// Bot v2 task 13: op 66 is never ringed; the Bot decodes and drops it until its consumer lands (task 14+).
		{"bot_webhook", OpBotWebhook, 0, []any{id16, id16, id16, id16, "Terraria", nil, "boss down", uint64(0)}, true},
		{"ringed bot_webhook", OpBotWebhook, 5, []any{id16, id16, id16, id16, "Terraria", nil, "boss down", uint64(0)}, false},
		{"bot_webhook of seven elements", OpBotWebhook, 0, []any{id16, id16, id16, id16, "Terraria", nil, "x"}, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			raw, err := cborx.Marshal([]any{uint64(tc.op), tc.n, nil, tc.payload})
			if err != nil {
				t.Fatal(err)
			}
			f, err := DecodeServerFrame(raw, 197120)
			if (err == nil) != tc.ok {
				t.Fatalf("decode err %v, want ok %v", err, tc.ok)
			}
			if tc.ok && (f.Op != tc.op || f.N != tc.n || len(f.BotPayload) != len(tc.payload)) {
				t.Fatalf("decoded %+v", f)
			}
		})
	}
}
