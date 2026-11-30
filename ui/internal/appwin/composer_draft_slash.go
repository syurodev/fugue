package appwin

import (
	"strings"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
)

// Slash commands in the draft (FUG-121). A draft has no session, so the host
// cannot say which commands the vendor offers; the draft lists the commands of
// the last session read for the same vendor, workspace and root, which the UI
// remembers from its earlier ListCommands reads. Typing a command by hand
// always works: the first prompt starts the session and is then sent like any
// other prompt.
const (
	hintCommandsLoad = "Commands load after the first send"
	sourceLastRead   = "from last session"
	fugueDraftNote   = "needs a running session"
	idDraftNote      = "draft-note"
	fugueCommandTag  = "/fugue:"
)

// commandSource names where a remembered command list came from: a vendor,
// a workspace and a root.
type commandSource struct{ vendor, workspace, root string }

// rememberCommands keeps the commands a session read returned as the last known
// list for the session's vendor, workspace and root. Each read is a fresh list:
// revisions only order reads of one session, never across sessions.
func (c *composer) rememberCommands(sess session.Session, list client.Commands) {
	cmds := &session.Commands{}
	cmds.ApplyList(list)
	c.lastCommands[commandSource{sess.Vendor, sess.WorkspaceID, sess.RootName}] = cmds
}

// draftCommandSource is the source the draft's current vendor and place name.
func (c *composer) draftCommandSource(sc *screens) commandSource {
	d := c.draft
	return commandSource{d.vendor, d.wsID, d.resolvedRootName(sc)}
}

// draftCommandItems maps the remembered commands onto the slash menu: a source
// row first, the vendor's commands, and the `/fugue:` commands disabled — they
// need a running session. With nothing remembered the menu is one hint row.
func (c *composer) draftCommandItems(sc *screens, query string) []kit.SuggestItem {
	cmds, known := c.lastCommands[c.draftCommandSource(sc)]
	if !known {
		return []kit.SuggestItem{{ID: idDraftNote, Label: hintCommandsLoad, Disabled: true}}
	}
	items := []kit.SuggestItem{{
		ID: idDraftNote, Label: vendorDisplayName(c.draft.vendor), Secondary: sourceLastRead, Disabled: true,
	}}
	for _, s := range cmds.Suggest(query) {
		item := kit.SuggestItem{ID: s.ID, Label: s.ID, Secondary: s.Secondary, Disabled: s.Disabled}
		if strings.HasPrefix(s.ID, fugueCommandTag) {
			item.Disabled = true
			item.Secondary = fugueDraftNote
		}
		items = append(items, item)
	}
	return items
}

// draftPromptMenu is the menu over the draft's prompt: the slash commands for a
// draft that is naming one, the `@` files for a draft ending in a mention, and
// none otherwise.
func (c *composer) draftPromptMenu(sc *screens, draft string, disabled bool) *promptMenu {
	if disabled {
		return nil
	}
	d := c.draft
	if query, isSlash := session.SlashQuery(draft); isSlash {
		return &promptMenu{items: c.draftCommandItems(sc, query), query: query}
	}
	return c.mentionMenu(sc, draft, mentionRoot{d.wsID, d.resolvedRootName(sc)}, &d.mentionTokens)
}
