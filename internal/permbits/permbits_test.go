package permbits_test

import (
	"encoding/json"
	"os"
	"testing"

	"github.com/dilla-chat/dilla/internal/permbits"
)

func TestAllMatchesProtocolVectors(t *testing.T) {
	raw, err := os.ReadFile("../../protocol/vectors/permissions.json")
	if err != nil {
		t.Fatal(err)
	}
	var v struct {
		Bits map[string]uint64 `json:"bits"`
	}
	if err := json.Unmarshal(raw, &v); err != nil {
		t.Fatal(err)
	}
	var all uint64
	for name, bit := range v.Bits {
		if bit == 0 || bit&(bit-1) != 0 {
			t.Fatalf("%s = %d is not a single bit", name, bit)
		}
		all |= bit
	}
	if all != permbits.All {
		t.Fatalf("permissions.json bits = %#x, permbits.All = %#x", all, permbits.All)
	}
	if v.Bits["control_music"] != permbits.ControlMusic || v.Bits["view_channel"] != permbits.ViewChannel {
		t.Fatalf("named bits drifted: %v", v.Bits)
	}
}

// Part C wave 4: share_history is bit 26, the next free one, and All grows to cover it. It is in the
// vector file under that name, so the desktop's port reads the same bit.
func TestShareHistoryIsBit26AndInAll(t *testing.T) {
	if permbits.ShareHistory != 1<<26 {
		t.Fatalf("ShareHistory = %#x, want 1<<26", permbits.ShareHistory)
	}
	if permbits.All&permbits.ShareHistory == 0 {
		t.Fatalf("All = %#x, want share_history in it", permbits.All)
	}
	raw, err := os.ReadFile("../../protocol/vectors/permissions.json")
	if err != nil {
		t.Fatal(err)
	}
	var v struct {
		Bits map[string]uint64 `json:"bits"`
	}
	if err := json.Unmarshal(raw, &v); err != nil {
		t.Fatal(err)
	}
	if v.Bits["share_history"] != permbits.ShareHistory {
		t.Fatalf("permissions.json share_history = %d, want %d", v.Bits["share_history"], permbits.ShareHistory)
	}
}

// The soundboard: manage_sounds is bit 27 and use_soundboard bit 28, All grows to all 29 bits
// (536870911), and the vector file names both, so the desktop's port reads the same bits.
func TestSoundBitsAre27And28AndInAll(t *testing.T) {
	if permbits.ManageSounds != 1<<27 || permbits.UseSoundboard != 1<<28 {
		t.Fatalf("ManageSounds = %#x, UseSoundboard = %#x", permbits.ManageSounds, permbits.UseSoundboard)
	}
	if permbits.All != 536870911 {
		t.Fatalf("All = %d, want 536870911", permbits.All)
	}
	raw, err := os.ReadFile("../../protocol/vectors/permissions.json")
	if err != nil {
		t.Fatal(err)
	}
	var v struct {
		Bits map[string]uint64 `json:"bits"`
	}
	if err := json.Unmarshal(raw, &v); err != nil {
		t.Fatal(err)
	}
	if v.Bits["manage_sounds"] != permbits.ManageSounds || v.Bits["use_soundboard"] != permbits.UseSoundboard {
		t.Fatalf("permissions.json soundboard bits = %d, %d", v.Bits["manage_sounds"], v.Bits["use_soundboard"])
	}
}
