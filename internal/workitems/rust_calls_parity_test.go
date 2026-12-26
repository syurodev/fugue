package workitems

import (
	"context"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
)

// rpCall makes one operation and returns the view of its answer.
type rpCall func(context.Context, *rpOp) (any, error)

// calls are the operations of script.json by name.
func (h *rpHarness) calls(t *testing.T) map[string]rpCall {
	t.Helper()
	out := map[string]rpCall{}
	for _, group := range []map[string]rpCall{h.hostCalls(), h.writeCalls(), h.changeCalls(), h.readCalls(), h.lookupCalls()} {
		for name, call := range group {
			out[name] = call
		}
	}
	return out
}

func (h *rpHarness) hostCalls() map[string]rpCall {
	return map[string]rpCall{
		"advance": func(_ context.Context, op *rpOp) (any, error) {
			h.clk.Advance(time.Duration(op.Advance) * time.Millisecond)
			return nil, nil
		},
		"lock": func(context.Context, *rpOp) (any, error) {
			h.vault.Lock()
			return nil, nil
		},
		"unlock": func(ctx context.Context, _ *rpOp) (any, error) {
			return nil, h.vault.Unlock(ctx, redact.NewSecret(cheapvault.MasterPassword))
		},
	}
}

func (h *rpHarness) writeCalls() map[string]rpCall {
	s := h.store
	return map[string]rpCall{
		"create_local": func(ctx context.Context, op *rpOp) (any, error) {
			item, err := s.CreateLocalItem(ctx, &CreateLocalInput{
				WorkspaceID: op.Workspace, WorkspaceName: op.WorkspaceName, KeyPrefixOverride: op.Prefix,
				Title: op.Title, StatusCategory: StatusCategory(op.Status),
			})
			return rpAnswerItem(&item, err)
		},
		"jira": func(ctx context.Context, op *rpOp) (any, error) {
			item, created, err := s.GetOrCreateJiraItem(ctx, op.Workspace, op.Site, op.Key)
			if err != nil {
				return nil, err
			}
			return rpCreatedView{Created: created, Item: rpViewItem(&item)}, nil
		},
		"snapshot": func(ctx context.Context, op *rpOp) (any, error) {
			return nil, s.UpsertSnapshot(ctx, op.Item, &Snapshot{
				Source: SnapshotSource(op.Source), StatusName: op.StatusName, StatusCategory: StatusCategory(op.Status),
				FetchedAt: time.UnixMilli(op.FetchedAt).UTC(), Title: op.Title, Assignee: op.Assignee, Fields: op.Fields,
			})
		},
		"link": func(ctx context.Context, op *rpOp) (any, error) {
			link, err := s.LinkItem(ctx, &LinkInput{
				ItemID: op.Item, TargetKind: LinkTargetKind(op.TargetKind), TargetRef: op.TargetRef,
				Source: LinkSource(op.Source), State: LinkState(op.State),
			})
			return rpAnswerLink(&link, err)
		},
		"dismiss": func(ctx context.Context, op *rpOp) (any, error) {
			link, err := s.DismissLink(ctx, DismissInput{ItemID: op.Item, TargetKind: LinkTargetKind(op.TargetKind), TargetRef: op.TargetRef})
			return rpAnswerLink(&link, err)
		},
	}
}

func (h *rpHarness) changeCalls() map[string]rpCall {
	s := h.store
	return map[string]rpCall{
		"roots": func(ctx context.Context, op *rpOp) (any, error) {
			item, err := s.SetRoots(ctx, op.Item, op.Rev, op.Roots)
			return rpAnswerItem(&item, err)
		},
		"steps": func(ctx context.Context, op *rpOp) (any, error) {
			steps := make([]StepInput, len(op.Steps))
			for i, step := range op.Steps {
				steps[i] = StepInput(step)
			}
			item, err := s.UpdateSteps(ctx, op.Item, op.Rev, steps)
			return rpAnswerItem(&item, err)
		},
		"note": func(ctx context.Context, op *rpOp) (any, error) {
			note, err := s.UpdateNote(ctx, op.Item, op.Rev, op.Markdown)
			if err != nil {
				return nil, err
			}
			return rpNoteView(note), nil
		},
		"status": func(ctx context.Context, op *rpOp) (any, error) {
			item, err := s.SetLocalStatus(ctx, op.Item, op.Rev, StatusCategory(op.Status))
			return rpAnswerItem(&item, err)
		},
		"archive": func(ctx context.Context, op *rpOp) (any, error) {
			item, err := s.ArchiveWorkItem(ctx, op.Item, op.Rev)
			return rpAnswerItem(&item, err)
		},
		"restore": func(ctx context.Context, op *rpOp) (any, error) {
			item, err := s.RestoreWorkItem(ctx, op.Item, op.Rev)
			return rpAnswerItem(&item, err)
		},
		"pr_updated": func(ctx context.Context, op *rpOp) (any, error) {
			return nil, s.RecordPRUpdated(ctx, op.Item)
		},
	}
}

