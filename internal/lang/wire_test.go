package lang

import (
	"bytes"
	"errors"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/process"
)

var errSample = errors.New("a failure of no known kind")

func reader(s string) *process.LineReader {
	return process.NewLineReader(strings.NewReader(s), process.MaxFrameSize)
}

func TestReadMessageFramesAndBounds(t *testing.T) {
	t.Parallel()
	body := `{"jsonrpc":"2.0","method":"x"}`
	tests := []struct {
		name    string
		input   string
		wantErr error
		method  string
	}{
		{"plain", "Content-Length: 30\r\n\r\n" + body, nil, "x"},
		{"extra header and case", "content-length: 30\r\nContent-Type: x\r\n\r\n" + body, nil, "x"},
		{"missing length", "Content-Type: x\r\n\r\n" + body, errProtocol, ""},
		{"empty block", "\r\n" + body, errProtocol, ""},
		{"bad length", "Content-Length: abc\r\n\r\n", errProtocol, ""},
		{"negative length", "Content-Length: -1\r\n\r\n", errProtocol, ""},
		{"header without colon", "nonsense\r\n\r\n", errProtocol, ""},
		{"over the cap", "Content-Length: 4194305\r\n\r\n", errMsgTooLarge, ""},
		{"long header line", "X: " + strings.Repeat("a", maxHeaderLineBytes) + "\r\n\r\n", errProtocol, ""},
		{"too many headers", strings.Repeat("X: 1\r\n", maxHeaderLines+1), errProtocol, ""},
		{"not json", "Content-Length: 4\r\n\r\nnope", errProtocol, ""},
	}
	for _, tc := range tests {
		got, err := readMessage(reader(tc.input))
		switch {
		case tc.wantErr != nil && !errors.Is(err, tc.wantErr):
			t.Errorf("%s: err = %v, want %v", tc.name, err, tc.wantErr)
		case tc.wantErr == nil && (err != nil || got.Method != tc.method):
			t.Errorf("%s: got (%+v, %v), want method %q", tc.name, got, err, tc.method)
		}
	}
}

func TestReadMessageEndsOnATruncatedStream(t *testing.T) {
	t.Parallel()
	for _, input := range []string{"", "Content-Length: 10\r\n\r\nshort", "Content-Length: 10\r\n"} {
		if _, err := readMessage(reader(input)); err == nil {
			t.Errorf("%q: a truncated stream was read", input)
		}
	}
}

func TestFrameWritesTheHeader(t *testing.T) {
	t.Parallel()
	data, err := frame(&message{Method: "exit"})
	if err != nil {
		t.Fatal(err)
	}
	want := `{"jsonrpc":"2.0","method":"exit"}`
	if !bytes.HasSuffix(data, []byte("\r\n\r\n"+want)) || !bytes.HasPrefix(data, []byte("Content-Length: 33\r\n")) {
		t.Fatalf("frame = %q", data)
	}
}

func TestErrKindAndClipNeverQuoteAServer(t *testing.T) {
	t.Parallel()
	for err, want := range map[error]string{errMsgTooLarge: "message_too_large", errProtocol: "protocol", errTimeout: "timeout", errServerGone: "server_gone", errSample: "io"} {
		if got := errKind(err); got != want {
			t.Errorf("errKind(%v) = %q, want %q", err, got, want)
		}
	}
	if got := clip(strings.Repeat("m", 200)); len(got) != maxMethodLogBytes {
		t.Errorf("clip kept %d bytes", len(got))
	}
}
