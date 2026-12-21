package errcode

// The codes of the remote image proxy (FUG-549). The host fetches a remote image for a client that has no
// HTTP stack, so a client learns from the code alone whether the address was not allowed or the network failed.
const (
	ImageRemoteNotInSession Code = "image.remote_not_in_session"
	ImageRemoteBlocked      Code = "image.remote_blocked"
	ImageRemoteFailed       Code = "image.remote_failed"
	ImageRemoteRateLimited  Code = "image.remote_rate_limited"
)

func remoteImageRegistry() []Entry {
	return []Entry{
		{ImageRemoteNotInSession, true, "the address is not a remote image that a message of the session shows"},
		{ImageRemoteBlocked, true, "the host refused to fetch the image: not a public https address, or a redirect or connection led to a private one"},
		{ImageRemoteFailed, true, "the remote image could not be fetched: no connection, a timeout or an error status"},
		{ImageRemoteRateLimited, true, "too many remote images were fetched for the session; try again shortly"},
	}
}