func (h *rpHarness) readCalls() map[string]rpCall {
	s := h.store
	filter := func(op *rpOp) *ListFilter {
		return &ListFilter{
			WorkspaceID: op.Workspace, IncludeArchived: op.Archived, StatusCategory: StatusCategory(op.Status),
			View: ListView(op.View), Cursor: op.Cursor, Limit: op.Limit,
		}
	}
	return map[string]rpCall{
		"get": func(ctx context.Context, op *rpOp) (any, error) {
			item, err := s.GetWorkItem(ctx, op.Item)
			return rpAnswerItem(&item, err)
		},
		"list": func(ctx context.Context, op *rpOp) (any, error) {
			page, err := s.ListWorkItemsPage(ctx, filter(op))
			if err != nil {
				return nil, err
			}
			return rpPageView{Items: rpViewSummaries(page.Items), NextCursor: page.NextCursor}, nil
		},
		"walk": func(ctx context.Context, op *rpOp) (any, error) {
			return h.walk(ctx, filter(op))
		},
		"topic": func(ctx context.Context, _ *rpOp) (any, error) {
			snap, err := s.TopicSnapshot(ctx)
			if err != nil {
				return nil, err
			}
			return rpTopicView{Items: rpViewSummaries(snap.Items), Sequence: snap.Sequence, VaultLocked: snap.VaultLocked}, nil
		},
		"changes": func(ctx context.Context, op *rpOp) (any, error) {
			return h.changes(ctx, op.After)
		},
	}
}

func (h *rpHarness) walk(ctx context.Context, filter *ListFilter) (any, error) {
	pages := []rpPageView{}
	for {
		page, err := h.store.ListWorkItemsPage(ctx, filter)
		if err != nil {
			return nil, err
		}
		pages = append(pages, rpPageView{Items: rpViewSummaries(page.Items), NextCursor: page.NextCursor})
		if filter.Cursor = page.NextCursor; filter.Cursor == "" {
			return pages, nil
		}
	}
}

func (h *rpHarness) changes(ctx context.Context, after int64) (any, error) {
	changes, err := h.store.ChangesSince(ctx, after)
	if err != nil {
		return nil, err
	}
	out := make([]rpChangeView, 0, len(changes))
	for _, c := range changes {
		out = append(out, rpChangeView{Sequence: c.Sequence, ItemID: c.ItemID, WorkspaceID: c.WorkspaceID, Kind: c.Kind, At: c.At.UnixMilli()})
	}
	return out, nil
}

func (h *rpHarness) lookupCalls() map[string]rpCall {
	s := h.store
	return map[string]rpCall{
		"board": func(ctx context.Context, op *rpOp) (any, error) {
			b, err := s.GetBoard(ctx, op.Workspace)
			if err != nil {
				return nil, err
			}
			return rpBoardView(b), nil
		},
		"find_local": func(ctx context.Context, op *rpOp) (any, error) {
			refs, err := s.FindLocalByKey(ctx, op.Workspace, op.Key)
			if err != nil {
				return nil, err
			}
			return rpViewRefs(refs), nil
		},
		"find_jira": func(ctx context.Context, op *rpOp) (any, error) {
			refs, err := s.FindJiraByKey(ctx, op.Key)
			if err != nil {
				return nil, err
			}
			return rpViewRefs(refs), nil
		},
		// The one configured project is the key of the operation.
		"known": func(ctx context.Context, op *rpOp) (any, error) {
			known, err := s.KnownProjects(ctx, []string{op.Key})
			if err != nil {
				return nil, err
			}
			out := map[string]bool{}
			for _, project := range op.Roots {
				out[project] = known.Has(project)
			}
			return out, nil
		},
	}
}
