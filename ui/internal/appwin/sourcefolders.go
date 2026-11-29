package appwin

import (
	"fmt"
	"path/filepath"
	"slices"
	"strings"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/folderpicker"
	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/workspace"
)

// The shared source-folder list (FUG-115): the rows the new-workspace and
// add-folders dialogs turn into roots. Add runs the desktop's native chooser
// through the window's folder picker and appends the chosen folder; the
// typed path field is the fallback for a desktop without a picker or a user
// who prefers typing. A path already in the list, or already a root of the
// workspace, is refused inline. Every picked path is data: the host still
// enforces every root rule when the rows are added.

// sourceFolders is the list's long-lived state, one instance per dialog. It
// changes only on the window goroutine.
type sourceFolders struct {
	rows []*sourceRow
	// add is the picker's Add folder button (the folder-plus icon); reveal is
	// the "Enter a path" link; typedAdd adds the typed path's row.
	add, reveal, typedAdd *kit.ButtonState
	typed                 *kit.TextFieldState
	// typedErr is the typed field's refusal, shown only after an add
	// attempt on it; refused is the list-level refusal (a repeated path, a
	// failed pick); a host error lives on the row it belongs to.
	typedErr, refused string
	// noPicker marks a desktop whose probe found no chooser: the path field
	// opens with a short note. typedOpen marks the revealed field.
	noPicker, typedOpen bool
	// picking marks a pick in flight; picker is the window's worker.
	picking bool
	picker  *folderpicker.Picker
	// onRemove is the dialog's remove step: it keeps the add chain pointing
	// at the row that took the removed one's place, or asks before removing
	// an existing root (FUG-120). Nil removes the row outright.
	onRemove func(i int)
	// rowExtra draws the settings dialog's per-row block under a row — the
	// removal confirmation, or the removed marker with Undo (FUG-120). Nil
	// in the create and add dialogs.
	rowExtra func(env *kit.Env, s *folderStack, i int, row *sourceRow)
	// roots are the workspace's existing roots: duplicates against them are
	// refused and their names count for the uniqueness suffix. Empty in the
	// create dialog, whose workspace does not exist yet.
	roots []workspace.Root
}

// sourceRow is one row's long-lived state: the folder's path, the
// inline-editable root name, the access pick and the remove button. An
// existing root's row carries its origin, so the settings dialog can tell a
// rename or an access change from an add, and confirm before it marks the
// row removed (FUG-120).
type sourceRow struct {
	path      string
	name      *kit.TextFieldState
	access    *kit.SelectState
	accessSel string
	rm        *kit.IconButtonState
	// origin is the workspace root the row prefills from; nil is a new row
	// the save will add. removed marks a confirmed removal, applied when the
	// dialog saves; confirming marks the inline confirmation those rows ask
	// first. confirmRm, keep and undo are the block's buttons, built lazily.
	origin      *workspace.Root
	removed     bool
	confirming  bool
	confirmRm   *kit.ButtonState
	keep, undo  *kit.ButtonState
	// err is the host's typed answer when this row's add failed: the repair
	// prompt rides the row it belongs to.
	err string
}

func newSourceFolders() sourceFolders {
	return sourceFolders{
		add:      kit.NewButtonState(),
		reveal:   kit.NewButtonState(),
		typedAdd: kit.NewButtonState(),
		typed:    kit.NewTextFieldState(),
	}
}

// setPicker arms the list with the window's worker and the desktop's answer:
// without a picker — or on a desktop whose probe found no chooser — the
// typed field opens with the fallback note.
func (f *sourceFolders) setPicker(p *folderpicker.Picker) {
	f.picker = p
	f.noPicker = p == nil || (p.Probed() && p.First() == folderpicker.HelperNone)
}

// reset clears the list for a dialog's fresh open, keeping the workspace's
// roots as the duplicate and uniqueness context.
func (f *sourceFolders) reset(roots []workspace.Root) {
	f.rows = nil
	f.roots = roots
	f.refused, f.typedErr = "", ""
	f.typed.SetText("")
	f.typedOpen = f.noPicker
	f.picking = false
}

// seed clears the list and prefills one row per workspace root (FUG-120):
// the settings dialog edits the workspace's roots in place, so every row
// carries its origin and the roots are the duplicate context until a row's
// removal is confirmed.
func (f *sourceFolders) seed(roots []workspace.Root) {
	f.reset(nil)
	for _, root := range roots {
		origin := root
		row := &sourceRow{
			path:      origin.Path,
			accessSel: origin.Access,
			origin:    &origin,
			name:      kit.NewTextFieldState(),
			access:    kit.NewSelectState(),
			rm:        kit.NewIconButtonState(),
		}
		row.name.SetText(origin.Name)
		f.rows = append(f.rows, row)
	}
	f.roots = slices.Clone(roots)
}

