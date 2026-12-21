package app

// The host's memory of which remote images a session's messages show (FUG-549). When the rows projection
// annotates an image as remote and allowed, its address is recorded here, so ReadRemoteImage answers from a
// small set in O(1) and scans the stored transcript only on a miss. A miss that the scan could not confirm is
// remembered for a minute, so a client asking for an address the session never showed costs one scan.

import (
	"container/list"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/urlpolicy"
)

const (
	// imageVerdictKeep bounds the shown addresses kept per session, least recently used first out.
	imageVerdictKeep = 512
	// imageDenyKeep and imageDenyTTL bound the addresses remembered as not shown.
	imageDenyKeep = 64
	imageDenyTTL  = time.Minute
	// imageVerdictSessions bounds how many sessions keep a set; a session leaves it when it closes.
	imageVerdictSessions = 256
)

type imageVerdicts struct {
	clock    clock.Clock
	mu       sync.Mutex
	sessions map[string]*verdictSet
	order    *list.List // sessions, most recently used first
}

type verdictSet struct {
	session string
	elem    *list.Element
	shown   *list.List // of string, most recently used first
	byURL   map[string]*list.Element
	denied  map[string]time.Time
}

func newImageVerdicts(clk clock.Clock) *imageVerdicts {
	return &imageVerdicts{clock: clk, sessions: map[string]*verdictSet{}, order: list.New()}
}

// set returns the session's set, making it; the caller holds the lock.
func (v *imageVerdicts) set(session string) *verdictSet {
	if s, ok := v.sessions[session]; ok {
		v.order.MoveToFront(s.elem)
		return s
	}
	s := &verdictSet{session: session, shown: list.New(), byURL: map[string]*list.Element{}, denied: map[string]time.Time{}}
	s.elem = v.order.PushFront(s)
	v.sessions[session] = s
	for len(v.sessions) > imageVerdictSessions {
		if oldest, ok := v.order.Back().Value.(*verdictSet); ok {
			v.dropLocked(oldest.session)
		}
	}
	return s
}

// lookup says whether src is known as shown (shown) or recently known as not shown (denied).
func (v *imageVerdicts) lookup(session, src string) (shown, denied bool) {
	v.mu.Lock()
	defer v.mu.Unlock()
	s, ok := v.sessions[session]
	if !ok {
		return false, false
	}
	if el, ok := s.byURL[src]; ok {
		s.shown.MoveToFront(el)
		return true, false
	}
	if until, ok := s.denied[src]; ok {
		if v.clock.Now().Before(until) {
			return false, true
		}
		delete(s.denied, src)
	}
	return false, false
}

func (v *imageVerdicts) recordShown(session, src string) {
	v.mu.Lock()
	defer v.mu.Unlock()
	s := v.set(session)
	delete(s.denied, src)
	if el, ok := s.byURL[src]; ok {
		s.shown.MoveToFront(el)
		return
	}
	s.byURL[src] = s.shown.PushFront(src)
	for s.shown.Len() > imageVerdictKeep {
		oldest := s.shown.Back()
		if key, ok := oldest.Value.(string); ok {
			delete(s.byURL, key)
		}
		s.shown.Remove(oldest)
	}
}

func (v *imageVerdicts) recordDenied(session, src string) {
	v.mu.Lock()
	defer v.mu.Unlock()
	s := v.set(session)
	now := v.clock.Now()
	if len(s.denied) >= imageDenyKeep {
		for key, until := range s.denied {
			if !now.Before(until) {
				delete(s.denied, key)
			}
		}
		if len(s.denied) >= imageDenyKeep {
			return
		}
	}
	s.denied[src] = now.Add(imageDenyTTL)
}

// drop forgets a session, when it closes.
func (v *imageVerdicts) drop(session string) {
	v.mu.Lock()
	defer v.mu.Unlock()
	v.dropLocked(session)
}

func (v *imageVerdicts) dropLocked(session string) {
	if s, ok := v.sessions[session]; ok {
		v.order.Remove(s.elem)
		delete(v.sessions, session)
	}
}

// recordImages remembers every remote, allowed image that a window of rows annotates.
func (t *Transcripts) recordImages(session string, result *TranscriptRowsResult) {
	for i := range result.Items {
		annotations := result.Items[i].Spec.Annotations
		if annotations == nil {
			continue
		}
		for j := range annotations.Images {
			if image := &annotations.Images[j]; image.Kind == string(urlpolicy.KindRemote) && image.Allowed {
				t.imageVerdicts.recordShown(session, image.Src)
			}
		}
	}
}
