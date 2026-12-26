package workitems

import "time"

type rpSnapshotView struct {
	Source         SnapshotSource    `json:"source"`
	StatusName     string            `json:"status_name"`
	StatusCategory StatusCategory    `json:"status_category"`
	FetchedAt      int64             `json:"fetched_at_ms"`
	Title          string            `json:"title"`
	Assignee       string            `json:"assignee"`
	Fields         map[string]string `json:"fields"`
}

type rpLinkView struct {
	LinkID     string         `json:"link_id"`
	ItemID     string         `json:"item_id"`
	TargetKind LinkTargetKind `json:"target_kind"`
	TargetRef  string         `json:"target_ref"`
	Source     LinkSource     `json:"source"`
	State      LinkState      `json:"state"`
	FirstAt    int64          `json:"first_at_ms"`
	LastAt     int64          `json:"last_at_ms"`
}

type rpSummaryView struct {
	ItemID       string          `json:"item_id"`
	Kind         Kind            `json:"kind"`
	ExternalKey  string          `json:"external_key"`
	ExternalSite string          `json:"external_site"`
	BoardKey     string          `json:"board_key"`
	WorkspaceID  string          `json:"workspace_id"`
	Status       StatusCategory  `json:"status"`
	ArchivedAt   *int64          `json:"archived_at_ms"`
	Revision     uint64          `json:"revision"`
	CreatedAt    int64           `json:"created_at_ms"`
	UpdatedAt    int64           `json:"updated_at_ms"`
	VaultLocked  bool            `json:"vault_locked"`
	Title        string          `json:"title"`
	Snapshot     *rpSnapshotView `json:"snapshot"`
}

type rpStepView struct {
	StepID   string `json:"step_id"`
	Position int    `json:"position"`
	Done     bool   `json:"done"`
	Content  string `json:"content"`
}

type rpNoteView struct {
	Revision uint64 `json:"revision"`
	Markdown string `json:"markdown"`
}

type rpItemView struct {
	rpSummaryView
	Roots []string     `json:"roots"`
	Links []rpLinkView `json:"links"`
	Steps []rpStepView `json:"steps"`
	Note  *rpNoteView  `json:"note"`
}

type rpCreatedView struct {
	Created bool       `json:"created"`
	Item    rpItemView `json:"item"`
}

type rpPageView struct {
	Items      []rpSummaryView `json:"items"`
	NextCursor string          `json:"next_cursor"`
}

type rpTopicView struct {
	Items       []rpSummaryView `json:"items"`
	Sequence    int64           `json:"sequence"`
	VaultLocked bool            `json:"vault_locked"`
}

type rpChangeView struct {
	Sequence    int64  `json:"sequence"`
	ItemID      string `json:"item_id"`
	WorkspaceID string `json:"workspace_id"`
	Kind        string `json:"kind"`
	At          int64  `json:"at_ms"`
}

type rpBoardView struct {
	WorkspaceID string `json:"workspace_id"`
	KeyPrefix   string `json:"key_prefix"`
	NextNumber  int64  `json:"next_number"`
	Revision    uint64 `json:"revision"`
}

type rpRefView struct {
	ItemID       string `json:"item_id"`
	WorkspaceID  string `json:"workspace_id"`
	ExternalSite string `json:"external_site"`
}

func rpOptionalMillis(at *time.Time) *int64 {
	if at == nil {
		return nil
	}
	millis := at.UnixMilli()
	return &millis
}

func rpViewSnapshot(s *Snapshot) *rpSnapshotView {
	if s == nil {
		return nil
	}
	fields := map[string]string{}
	for name, value := range s.Fields {
		fields[name] = value
	}
	return &rpSnapshotView{
		Source: s.Source, StatusName: s.StatusName, StatusCategory: s.StatusCategory,
		FetchedAt: s.FetchedAt.UnixMilli(), Title: s.Title, Assignee: s.Assignee, Fields: fields,
	}
}

func rpViewLink(l *Link) rpLinkView {
	return rpLinkView{
		LinkID: l.LinkID, ItemID: l.ItemID, TargetKind: l.TargetKind, TargetRef: l.TargetRef,
		Source: l.Source, State: l.State, FirstAt: l.FirstAt.UnixMilli(), LastAt: l.LastAt.UnixMilli(),
	}
}

func rpViewSummary(s *WorkItemSummary) rpSummaryView {
	return rpSummaryView{
		ItemID: s.ItemID, Kind: s.Kind, ExternalKey: s.ExternalKey, ExternalSite: s.ExternalSite,
		BoardKey: s.BoardKey, WorkspaceID: s.WorkspaceID, Status: s.StatusCategory,
		ArchivedAt: rpOptionalMillis(s.ArchivedAt), Revision: s.Revision, CreatedAt: s.CreatedAt.UnixMilli(),
		UpdatedAt: s.UpdatedAt.UnixMilli(), VaultLocked: s.VaultLocked, Title: s.Title, Snapshot: rpViewSnapshot(s.Snapshot),
	}
}

func rpViewSummaries(items []WorkItemSummary) []rpSummaryView {
	out := make([]rpSummaryView, 0, len(items))
	for i := range items {
		out = append(out, rpViewSummary(&items[i]))
	}
	return out
}

func rpViewItem(w *WorkItem) rpItemView {
	view := rpItemView{
		rpSummaryView: rpViewSummary(&WorkItemSummary{
			ItemID: w.ItemID, Kind: w.Kind, ExternalKey: w.ExternalKey, ExternalSite: w.ExternalSite, BoardKey: w.BoardKey,
			WorkspaceID: w.WorkspaceID, StatusCategory: w.StatusCategory, ArchivedAt: w.ArchivedAt, Revision: w.Revision,
			CreatedAt: w.CreatedAt, UpdatedAt: w.UpdatedAt, VaultLocked: w.VaultLocked, Title: w.Title, Snapshot: w.Snapshot,
		}),
		Roots: append([]string{}, w.Roots...), Links: make([]rpLinkView, 0, len(w.Links)), Steps: make([]rpStepView, 0, len(w.Steps)),
	}
	for i := range w.Links {
		view.Links = append(view.Links, rpViewLink(&w.Links[i]))
	}
	for _, s := range w.Steps {
		view.Steps = append(view.Steps, rpStepView(s))
	}
	if w.Note != nil {
		view.Note = &rpNoteView{Revision: w.Note.Revision, Markdown: w.Note.Markdown}
	}
	return view
}

func rpViewRefs(refs []ItemRefMatch) []rpRefView {
	out := make([]rpRefView, 0, len(refs))
	for _, r := range refs {
		out = append(out, rpRefView(r))
	}
	return out
}

func rpAnswerItem(w *WorkItem, err error) (any, error) {
	if err != nil {
		return nil, err
	}
	return rpViewItem(w), nil
}

func rpAnswerLink(l *Link, err error) (any, error) {
	if err != nil {
		return nil, err
	}
	return rpViewLink(l), nil
}
