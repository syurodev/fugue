package fakelsp

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
)

// Flag is the argument that makes a test binary act as a language server.
const Flag = "-fugue-test-fake-lsp"

// Modes of the fake server.
const (
	// Normal answers initialize and shutdown, records every notification and
	// answers a definition request with the JSON in the result file.
	Normal = "normal"
	// ApplyEdit sends workspace/applyEdit (and window/showMessageRequest) before
	// answering a definition request and records the host's replies.
	ApplyEdit = "apply-edit"
	// Hang answers initialize but never a definition request.
	Hang = "hang"
	// Oversize answers a definition request with a Content-Length of 100 MiB.
	Oversize = "oversize"
	// Malformed answers a definition request with a header block that has no
	// Content-Length.
	Malformed = "malformed"
	// DieAfterInit exits as soon as the handshake is done.
	DieAfterInit = "die-after-init"
	// CrashOnStart exits before reading anything.
	CrashOnStart = "crash-on-start"
	// Chatty writes the text of every synced document to stderr and to
	// window/logMessage, and answers definition with an error that quotes it.
	Chatty = "chatty"
)

// Args is the argument list of a fake server row of the server table.
func Args(mode, resultFile string) []string {
	return []string{Flag, mode, resultFile}
}

// LogPath is the file that records the notifications the server received, one
// per line: the method, then a space and the version for didOpen and
// didChange.
func LogPath(resultFile string) string { return resultFile + ".log" }

// ReplyPath is the file that records the host's replies to the server's own
// requests, one JSON message per line.
func ReplyPath(resultFile string) string { return resultFile + ".replies" }

// ExitedPath exists once the server received the exit notification.
func ExitedPath(resultFile string) string { return resultFile + ".exited" }

// MaybeRun runs the fake server when args ask for it and reports whether it
// did; the caller must then end the process without running the tests.
func MaybeRun(args []string) bool {
	for i, a := range args {
		if a == Flag && i+2 < len(args) {
			// syscall.Exit, not os.Exit: no race detector exit hook sleeping for a second per server.
			syscall.Exit(serve(args[i+1], args[i+2], os.Stdin, os.Stdout, os.Stderr))
			return true
		}
	}
	return false
}

type server struct {
	mode string
	file string
	in   *bufio.Reader
	out  io.Writer
	err  io.Writer
	// code is the exit code once the server must end; -1 while it runs.
	code int
}

type msg struct {
	ID     json.RawMessage `json:"id,omitempty"`
	Method string          `json:"method,omitempty"`
	Params json.RawMessage `json:"params,omitempty"`
	Result json.RawMessage `json:"result,omitempty"`
}

// serve plays the server until its input ends or it decides to exit, and returns the exit code.
func serve(mode, file string, in io.Reader, out, errOut io.Writer) int {
	if mode == CrashOnStart {
		return 7
	}
	s := &server{mode: mode, file: file, in: bufio.NewReader(in), out: out, err: errOut, code: -1}
	for s.code < 0 {
		m, err := s.read()
		if err != nil {
			return 0
		}
		s.handle(m)
	}
	return s.code
}

// stop ends the server with code once the current message is handled.
func (s *server) stop(code int) { s.code = code }

func (s *server) handle(m *msg) {
	switch m.Method {
	case "initialize":
		s.reply(m.ID, `{"capabilities":{"definitionProvider":true}}`)
	case "initialized":
		if s.mode == DieAfterInit {
			s.stop(9)
		}
	case "shutdown":
		s.reply(m.ID, `null`)
	case "exit":
		s.write(s.file+".exited", "")
		s.stop(0)
	case "textDocument/definition":
		s.definition(m)
	case "textDocument/didOpen", "textDocument/didChange", "textDocument/didClose":
		s.record(m)
	}
}

