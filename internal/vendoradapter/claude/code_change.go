package claude

// system/code_change_published: the Claude CLI reports that a change went out
// for review (a pull request opened, merged, pushed to and so on). The row
// carries only what Fugue builds itself: a fixed verb, the shape-checked
// repository path and the change number. The vendor's URL travels as an
// untrusted link the client may open only after its own https check; the
// provider and branch never reach the transcript.

import (
	"encoding/json"
	"net/url"
	"regexp"
	"strings"

	"github.com/syurodev/fugue/internal/transcript"
)

const (
	noticeCodeCodeChange = "code_change_published"
	maxChangeLinkBytes   = 2048
	defaultChangeVerb    = "Published"
)

var (
	changeRepoPattern   = regexp.MustCompile(`^[A-Za-z0-9_.-]+(/[A-Za-z0-9_.-]+){1,5}$`)
	changeNumberPattern = regexp.MustCompile(`^[0-9]{1,12}$`)
)

type wireCodeChange struct {
	Provider   string `json:"provider"`
	URL        string `json:"url"`
	Repo       string `json:"repo"`
	Identifier string `json:"identifier"`
	Action     string `json:"action"`
}

// changeVerb is the fixed wording of one action: a lead before the change
// and an optional tail after its number.
type changeVerb struct{ lead, tail string }

// changeVerbFor returns the fixed wording of an action. The table is built per
// call because the package keeps no mutable globals.
func changeVerbFor(action string) (changeVerb, bool) {
	verbs := map[string]changeVerb{
		"created":             {lead: "Opened"},
		"edited":              {lead: "Edited"},
		"merged":              {lead: "Merged"},
		"commented":           {lead: "Commented on"},
		"closed":              {lead: "Closed"},
		"reopened":            {lead: "Reopened"},
		"ready":               {lead: "Marked", tail: " ready for review"},
		"draft":               {lead: "Marked", tail: " as draft"},
		"auto-merge-enabled":  {lead: "Enabled auto-merge on"},
		"auto-merge-disabled": {lead: "Disabled auto-merge on"},
		"pushed":              {lead: "Pushed to"},
		"checked-out":         {lead: "Checked out"},
		"started":             {lead: "Started"},
	}
	v, ok := verbs[action]
	return v, ok
}

// changeNoun names the kind of change a forge calls its own way; an
// unrecognized provider is a plain "change".
func changeNoun(provider string) string {
	switch provider {
	case "github", "github-enterprise", "bitbucket":
		return "pull request"
	case "gitlab":
		return "merge request"
	}
	return "change"
}

// safeChangeLink keeps the vendor URL only when it is a plain https address;
// anything else yields no link, and the row still shows.
func safeChangeLink(raw string) string {
	if raw == "" || len(raw) > maxChangeLinkBytes || strings.ContainsAny(raw, "\\ \t\r\n") {
		return ""
	}
	u, err := url.Parse(raw)
	if err != nil || u.Scheme != "https" || u.Host == "" || u.User != nil {
		return ""
	}
	return u.String()
}

func changeText(w *wireCodeChange) string {
	verb, ok := changeVerbFor(w.Action)
	if !ok {
		verb = changeVerb{lead: defaultChangeVerb}
	}
	return verb.lead + " " + changeNoun(w.Provider) + " " + w.Repo + " #" + w.Identifier + verb.tail
}

// normalizeCodeChange maps system/code_change_published. A frame whose
// repository or number fails its shape check stays an unsupported notice,
// because the row text would otherwise carry vendor text. Within one turn a
// repeat of the same repository, number and action (a push fires on every
// push) adds no second row.
func (n *Normalizer) normalizeCodeChange(line []byte, env *envelope) Observation {
	var w wireCodeChange
	if json.Unmarshal(line, &w) != nil || !changeRepoPattern.MatchString(w.Repo) || !changeNumberPattern.MatchString(w.Identifier) {
		return n.unsupported(env, "system/code_change_published")
	}
	turnID := n.currentTurnID()
	key := w.Repo + "\x00" + w.Identifier + "\x00" + w.Action
	if n.published == nil || n.publishedTurn != turnID {
		// Only the current turn needs de-duplication, so a turn change drops
		// the old keys and the set stays bounded in a long session.
		n.published = map[string]struct{}{}
		n.publishedTurn = turnID
	}
	if _, seen := n.published[key]; seen {
		return Observation{}
	}
	n.published[key] = struct{}{}
	return Observation{Records: []transcript.Item{{
		ID:        "notice-" + n.rawRef(env),
		SessionID: n.session,
		TurnID:    turnID,
		Kind:      transcript.Notice,
		RawRef:    n.rawRef(env),
		Metadata:  transcript.NoticeMetadata{Level: noticeLevelInfo, Code: noticeCodeCodeChange},
		Content:   transcript.NoticeContent{Text: changeText(&w), Link: safeChangeLink(w.URL)},
	}}}
}
