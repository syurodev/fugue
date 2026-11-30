package appwin

import (
	"context"
	"errors"
	"image"
	"slices"
	"sync"
	"testing"
	"time"

	"gioui.org/io/key"
	"gioui.org/layout"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
)

const mentionFileRouter = "router.go"

var errMentionFixture = errors.New("no such file")

// mentionHost is the host side of the `@` reads: one directory listing per
// path and a .gitignore, recording every path asked for.
type mentionHost struct {
	mu      sync.Mutex
	listed  []string
	ignored string
	dirs    map[string][]client.WorkspaceDirEntry
}

func (h *mentionHost) ReadWorkspaceFile(_ context.Context, _, _, path string, _, _ int64) (client.WorkspaceFile, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.listed = append(h.listed, path)
	if path == ".gitignore" {
		return client.WorkspaceFile{Content: h.ignored}, nil
	}
	return client.WorkspaceFile{}, errMentionFixture
}

func (h *mentionHost) ListWorkspaceDir(_ context.Context, _, _, path string) ([]client.WorkspaceDirEntry, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.listed = append(h.listed, path)
	return h.dirs[path], nil
}

func (h *mentionHost) asked() []string {
	h.mu.Lock()
	defer h.mu.Unlock()
	return slices.Clone(h.listed)
}

func newMentionFixture(t *testing.T) (*composerFixture, *mentionHost) {
	t.Helper()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, false)
	host := &mentionHost{
		ignored: "*.log\nbuild/\n",
		dirs: map[string][]client.WorkspaceDirEntry{
			".": {
				{Name: "internal", Kind: dirKindDir},
				{Name: mentionFileRouter, Kind: dirKindFile},
				{Name: ".env", Kind: dirKindFile},
				{Name: "build", Kind: dirKindDir},
				{Name: "run.log", Kind: dirKindFile},
			},
			"internal": {{Name: "routes", Kind: dirKindDir}, {Name: "router_test.go", Kind: dirKindFile}},
		},
	}
	w := newFileViewWorker(func() fileViewClient { return host })
	w.Start(t.Context())
	t.Cleanup(w.Stop)
	fx.sc.viewerWorker = w
	return fx, host
}

// awaitMention folds the worker's finished reads into the composer.
func awaitMention(t *testing.T, fx *composerFixture, n int) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	for range n {
		select {
		case res := <-fx.sc.viewerWorker.Results():
			fx.sc.applyFileViewResults([]fileResult{res})
		case <-ctx.Done():
			t.Fatal("the worker did not answer the @ read")
		}
	}
}

func TestMentionMenuListsTheRootFilteredAsYouType(t *testing.T) {
	t.Parallel()
	fx, host := newMentionFixture(t)
	root := mentionRoot{workspace: testWorkspace}
	var tokens []string

	pm := fx.c.mentionMenu(fx.sc, "see @ro", root, &tokens)
	if pm == nil || !pm.loading {
		t.Fatalf("first frame = %+v, want a loading menu while the reads are out", pm)
	}
	awaitMention(t, fx, 2)

	pm = fx.c.mentionMenu(fx.sc, "see @ro", root, &tokens)
	if got := suggestIDs(pm.items); !slices.Equal(got, []string{mentionFileRouter}) {
		t.Fatalf("@ro = %v, want router.go only (hidden, ignored and non-matching entries skipped)", got)
	}
	all := suggestIDs(fx.c.mentionMenu(fx.sc, "@", root, &tokens).items)
	if !slices.Equal(all, []string{"internal/", mentionFileRouter}) {
		t.Fatalf("@ = %v, want folders first, with .env, build/ and run.log skipped", all)
	}
	if icon := fx.c.mentionMenu(fx.sc, "@", root, &tokens).items[0].Icon; icon != kit.IconFolder {
		t.Fatalf("a folder row carries %q", icon)
	}

	// A folder prefix reads that folder only.
	fx.c.mentionMenu(fx.sc, "@internal/ro", root, &tokens)
	awaitMention(t, fx, 1)
	sub := fx.c.mentionMenu(fx.sc, "@internal/ro", root, &tokens)
	if got := suggestIDs(sub.items); !slices.Equal(got, []string{"internal/routes/", "internal/router_test.go"}) {
		t.Fatalf("@internal/ro = %v", got)
	}
	if asked := host.asked(); !slices.Contains(asked, "internal") || !slices.Contains(asked, ".gitignore") {
		t.Fatalf("host reads = %v", asked)
	}
}

func TestMentionNeverReadsOutsideTheRoot(t *testing.T) {
	t.Parallel()
	fx, host := newMentionFixture(t)
	root := mentionRoot{workspace: testWorkspace}
	var tokens []string
	for _, draft := range []string{"@../secret", "@/etc/passwd", "@a/../../b", `@a\b`} {
		pm := fx.c.mentionMenu(fx.sc, draft, root, &tokens)
		if pm == nil || len(pm.items) != 0 || pm.loading {
			t.Fatalf("%q = %+v, want an empty menu", draft, pm)
		}
	}
	if asked := host.asked(); len(asked) != 0 {
		t.Fatalf("the UI asked the host for %v, want no read for an escaping path", asked)
	}
	if got := fx.c.mentionMenu(fx.sc, "no mention here", root, &tokens); got != nil {
		t.Fatalf("a draft without @ has a mention menu: %+v", got)
	}
	if got := fx.c.mentionMenu(fx.sc, "@x", mentionRoot{}, &tokens); got != nil {
		t.Fatal("no workspace, no mention menu")
	}
}

func TestMentionChoiceInsertsATokenAndBackspaceDeletesIt(t *testing.T) {
	t.Parallel()
	var tokens []string
	text, reopen := applyMention("look at @ro", len("look at "), "internal/router.go", &tokens)
	if text != "look at @internal/router.go " || reopen || !slices.Equal(tokens, []string{"@internal/router.go "}) {
		t.Fatalf("file choice = %q reopen=%v tokens=%v", text, reopen, tokens)
	}
	text, reopen = applyMention("@in", 0, "internal/", &tokens)
	if text != "@internal/" || !reopen || len(tokens) != 1 {
		t.Fatalf("folder choice = %q reopen=%v tokens=%v: a folder keeps browsing", text, reopen, tokens)
	}

	fx, _ := newMentionFixture(t)
	fx.sc.openDraft(testWorkspace)
	d := fx.c.draft
	d.area.SetText("look at @internal/router.go ")
	d.mentionTokens = []string{"@internal/router.go "}
	h := newFrameRunner(t)
	frame := func() {
		h.frame(t, image.Pt(800, 600), func(gtx *layout.Context) {
			fx.c.layoutDraftComposer(h.env, gtx, fx.sc, true)
			gtx.Execute(key.FocusCmd{Tag: d.area.Tag()})
		})
	}
	frame()
	frame()
	h.router.Queue(key.Event{Name: key.NameDeleteBackward, State: key.Press})
	frame()
	if got := d.area.Text(); got != "look at " {
		t.Fatalf("draft = %q after Backspace, want the whole token removed", got)
	}
	if len(d.mentionTokens) != 0 {
		t.Fatalf("tokens = %v after the delete", d.mentionTokens)
	}

	// Backspace elsewhere is the editor's: the key is not claimed.
	d.area.SetText("plain text")
	frame()
	frame()
	h.router.Queue(key.Event{Name: key.NameDeleteBackward, State: key.Press})
	frame()
	if got := d.area.Text(); got != "plain text" && got != "plain tex" {
		t.Fatalf("draft = %q", got)
	}
}
