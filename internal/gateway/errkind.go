package gateway

import (
	"context"
	"errors"
	"io"
	"net"
	"os"
	"strconv"
	"syscall"

	"github.com/coder/websocket"
)

// socketErrorKind is what a log may say of a failed socket read or write: timeout, reset, too_large (a frame over
// the read limit), closed, with the number of the peer's close frame if it sent one ("closed 1001"), or other. The error's
// own text names the client's address (net.OpError) or carries the reason a client put in that frame.
func socketErrorKind(err error) string {
	var ne net.Error
	switch {
	case errors.Is(err, context.DeadlineExceeded), errors.Is(err, os.ErrDeadlineExceeded),
		errors.As(err, &ne) && ne.Timeout():
		return "timeout"
	case errors.Is(err, syscall.ECONNRESET), errors.Is(err, syscall.EPIPE):
		return "reset"
	case errors.Is(err, websocket.ErrMessageTooBig):
		return "too_large"
	case websocket.CloseStatus(err) != -1:
		return "closed " + strconv.Itoa(int(websocket.CloseStatus(err)))
	case errors.Is(err, io.EOF), errors.Is(err, io.ErrUnexpectedEOF),
		errors.Is(err, net.ErrClosed), errors.Is(err, context.Canceled):
		return "closed"
	}
	return "other"
}
