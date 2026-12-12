package sshconn

import (
	"io"

	"golang.org/x/crypto/ssh"

	"github.com/syurodev/fugue/internal/platform/supervise"
)

// closeQuietly closes c where nothing can act on a failure: the connection is
// being abandoned or the work is done.
func closeQuietly(c io.Closer) {
	if c == nil {
		return
	}
	if err := c.Close(); err != nil {
		return
	}
}

// copyQuietly copies until either side ends. The end of a tunnel connection is
// not an error worth reporting.
func copyQuietly(dst io.Writer, src io.Reader) {
	if _, err := io.Copy(dst, src); err != nil {
		return
	}
}

// waitTask waits for a task whose error was already logged by supervise.
func waitTask(t *supervise.Task) {
	if err := t.Wait(); err != nil {
		return
	}
}

// waitClient blocks until the client's connection ends; why it ended does not
// matter to the caller, which only needs to know that it did.
func waitClient(c *ssh.Client) {
	if err := c.Wait(); err != nil {
		return
	}
}
