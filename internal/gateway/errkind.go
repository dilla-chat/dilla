package gateway

import (
	"context"
	"errors"
	"io"
	"net"
	"os"
	"syscall"

	"github.com/coder/websocket"
)

// socketErrorKind is what a log may say of a failed socket read or write: timeout, closed, reset or other. The error's
// own text names the client's address (net.OpError) or carries the reason a client put in its close frame.
func socketErrorKind(err error) string {
	var ne net.Error
	switch {
	case errors.Is(err, context.DeadlineExceeded), errors.Is(err, os.ErrDeadlineExceeded),
		errors.As(err, &ne) && ne.Timeout():
		return "timeout"
	case errors.Is(err, syscall.ECONNRESET), errors.Is(err, syscall.EPIPE):
		return "reset"
	case websocket.CloseStatus(err) != -1, errors.Is(err, io.EOF), errors.Is(err, io.ErrUnexpectedEOF),
		errors.Is(err, net.ErrClosed), errors.Is(err, context.Canceled):
		return "closed"
	}
	return "other"
}
