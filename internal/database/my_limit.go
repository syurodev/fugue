package database

import (
	"errors"
	"fmt"
	"io"
	"net"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Limits on what a MySQL server may send. go-sql-driver limits only what it
// writes (MaxAllowedPacket); when it reads, it joins the pieces of a split packet
// with no bound, so a hostile server could make the host grow without end.
const (
	// mysqlMaxPacketBytes is the largest logical packet (one row, one cell) read
	// from a server whose connection is not encrypted.
	mysqlMaxPacketBytes = 256 << 20
	// mysqlMaxTLSResponseBytes bounds the bytes read for one command on an
	// encrypted connection. Under TLS only the ciphertext is visible here, so
	// packet boundaries cannot be followed and the bound is coarse: it caps a
	// whole response, not a packet.
	mysqlMaxTLSResponseBytes = 8 << 30
)

var errServerPacketTooLarge = errcode.New(errcode.DatabaseUnreachable, "the database server sent more data in one packet than allowed")

// limitedConn counts what a server sends on the raw connection, under any TLS
// the driver puts on top. Without TLS it follows the MySQL packet framing and
// fails the connection once a logical packet, however it is split, passes
// packetLimit. With TLS it fails once a single command's response passes
// responseLimit; a new command (a write) starts a new count.
type limitedConn struct {
	net.Conn
	parse                      bool
	packetLimit, responseLimit int64

	// framing state (parse only)
	header  [4]byte
	headerN int
	body    int64 // bytes of the current packet still to come
	pktLen  int64
	logical int64 // size of the logical packet so far
	// read counts the bytes of the current response (TLS only).
	read int64
}

func newLimitedConn(c net.Conn, encrypted bool) *limitedConn {
	return &limitedConn{Conn: c, parse: !encrypted, packetLimit: mysqlMaxPacketBytes, responseLimit: mysqlMaxTLSResponseBytes}
}

func (c *limitedConn) Read(p []byte) (int, error) {
	n, err := c.Conn.Read(p)
	if n > 0 && !c.account(p[:n]) {
		closeQuietly(c.Conn)
		return 0, errServerPacketTooLarge
	}
	switch {
	case err == nil:
		return n, nil
	case errors.Is(err, io.EOF):
		return n, io.EOF
	}
	return n, fmt.Errorf("read from the database server: %w", err)
}

// Write starts a new response: the client sends a command.
func (c *limitedConn) Write(p []byte) (int, error) {
	c.read = 0
	n, err := c.Conn.Write(p)
	if err != nil {
		return n, fmt.Errorf("write to the database server: %w", err)
	}
	return n, nil
}

// account takes in bytes read and reports whether the limits still hold.
func (c *limitedConn) account(b []byte) bool {
	if !c.parse {
		c.read += int64(len(b))
		return c.read <= c.responseLimit
	}
	for len(b) > 0 {
		if c.body > 0 {
			m := min(int64(len(b)), c.body)
			c.body -= m
			b = b[m:]
			if c.body == 0 {
				c.endPacket()
			}
			continue
		}
		take := min(len(b), len(c.header)-c.headerN)
		copy(c.header[c.headerN:], b[:take])
		c.headerN += take
		b = b[take:]
		if c.headerN < len(c.header) {
			continue
		}
		c.headerN = 0
		c.pktLen = int64(c.header[0]) | int64(c.header[1])<<8 | int64(c.header[2])<<16
		c.logical += c.pktLen
		if c.logical > c.packetLimit {
			return false
		}
		if c.body = c.pktLen; c.body == 0 {
			c.endPacket()
		}
	}
	return true
}

// endPacket closes a packet: one of the maximum size continues the logical
// packet, anything shorter ends it.
func (c *limitedConn) endPacket() {
	if c.pktLen != 1<<24-1 {
		c.logical = 0
	}
}
