package lang

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/process"
)

// LSP framing: a header block ("Content-Length: N" and optionally
// "Content-Type"), a blank line, then N bytes of JSON. The framing is written
// here because it is small; every bound is applied before the bytes are read.
const (
	// maxMessageBytes caps one message body from a server (4 MiB). A larger
	// Content-Length ends the connection before the body is read.
	maxMessageBytes = 4 << 20
	// maxHeaderLines and maxHeaderLineBytes bound the header block.
	maxHeaderLines     = 16
	maxHeaderLineBytes = 256
)

// Keys of the LSP params the host builds.
const (
	keyTextDocument = "textDocument"
	keyURI          = "uri"
)

var (
	errProtocol    = errors.New("lang: protocol violation")
	errMsgTooLarge = errors.New("lang: message too large")
)

// message is one JSON-RPC message in either direction.
type message struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      json.RawMessage `json:"id,omitempty"`
	Method  string          `json:"method,omitempty"`
	Params  json.RawMessage `json:"params,omitempty"`
	Result  json.RawMessage `json:"result,omitempty"`
	Error   *rpcError       `json:"error,omitempty"`
}

// rpcError is a JSON-RPC error object. Only its code is ever used or logged: a
// server's message text may quote file content.
type rpcError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

// Standard JSON-RPC error codes the host sends.
const (
	codeMethodNotFound = -32601
	codeInvalidParams  = -32602
)

// readMessage reads one framed message from a server's stdout.
func readMessage(r *process.LineReader) (*message, error) {
	length, err := readHeaders(r)
	if err != nil {
		return nil, err
	}
	body, err := r.ReadN(length)
	if err != nil {
		return nil, fmt.Errorf("lang: read body: %w", err)
	}
	var m message
	if err := json.Unmarshal(body, &m); err != nil {
		return nil, errProtocol
	}
	return &m, nil
}

func readHeaders(r *process.LineReader) (int, error) {
	length := -1
	for range maxHeaderLines {
		line, err := r.ReadLine()
		if err != nil {
			return 0, fmt.Errorf("lang: read header: %w", err)
		}
		if len(line) > maxHeaderLineBytes {
			return 0, errProtocol
		}
		if len(line) == 0 {
			if length < 0 {
				return 0, errProtocol
			}
			return length, nil
		}
		n, ok, perr := parseContentLength(line)
		if perr != nil {
			return 0, perr
		}
		if ok {
			length = n
		}
	}
	return 0, errProtocol
}

// parseContentLength reads a Content-Length header; other headers are ignored.
func parseContentLength(line []byte) (int, bool, error) {
	name, value, found := bytes.Cut(line, []byte(":"))
	if !found {
		return 0, false, errProtocol
	}
	if !strings.EqualFold(string(bytes.TrimSpace(name)), "Content-Length") {
		return 0, false, nil
	}
	n, err := strconv.Atoi(string(bytes.TrimSpace(value)))
	if err != nil || n < 0 {
		return 0, false, errProtocol
	}
	if n > maxMessageBytes {
		return 0, false, errMsgTooLarge
	}
	return n, true, nil
}

// frame encodes a message with its header.
func frame(m *message) ([]byte, error) {
	m.JSONRPC = "2.0"
	body, err := json.Marshal(m)
	if err != nil {
		return nil, fmt.Errorf("lang: encode message: %w", err)
	}
	head := "Content-Length: " + strconv.Itoa(len(body)) + "\r\n\r\n"
	return append([]byte(head), body...), nil
}
