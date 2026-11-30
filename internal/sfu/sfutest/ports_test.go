package sfutest

import (
	"testing"

	"github.com/dilla-chat/dilla/internal/testports"
)

func TestFreePortsAreLeasedOutsideTheFixedRange(t *testing.T) {
	tcp, udp := FreePorts(t)
	if tcp == udp {
		t.Errorf("tcp and udp are both %d: want two leases", tcp)
	}
	for _, p := range []int{tcp, udp} {
		if p < testports.First || p >= testports.First+testports.Count || (p >= 7880 && p <= 7999) {
			t.Errorf("port %d: want a leased port in [%d, %d), outside internal/sfu's fixed 7880-7999",
				p, testports.First, testports.First+testports.Count)
		}
	}
}