// syncRoots rebuilds the duplicate context from the rows' origins, dropping
// the roots whose removal is confirmed: their paths and names are free again
// (FUG-120).
func (f *sourceFolders) syncRoots() {
	f.roots = f.roots[:0]
	for _, row := range f.rows {
		if row.origin != nil && !row.removed {
			f.roots = append(f.roots, *row.origin)
		}
	}
}

// markRemoved records a confirmed removal of an existing root's row: the row
// stays in the list until the dialog saves, and its root leaves the
// duplicate context at once (FUG-120).
func (f *sourceFolders) markRemoved(i int) {
	if i < 0 || i >= len(f.rows) {
		return
	}
	f.rows[i].removed, f.rows[i].confirming = true, false
	f.syncRoots()
}

// undoRemoved restores a row whose removal was confirmed but not saved.
func (f *sourceFolders) undoRemoved(i int) {
	if i < 0 || i >= len(f.rows) {
		return
	}
	f.rows[i].removed = false
	f.syncRoots()
}

// addPath appends the folder as a row named after it, refusing a path the
// list or the workspace already holds. A confirmed-removal row's path is
// free: its root leaves the workspace when the dialog saves.
func (f *sourceFolders) addPath(path string) {
	path = strings.TrimSpace(path)
	if path == "" {
		return
	}
	for _, row := range f.rows {
		if !row.removed && row.path == path {
			f.refused = "That folder is already in the list."
			return
		}
	}
	for _, root := range f.roots {
		if root.Path == path {
			f.refused = "That folder is already a root of this workspace."
			return
		}
	}
	f.rows = append(f.rows, &sourceRow{
		path:      path,
		name:      kit.NewTextFieldState(),
		access:    kit.NewSelectState(),
		accessSel: defaultAccess,
		rm:        kit.NewIconButtonState(),
	})
	f.rows[len(f.rows)-1].name.SetText(f.uniqueName(baseName(path)))
	f.refused = ""
}

// baseName is the folder's own name: the default root name's base.
func baseName(path string) string {
	return filepath.Base(path)
}

// defaultAccess is the access a fresh row starts at, and the two values the
// host's schema accepts name the row's pick.
const (
	defaultAccess = "rw"
)

// accessOptions is the access pick's options, the row's and the edit form's
// alike.
func accessOptions() []kit.SelectOption {
	return []kit.SelectOption{
		{ID: client.RootAccessRW, Label: "Read & write"},
		{ID: client.RootAccessRO, Label: "Read only"},
	}
}

// uniqueName suffixes the base with the smallest number that frees it within
// the workspace: the list's live rows plus its existing roots'. A confirmed
// removal frees its name at once (FUG-120).
func (f *sourceFolders) uniqueName(base string) string {
	taken := make(map[string]bool, len(f.rows)+len(f.roots))
	for _, row := range f.rows {
		if !row.removed {
			taken[row.name.Text()] = true
		}
	}
	for _, root := range f.roots {
		taken[root.Name] = true
	}
	if !taken[base] {
		return base
	}
	for n := 2; ; n++ {
		name := fmt.Sprintf("%s-%d", base, n)
		if !taken[name] {
			return name
		}
	}
}

// remove drops one row; a chain waiting on it continues from the row that
// takes its place, which the dialog's onRemove keeps its index honest about.
func (f *sourceFolders) remove(i int) {
	if i < 0 || i >= len(f.rows) {
		return
	}
	f.rows = append(f.rows[:i], f.rows[i+1:]...)
}

// pick runs the native chooser off the dialog; the result lands on the frame
// loop in picked.
func (f *sourceFolders) pick() {
	if f.picking || f.picker == nil {
		return
	}
	if f.picker.Pick() {
		f.picking = true
	}
}

// picked folds one pick result in: a cancel changes nothing, a failure is
// refused inline, and a chosen folder becomes a row.
func (f *sourceFolders) picked(res folderpicker.Result) {
	f.picking = false
	switch {
	case res.Cancelled:
		return
	case res.Err != nil:
		f.refused = res.Err.Error()
	default:
		f.addPath(res.Path)
	}
}

// revealTyped opens the fallback path field.
func (f *sourceFolders) revealTyped() {
	f.typedOpen = true
}

// addTyped adds the typed path's row. An empty field refuses only after the
// attempt: the dialog opens silent.
func (f *sourceFolders) addTyped() {
	if !f.typedOpen {
		return
	}
	path := strings.TrimSpace(f.typed.Text())
	if path == "" {
		f.typedErr = "Type the folder's absolute path"
		return
	}
	f.typedErr = ""
	f.addPath(path)
	if f.refused == "" {
		f.typed.SetText("")
	}
}

// dirty reports input the dialog would lose on an Escape: rows, or a typed
// path not yet added.
func (f *sourceFolders) dirty() bool {
	if len(f.rows) > 0 {
		return true
	}
	return f.typedOpen && f.typed.Text() != ""
}
