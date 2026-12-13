package database

import (
	"bytes"
	"io"
	"strings"
)

// stubEndlessCeiling is where a stub stops sending an endless row by itself, so
// that a client with no bound ends the test instead of filling the machine.
const stubEndlessCeiling = 2 * mysqlMaxPacketBytes

// answerRow answers a query with one column and one row (the text protocol).
// It reports whether the connection is still usable.
func (s *mysqlStub) answerRow(w io.Writer, query []byte) bool {
	lenenc := func(b *bytes.Buffer, text string) {
		b.WriteByte(byte(len(text) & 0xff))
		b.WriteString(text)
	}
	var col bytes.Buffer
	for _, text := range []string{"def", "", "", "", "v", "v"} {
		lenenc(&col, text)
	}
	col.Write([]byte{0x0c, 0x21, 0x00, 0xff, 0xff, 0x00, 0x00, 0xfd, 0x00, 0x00, 0x00, 0x00, 0x00})
	eof := []byte{0xfe, 0, 0, 2, 0}
	if !writePacket(w, 1, []byte{1}) || !writePacket(w, 2, col.Bytes()) || !writePacket(w, 3, eof) {
		return false
	}
	if strings.Contains(string(query), "ENDLESS") {
		s.sendEndlessRow(w, 4)
		return false
	}
	var row bytes.Buffer
	lenenc(&row, s.oneRow)
	return writePacket(w, 4, row.Bytes()) && writePacket(w, 5, eof)
}

// sendEndlessRow writes one row that never ends: a text cell whose length is
// announced as 16 MiB - 1 and which is followed by maximum-size packets, which
// the protocol reads as the same logical packet.
func (s *mysqlStub) sendEndlessRow(w io.Writer, seq byte) {
	defer close(s.endlessDone)
	chunk := make([]byte, 1<<24-1)
	chunk[0], chunk[1], chunk[2], chunk[3] = 0xfd, 0xff, 0xff, 0xff
	for ; s.sent.Load() < stubEndlessCeiling; seq++ {
		if !writePacket(w, seq, chunk) {
			return
		}
		s.sent.Add(int64(len(chunk)))
	}
}
