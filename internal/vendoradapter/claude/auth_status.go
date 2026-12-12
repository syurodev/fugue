package claude

// The top-level auth_status frame (FUG-189, vendor-runtime §5.1.1): the CLI
// reports a sign-in attempt it is running. Fugue never starts one in a session
// (login is the Accounts flow), so the frame is rare; what it carries that the
// host can use is the structured outcome. The progress lines (`output`) hold
// URLs and codes and the error string is vendor text, so neither is ever read
// into the transcript.

import (
	"encoding/json"
)

const (
	noticeCodeAuthFailed = "auth_status_failed"
	authFailedText       = "Claude sign-in did not complete. Sign in again from Accounts."
)

type wireAuthStatus struct {
	IsAuthenticating bool   `json:"isAuthenticating"`
	Error            string `json:"error"`
}

// normalizeAuthStatus maps auth_status. A frame with an error that is no
// longer authenticating is a failed sign-in: one warning notice in Fugue's own
// words, and the observation tells the host the account needs login. Progress
// and success are silent: the host's own login probe states a signed-in
// account, and a guess from a success frame could mark the wrong account. A
// repeated failure stays one notice until a frame without an error ends it.
func (n *Normalizer) normalizeAuthStatus(line []byte, env *envelope) Observation {
	var w wireAuthStatus
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "auth_status")
	}
	failed := w.Error != "" && !w.IsAuthenticating
	if !failed {
		if w.Error == "" {
			n.authFailed = false
		}
		return Observation{}
	}
	if n.authFailed {
		return Observation{}
	}
	n.authFailed = true
	obs := n.systemNotice(env, noticeLevelWarn, noticeCodeAuthFailed, authFailedText)
	obs.AuthFailed = true
	return obs
}
