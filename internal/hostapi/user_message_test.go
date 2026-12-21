package hostapi

import (
	"errors"
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/platform/errcode"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

func errorDetailOf(t *testing.T, err error) *hostv1.ErrorDetail {
	t.Helper()
	var cerr *connect.Error
	if !errors.As(err, &cerr) {
		t.Fatalf("error = %v, want a connect error", err)
	}
	for _, d := range cerr.Details() {
		msg, valueErr := d.Value()
		if valueErr != nil {
			t.Fatal(valueErr)
		}
		if typed, ok := msg.(*hostv1.ErrorDetail); ok {
			return typed
		}
	}
	t.Fatal("no ErrorDetail")
	return nil
}

func TestAUserMessageRidesInTheErrorDetailOnlyWhenTheHostWroteItForTheUser(t *testing.T) {
	t.Parallel()
	const fixed = "The vendor has not reported a session id for this session, so it cannot be resumed. Start a new session."
	got := errorDetailOf(t, toConnectError(t.Context(), nil, errcode.NewUser(errcode.VendorSessionState, fixed)))
	if got.Code != string(errcode.VendorSessionState) || got.UserMessage != fixed {
		t.Fatalf("detail = %+v, want the fixed sentence", got)
	}
	plain := errorDetailOf(t, toConnectError(t.Context(), nil, errcode.New(errcode.VendorSessionState, "from /home/user/secret")))
	if plain.UserMessage != "" {
		t.Fatalf("a plain message must not become a user message: %q", plain.UserMessage)
	}
	wrapped := errorDetailOf(t, toConnectError(t.Context(), nil, errcode.Wrap(errcode.VendorSessionState, "outer", errcode.NewUser(errcode.VendorSessionState, fixed))))
	if wrapped.UserMessage != fixed {
		t.Fatalf("a wrapped user message = %q", wrapped.UserMessage)
	}
}

func TestAUserMessageThatIsLongOrHoldsControlCharactersIsDropped(t *testing.T) {
	t.Parallel()
	for name, msg := range map[string]string{"long": strings.Repeat("x", maxUserMessageBytes+1), "control": "line one\x1b[31m red", "invalid utf8": "bad \xff"} {
		got := errorDetailOf(t, toConnectError(t.Context(), nil, errcode.NewUser(errcode.VendorSessionState, msg)))
		if got.UserMessage != "" {
			t.Errorf("%s: user message %q was kept", name, got.UserMessage)
		}
	}
}
