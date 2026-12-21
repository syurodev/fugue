// Package remoteimage fetches one remote https image for the GPUI client (FUG-549), so the client needs no
// HTTP stack and no network policy of its own. The address is untrusted data from a message: it is fetched
// only if it is a public https address (urlpolicy), the connection is checked again on its final IP address
// at connect time (a host name that resolves to a private address is refused), every redirect is checked
// again and at most 3 are followed, no cookie or credential is sent, the whole fetch takes at most 10
// seconds, the body is read up to 10 MiB, and the bytes must be a PNG, JPEG, GIF or WebP of bounded size
// (never SVG; the type comes from the bytes, not from Content-Type). A small per-session rate limit and a
// byte-bounded in-memory cache keep a long transcript from becoming a request flood.
// Owner: transcript. Allowed callers: internal/app.
package remoteimage
