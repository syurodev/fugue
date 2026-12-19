package transcript

import (
	"strings"
	"testing"
)

func messageItem(b *rowBuilderT, kind Kind, text string, edit func(*RowItem)) RowItem {
	return b.make("m", kind, func(i *RowItem) {
		i.View.Text = text
		if edit != nil {
			edit(i)
		}
	})
}

func TestAMessageCarriesItsTextWithinTheCap(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	short := messageItem(b, UserMessage, "hello", nil)
	long := messageItem(b, AssistantMessage, strings.Repeat("é", MessageTextCap), nil)
	p := project(short, long)

	if m := p.Messages[short.ID]; m.Text != "hello" || m.Truncated || m.OmittedBytes != 0 || m.Note != "" || m.ShowMoreLabel != "" {
		t.Fatalf("a short message: %+v", m)
	}
	m := p.Messages[long.ID]
	if len(m.Text) > MessageTextCap || !strings.HasSuffix(m.Text, "é") || len(m.Text)%2 != 0 {
		t.Fatalf("the text is cut on a character boundary under the cap: %d bytes", len(m.Text))
	}
	assertCutWording(t, &m, uint64(max(2*MessageTextCap-len(m.Text), 0)))
}

func assertCutWording(t *testing.T, m *MessageText, omitted uint64) {
	t.Helper()
	if !m.Truncated || m.OmittedBytes != omitted || m.Note != noteCut || m.ShowMoreLabel != labelShowMore {
		t.Fatalf("a long message says what it left out: %+v", m)
	}
}

func TestTheDisplayCutOfTheViewIsCarried(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	cut := messageItem(b, AssistantMessage, "view cut", func(i *RowItem) { i.View.Truncated, i.View.OmittedBytes = true, 900 })
	if m := project(cut).Messages[cut.ID]; !m.Truncated || m.OmittedBytes != 900 || m.ShowMoreLabel != labelShowMore {
		t.Fatalf("the display cut of the view is carried: %+v", m)
	}
}

func TestOnlyVisibleMessagesCarryText(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	tool := b.bash("t1")
	thought := b.thought("thinking", nil)
	p := project(tool, thought, messageItem(b, UserMessage, "hi", nil))
	if len(p.Messages) != 1 {
		t.Fatalf("only the message carries text: %v", p.Messages)
	}
}

func TestAnnotationsAreReadFromTheBoundedText(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	text := strings.Repeat("x", MessageTextCap) + " [late](https://example.com/late)"
	item := messageItem(b, AssistantMessage, text, nil)
	p := project(item)
	if a := p.Specs[item.ID].Annotations; a != nil && len(a.Links) != 0 {
		t.Fatalf("a link past the cap is not annotated: %+v", a.Links)
	}
}

func TestTheResponseBudgetServesTheNewestTextFirst(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	items := []RowItem{
		messageItem(b, UserMessage, strings.Repeat("a", 100), nil),
		messageItem(b, AssistantMessage, strings.Repeat("b", 100), nil),
		messageItem(b, UserMessage, strings.Repeat("c", 100), nil),
	}
	p := Project(items, ProjectOptions{TextBudget: 250})
	oldest, mid, newest := p.Messages[items[0].ID], p.Messages[items[1].ID], p.Messages[items[2].ID]
	if newest.Text == "" || mid.Text == "" {
		t.Fatalf("the newest items fit: %+v %+v", mid, newest)
	}
	if oldest.Text != "" || !oldest.TextOmitted || oldest.Placeholder != noteLoading || oldest.Truncated {
		t.Fatalf("the oldest is flagged and carries no text: %+v", oldest)
	}
	if got := Project(items, ProjectOptions{TextBudget: 300}).Messages[items[0].ID]; got.TextOmitted || got.Text == "" {
		t.Fatalf("a text that fits the budget exactly is carried: %+v", got)
	}
}

func TestALockedMessageCarriesNoText(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	item := messageItem(b, UserMessage, "secret", func(i *RowItem) { i.Locked = true })
	item.View.Text = "" // a locked item is built without its view
	m := project(item).Messages[item.ID]
	if m.Text != "" || !m.Locked || m.Placeholder != noteLocked {
		t.Fatalf("locked message: %+v", m)
	}
	leak := messageItem(b, UserMessage, "secret", func(i *RowItem) { i.Locked = true })
	if got := project(leak).Messages[leak.ID]; got.Text != "" {
		t.Fatalf("a locked item never carries text even if its view holds some: %+v", got)
	}
}

func TestAStreamingMessageSaysSo(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	item := messageItem(b, AssistantMessage, "so far", func(i *RowItem) { i.Streaming = true })
	if m := project(item).Messages[item.ID]; !m.Streaming || m.Text != "so far" {
		t.Fatalf("streaming message: %+v", m)
	}
}