func (s *server) record(m *msg) {
	var p struct {
		TextDocument struct {
			Version int    `json:"version"`
			Text    string `json:"text"`
		} `json:"textDocument"`
		ContentChanges []struct {
			Text string `json:"text"`
		} `json:"contentChanges"`
	}
	if json.Unmarshal(m.Params, &p) != nil {
		return
	}
	s.append(LogPath(s.file), m.Method+" "+strconv.Itoa(p.TextDocument.Version)+"\n")
	if s.mode != Chatty {
		return
	}
	text := p.TextDocument.Text
	if len(p.ContentChanges) > 0 {
		text = p.ContentChanges[0].Text
	}
	if _, err := fmt.Fprintf(s.err, "document text: %s\n", text); err != nil {
		s.stop(1)
	}
	s.send(`{"jsonrpc":"2.0","method":"window/logMessage","params":{"type":3,"message":` + s.quote("document text: "+text) + `}}`)
}

func (s *server) definition(m *msg) {
	switch s.mode {
	case Hang:
		return
	case Oversize:
		s.raw("Content-Length: 104857600\r\n\r\n")
		return
	case Malformed:
		s.raw("Content-Type: x\r\n\r\n{}")
		return
	case ApplyEdit:
		s.askHost()
	case Chatty:
		s.send(`{"jsonrpc":"2.0","id":` + string(m.ID) + `,"error":{"code":-32603,"message":"cannot define: secret-source-text"}}`)
		return
	}
	result, err := os.ReadFile(filepath.Clean(s.file))
	if err != nil {
		result = []byte("null")
	}
	s.reply(m.ID, string(result))
}

// askHost sends the requests a server may use to change files or show UI and
// records what the host answers.
func (s *server) askHost() {
	s.send(`{"jsonrpc":"2.0","id":9001,"method":"workspace/applyEdit","params":{"edit":{"changes":{}}}}`)
	s.recordReply()
	s.send(`{"jsonrpc":"2.0","id":9002,"method":"window/showMessageRequest","params":{"type":3,"message":"x"}}`)
	s.recordReply()
}

func (s *server) recordReply() {
	raw, err := s.readRaw()
	if err != nil {
		s.stop(0)
		return
	}
	s.append(ReplyPath(s.file), string(raw)+"\n")
}

func (s *server) reply(id json.RawMessage, result string) {
	s.send(`{"jsonrpc":"2.0","id":` + string(id) + `,"result":` + result + `}`)
}

func (s *server) send(body string) {
	s.raw("Content-Length: " + strconv.Itoa(len(body)) + "\r\n\r\n" + body)
}

// raw writes to the output; a server that cannot write has nothing left to do.
func (s *server) raw(text string) {
	if _, err := io.WriteString(s.out, text); err != nil {
		s.stop(1)
	}
}

func (s *server) read() (*msg, error) {
	raw, err := s.readRaw()
	if err != nil {
		return nil, err
	}
	var m msg
	if err := json.Unmarshal(raw, &m); err != nil {
		return nil, fmt.Errorf("fakelsp: decode: %w", err)
	}
	return &m, nil
}

func (s *server) readRaw() ([]byte, error) {
	length := -1
	for {
		line, err := s.in.ReadString('\n')
		if err != nil {
			return nil, fmt.Errorf("fakelsp: read header: %w", err)
		}
		line = strings.TrimRight(line, "\r\n")
		if line == "" {
			break
		}
		if v, ok := strings.CutPrefix(line, "Content-Length: "); ok {
			if length, err = strconv.Atoi(v); err != nil {
				return nil, fmt.Errorf("fakelsp: bad length: %w", err)
			}
		}
	}
	if length < 0 {
		return nil, io.ErrUnexpectedEOF
	}
	body := make([]byte, length)
	if _, err := io.ReadFull(s.in, body); err != nil {
		return nil, fmt.Errorf("fakelsp: read body: %w", err)
	}
	return body, nil
}

// append and write record into the files next to the result file; a failure
// ends the server so the test fails on the missing record.
func (s *server) append(path, line string) {
	f, err := os.OpenFile(filepath.Clean(path), os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		s.stop(1)
		return
	}
	if _, err := f.WriteString(line); err != nil {
		s.stop(1)
	}
	if err := f.Close(); err != nil {
		s.stop(1)
	}
}

func (s *server) write(path, content string) {
	if err := os.WriteFile(filepath.Clean(path), []byte(content), 0o600); err != nil {
		s.stop(1)
	}
}

func (s *server) quote(text string) string {
	b, err := json.Marshal(text)
	if err != nil {
		s.stop(1)
	}
	return string(b)
}
