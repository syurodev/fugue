package appwin

import (
	"fmt"
	"image"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/glwin"
	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/shottest"
)

const (
	shotSessionBottom   = "session-items-bottom"
	shotSessionScrolled = "session-items-scrolled"
)

func sessionItemShotScenes() []string { return []string{shotSessionBottom, shotSessionScrolled} }

func sessionItemShotSpecs() []shotSpec {
	variants := []struct {
		suffix  string
		light   bool
		uiScale float32
	}{
		{shotLight100, true, 1.0},
		{shotDark100, false, 1.0},
		{shotLight125, true, 1.25},
		{shotDark125, false, 1.25},
	}
	specs := make([]shotSpec, 0, 2*len(variants))
	for _, scene := range sessionItemShotScenes() {
		for _, v := range variants {
			specs = append(specs, shotSpec{name: scene + "-" + v.suffix, scene: scene, light: v.light, uiScale: v.uiScale})
		}
	}
	return specs
}

// draftSessionShotItems mirrors the FUG-131 session: per turn a user message,
// three unsupported_event notices, reasoning, an assistant reply, two quota
// rows, usage and a turn diff; the last turn adds a failed tool call.
func draftSessionShotItems() []client.TranscriptItem {
	var items []client.TranscriptItem
	seq := uint64(0)
	add := func(turn, kind string, md client.TranscriptMetadata, text string) {
		seq++
		items = append(items, client.TranscriptItem{
			ItemID: fmt.Sprintf("%s-%d", turn, seq), TurnID: turn, Kind: kind, Sequence: seq, Revision: 1,
			Metadata: md, View: client.TranscriptView{Text: text},
		})
	}
	for _, turn := range []string{"t1", "t2", "t3"} {
		add(turn, shotUserMessage, client.TranscriptMetadata{}, "please look into the failing build")
		for range 3 {
			add(turn, "notice", client.TranscriptMetadata{Code: "unsupported_event", Level: "info"}, "")
		}
		add(turn, "reasoning", client.TranscriptMetadata{}, "thinking about the build")
		reply := "Short reply."
		if turn == "t2" {
			reply = strings.Repeat("A long assistant reply that wraps over many lines. ", 60)
		}
		if turn == "t3" {
			add(turn, "tool_call", client.TranscriptMetadata{Tool: "ToolSearch", Status: "failed"}, "")
		}
		add(turn, "assistant_message", client.TranscriptMetadata{}, reply)
		add(turn, "quota", client.TranscriptMetadata{Window: "5h", Used: 0.2}, "")
		add(turn, "quota", client.TranscriptMetadata{Window: "7d", Used: 0.1}, "")
		add(turn, "usage", client.TranscriptMetadata{InputTokens: 10, OutputTokens: 20}, "")
		add(turn, "turn_diff", client.TranscriptMetadata{FilesModified: 1}, "")
	}
	return items
}

func buildSessionScrollScreens(t *testing.T) *screens {
	t.Helper()
	sc := buildTranscriptShotScreens(t, shotTranscriptItems)
	tr := session.NewTranscript(transcriptShotSess)
	tr.ApplyNewestPage(draftSessionShotItems())
	sc.transcripts[transcriptShotSess] = tr
	delete(sc.views, transcriptShotSess) // a fresh view follows the newest item
	return sc
}

// buildSessionItemShotScreens opens a session with items in the main slot under
// the composer. The scrolled scene anchors the second turn, so the reader is
// away from the newest edge and "Latest" shows.
func buildSessionItemShotScreens(t *testing.T, scene string) *screens {
	t.Helper()
	sc := buildSessionScrollScreens(t)
	if scene == shotSessionScrolled {
		// A fresh view follows the newest item from its first frame on, so lay
		// one frame out before the reader's own anchor on the second turn.
		f := &sessionFrames{t: t, env: newAccountsTestEnv(t, true, 1.0), sc: sc, size: image.Pt(shotWindowW, shotWindowH), now: time.Unix(1_700_000_000, 0)}
		f.frame()
		f.frame()
		delete(sc.reopenAnchor, transcriptShotSess)
		sc.viewFor(transcriptShotSess).AnchorTurn("t2-11")
	}
	return sc
}

func TestSessionItemShots(t *testing.T) {
	t.Parallel()
	win, err := glwin.Open(shotWindowW, shotWindowH)
	if err != nil {
		t.Fatalf("open headless window: %v", err)
	}
	rendered := map[string]*image.RGBA{}
	for _, spec := range sessionItemShotSpecs() {
		env := newAccountsTestEnv(t, spec.light, spec.uiScale)
		sc := buildSessionItemShotScreens(t, spec.scene)
		sc.osAppearance = newShotAppearanceSource(spec.light)
		img := renderShotFrames(t, win, env, sc, image.Pt(shotWindowW, shotWindowH), spec.name)
		shottest.Compare(t, spec.name, img)
		if isUniformRGBA(img) {
			t.Fatalf("shot %s is blank/uniform", spec.name)
		}
		if shown := sc.viewFor(transcriptShotSess).LatestShown(); shown != (spec.scene == shotSessionScrolled) {
			t.Fatalf("shot %s: Latest shown = %v", spec.name, shown)
		}
		rendered[spec.name] = img
	}
	for _, scene := range sessionItemShotScenes() {
		if !imagesDifferRGBA(rendered[scene+"-light-ui100"], rendered[scene+"-dark-ui100"]) {
			t.Fatalf("%s light and dark shots are identical", scene)
		}
	}
}
