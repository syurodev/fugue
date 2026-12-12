package claude

// Visible and silent mappings for the public system frames beyond the ones the
// transcript already had (FUG-217). A visible frame becomes a notice whose text
// Fugue writes itself; the vendor's own text, error strings and paths never
// reach a transcript item. A frame that cannot be decoded stays an unsupported
// notice (TR-06).

import (
	"encoding/json"
	"regexp"
	"strings"

	"github.com/syurodev/fugue/internal/transcript"
)

const (
	noticeCodeVendorInfo         = "vendor_informational"
	noticeCodeVendorNotification = "vendor_notification"
	noticeCodeMirrorError        = "transcript_mirror_error"
	noticeCodeRefusalFallback    = "model_refusal_fallback"
	noticeCodeRefusalNoFallback  = "model_refusal_no_fallback"
	noticeCodePluginInstall      = "plugin_install_failed"
	noticeCodeWritesLost         = "session_writes_lost"
)

// modelIDPattern lets only a plain model identifier into a notice.
var modelIDPattern = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9._:\[\]-]{0,79}$`)

type wireRefusalFallback struct {
	OriginalModel string `json:"original_model"`
	FallbackModel string `json:"fallback_model"`
	Scope         string `json:"scope"`
}

type wireWritesLost struct {
	ErrorCode string   `json:"error_code"`
	Lost      []string `json:"lost"`
}

// mappedSystem handles the public subtypes that become a notice; it reports
// false for any other subtype.
func (n *Normalizer) mappedSystem(line []byte, env *envelope) (Observation, bool) {
	switch env.Subtype {
	case "code_change_published":
		return n.normalizeCodeChange(line, env), true
	case "informational":
		return n.normalizeInformational(line, env), true
	case "notification":
		return n.normalizeNotification(line, env), true
	case "mirror_error":
		return n.systemNotice(env, noticeLevelWarn, noticeCodeMirrorError,
			"Claude could not mirror the session transcript to its store"), true
	case "model_refusal_fallback":
		return n.normalizeRefusalFallback(line, env), true
	case "model_refusal_no_fallback":
		return n.systemNotice(env, noticeLevelWarn, noticeCodeRefusalNoFallback,
			"Claude declined the request and no fallback model was available. Rephrase the request or switch to another model."), true
	case "plugin_install":
		return n.normalizePluginInstall(line, env), true
	case "session_writes_lost":
		return n.normalizeWritesLost(line, env), true
	}
	return Observation{}, false
}

func (n *Normalizer) systemNotice(env *envelope, level, code, text string) Observation {
	return Observation{Records: []transcript.Item{{
		ID:        "notice-" + n.rawRef(env),
		SessionID: n.session,
		TurnID:    n.currentTurnID(),
		Kind:      transcript.Notice,
		RawRef:    n.rawRef(env),
		Metadata:  transcript.NoticeMetadata{Level: level, Code: code},
		Content:   transcript.NoticeContent{Text: text},
	}}}
}

// normalizeInformational maps system/informational: the banner text is shown
// as sanitized plain text at the frame's level (a warning is a warning notice,
// anything else an info notice). A frame with no usable text falls back to a
// fixed sentence for the two prominent levels and stays silent otherwise.
func (n *Normalizer) normalizeInformational(line []byte, env *envelope) Observation {
	var w struct {
		Level   string `json:"level"`
		Content string `json:"content"`
	}
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/informational")
	}
	level := noticeLevelInfo
	fallback := ""
	switch w.Level {
	case "warning":
		level, fallback = noticeLevelWarn, "Claude reported a warning"
	case "suggestion":
		fallback = "Claude has a suggestion"
	}
	text := sanitizeVendorText(w.Content)
	if text == "" {
		text = fallback
	}
	if text == "" {
		return Observation{}
	}
	return n.systemNotice(env, level, noticeCodeVendorInfo, text)
}

// normalizeNotification maps system/notification: the loop's text shown as an
// info notice, sanitized like an informational banner. An empty text is silent.
func (n *Normalizer) normalizeNotification(line []byte, env *envelope) Observation {
	var w struct {
		Text string `json:"text"`
	}
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/notification")
	}
	text := sanitizeVendorText(w.Text)
	if text == "" {
		return Observation{}
	}
	return n.systemNotice(env, noticeLevelInfo, noticeCodeVendorNotification, text)
}

// normalizeRefusalFallback maps system/model_refusal_fallback. Only the two
// model identifiers are carried, and only when they are plain identifiers.
func (n *Normalizer) normalizeRefusalFallback(line []byte, env *envelope) Observation {
	var w wireRefusalFallback
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/model_refusal_fallback")
	}
	text := "Claude declined the request and retried on a fallback model"
	if modelIDPattern.MatchString(w.OriginalModel) && modelIDPattern.MatchString(w.FallbackModel) {
		text = w.OriginalModel + " declined the request; retried on " + w.FallbackModel
	}
	if w.Scope == "local" {
		text += " (this response only)"
	}
	return n.systemNotice(env, noticeLevelWarn, noticeCodeRefusalFallback, text)
}

// normalizePluginInstall maps system/plugin_install: only a failed install is
// shown, with no plugin name and no error text, which is untrusted.
func (n *Normalizer) normalizePluginInstall(line []byte, env *envelope) Observation {
	var w struct {
		Status string `json:"status"`
	}
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/plugin_install")
	}
	if w.Status != "failed" {
		return Observation{}
	}
	return n.systemNotice(env, noticeLevelWarn, noticeCodePluginInstall, "A Claude plugin failed to install")
}

// normalizeWritesLost maps system/session_writes_lost: the CLI could not save
// the transcript or its config, so resuming may miss part of the session.
func (n *Normalizer) normalizeWritesLost(line []byte, env *envelope) Observation {
	var w wireWritesLost
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/session_writes_lost")
	}
	what := "session data"
	switch {
	case containsString(w.Lost, "transcript") && containsString(w.Lost, "global_config"):
		what = "the session transcript and its settings"
	case containsString(w.Lost, "transcript"):
		what = "the session transcript"
	case containsString(w.Lost, "global_config"):
		what = "its settings"
	}
	why := ""
	switch strings.ToUpper(w.ErrorCode) {
	case "ENOSPC":
		why = ": the disk is full"
	case "EDQUOT":
		why = ": the disk quota is used up"
	}
	return n.systemNotice(env, noticeLevelWarn, noticeCodeWritesLost, "Claude could not save "+what+why)
}

func containsString(list []string, want string) bool {
	for _, s := range list {
		if s == want {
			return true
		}
	}
	return false
}
