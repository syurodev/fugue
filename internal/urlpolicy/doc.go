// Package urlpolicy is the one policy for the addresses of a message: which URL a click may open, which
// remote image may load, and how a bare link reads as a badge. The host decides and every client follows;
// a client keeps its own scheme check at the click as a second line. It is pure and imports nothing of Fugue.
// Owner: transcript (GPUI G.8, FUG-395). Allowed callers: internal/transcript, internal/remoteimage and internal/app.
package urlpolicy
