package appwin

import (
	"slices"
	"strings"
	"unicode"
	"unicode/utf8"

	"gioui.org/io/key"
	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/workspace"
)

// `@` file mentions (FUG-121). Typing @ at the end of a word lists the files
// and folders of the selected root, one directory at a time, and a choice puts
// the root-relative path into the prompt as `@path`. The reads go through the
// host's workspace API, which confines every path to the root; the UI also
// refuses a query that climbs out of it. Entry names and the root's .gitignore
// are untrusted data: they are matched and shown, never run.

const (
	mentionLoading  = "Reading the folder…"
	mentionEmpty    = "No files"
	mentionNoMatch  = "No matching file"
	mentionRootPath = "."
)

// mentionRoot identifies the root the picker reads: a workspace and a root name
// (empty for a single-root workspace).
type mentionRoot struct{ workspace, root string }

type mentionDirKey struct {
	mentionRoot
	dir string
}

// mentionListing is one directory read: requested, and loaded once it landed.
type mentionListing struct {
	entries []workspace.Entry
	loaded  bool
}

// mentionIgnore is a root's parsed .gitignore: requested, and loaded once the
// read landed (a missing file is an empty ignore).
type mentionIgnore struct {
	rules  *workspace.Ignore
	loaded bool
}

// mentionCache holds what the `@` menu has read, by root and directory.
type mentionCache struct {
	dirs    map[mentionDirKey]*mentionListing
	ignores map[mentionRoot]*mentionIgnore
}

func newMentionCache() *mentionCache {
	return &mentionCache{
		dirs:    map[mentionDirKey]*mentionListing{},
		ignores: map[mentionRoot]*mentionIgnore{},
	}
}

// promptMenu is one frame's suggestion menu over the prompt: the rows, the
// texts for its empty states, and how a choice rewrites the prompt.
type promptMenu struct {
	items   []kit.SuggestItem
	query   string
	loading bool
	empty   string
	noRes   string
	// apply returns the prompt a choice makes and whether the menu should
	// reopen on it (a folder keeps browsing).
	apply func(id string) (text string, reopen bool)
}

// trailingMention finds the `@query` that ends the draft, if the draft's last
// word starts with @.
func trailingMention(draft string) (start int, query string, ok bool) {
	start = strings.LastIndexFunc(draft, unicode.IsSpace) + 1
	if start > 0 {
		_, size := utf8.DecodeRuneInString(draft[start-1:])
		start += size - 1
	}
	query, ok = strings.CutPrefix(draft[start:], "@")
	return start, query, ok
}

// mentionMenu builds the `@` menu for the draft, or nil when the draft does
// not end in a mention or has no root to read. tokens are the mentions already
// inserted into this input.
func (c *composer) mentionMenu(sc *screens, draft string, root mentionRoot, tokens *[]string) *promptMenu {
	start, query, ok := trailingMention(draft)
	if !ok || root.workspace == "" {
		return nil
	}
	dir, filter, valid := workspace.MentionQuery(query)
	if !valid {
		return &promptMenu{query: query, empty: mentionNoMatch, noRes: mentionNoMatch, apply: nil}
	}
	listing, ignore := c.mentionRead(sc, root, dir)
	pm := &promptMenu{
		query: query, empty: mentionEmpty, noRes: mentionNoMatch,
		loading: !listing.loaded || !ignore.loaded,
		apply: func(id string) (string, bool) {
			return applyMention(draft, start, id, tokens)
		},
	}
	if pm.loading {
		return pm
	}
	for _, rel := range workspace.FilterEntries(dir, filter, listing.entries, ignore.rules) {
		item := kit.SuggestItem{ID: rel, Label: rel[strings.LastIndexByte(strings.TrimSuffix(rel, "/"), '/')+1:], Icon: kit.IconFileText}
		if strings.HasSuffix(rel, "/") {
			item.Icon = kit.IconFolder
		}
		if i := strings.LastIndexByte(strings.TrimSuffix(rel, "/"), '/'); i >= 0 {
			item.Secondary = rel[:i]
		}
		pm.items = append(pm.items, item)
	}
	return pm
}

// applyMention rewrites the draft for a chosen entry: a file becomes a token
// followed by a space, a folder keeps browsing inside it.
func applyMention(draft string, start int, id string, tokens *[]string) (string, bool) {
	text := draft[:start] + "@" + id
	if strings.HasSuffix(id, "/") {
		return text, true
	}
	token := "@" + id + " "
	*tokens = append(*tokens, token)
	return text + " ", false
}

// mentionRead returns the cached listing and ignore for the directory,
// requesting what is missing from the worker.
func (c *composer) mentionRead(sc *screens, root mentionRoot, dir string) (*mentionListing, *mentionIgnore) {
	cache := c.mentions
	ig, ok := cache.ignores[root]
	if !ok {
		ig = &mentionIgnore{}
		cache.ignores[root] = ig
		sc.requestMention(fileRequest{Op: fileOpMentionIgnore, WorkspaceID: root.workspace, RootName: root.root, Path: workspace.IgnoreFile})
	}
	key := mentionDirKey{root, dir}
	listing, ok := cache.dirs[key]
	if !ok {
		listing = &mentionListing{}
		cache.dirs[key] = listing
		path := dir
		if path == "" {
			path = mentionRootPath
		}
		sc.requestMention(fileRequest{Op: fileOpMentionList, WorkspaceID: root.workspace, RootName: root.root, Path: path})
	}
	return listing, ig
}

// requestMention hands one read to the worker; without a worker (tests, no
// host) the menu simply keeps loading.
func (s *screens) requestMention(req fileRequest) {
	if s.viewerWorker != nil {
		s.viewerWorker.Do(req)
	}
}

// applyMentionResult folds a finished `@` read into the cache. A failed read
// counts as empty so the menu does not wait forever; the host's refusal of an
// outside-root path is exactly that case.
func (c *composer) applyMentionResult(res *fileResult) {
	root := mentionRoot{res.WorkspaceID, res.RootName}
	switch res.Op {
	case fileOpMentionIgnore:
		ig := c.mentions.ignores[root]
		if ig == nil {
			return
		}
		ig.loaded = true
		if res.Err == nil {
			ig.rules = workspace.ParseIgnore(res.File.Content)
		}
	case fileOpMentionList:
		dir := res.Path
		if dir == mentionRootPath {
			dir = ""
		}
		listing := c.mentions.dirs[mentionDirKey{root, dir}]
		if listing == nil {
			return
		}
		listing.loaded = true
		listing.entries = listing.entries[:0]
		if res.Err != nil {
			return
		}
		for _, e := range res.Entries {
			listing.entries = append(listing.entries, workspace.Entry{Name: e.Name, Dir: e.Kind == "dir"})
		}
	case fileOpRead, fileOpList, fileOpAttach:
		// Viewer and attachment reads never reach here.
	}
}

// endingToken drops the tokens the text no longer holds and returns the one the
// text ends with, empty if none.
func endingToken(text string, tokens *[]string) string {
	kept := (*tokens)[:0]
	last := ""
	for _, tok := range *tokens {
		if !strings.Contains(text, tok) {
			continue
		}
		kept = append(kept, tok)
		if strings.HasSuffix(text, tok) && len(tok) > len(last) {
			last = tok
		}
	}
	*tokens = kept
	return last
}

// mentionBackspace deletes a whole mention token when Backspace is pressed
// right after it. The key is claimed only while the draft ends in a token, so
// ordinary typing, and an IME composing in the middle of a word, are untouched.
func mentionBackspace(gtx *layout.Context, area *kit.TextAreaState, tokens *[]string) {
	text := area.Text()
	last := endingToken(text, tokens)
	if last == "" || !gtx.Focused(area.Tag()) {
		return
	}
	for {
		e, ok := gtx.Event(key.Filter{Focus: area.Tag(), Name: key.NameDeleteBackward})
		if !ok {
			return
		}
		if ke, isKey := e.(key.Event); isKey && ke.State == key.Press {
			area.SetText(strings.TrimSuffix(text, last))
			area.MoveCaretToEnd()
			if i := slices.Index(*tokens, last); i >= 0 {
				*tokens = slices.Delete(*tokens, i, i+1)
			}
			return
		}
	}
}
