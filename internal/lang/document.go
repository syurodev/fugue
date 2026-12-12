package lang

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Sync tells the server the text of a buffer that is not saved (textDocument
// didOpen, then didChange with the whole text), or that the document is closed
// (didClose). A close never starts a server. Versions must grow: a stale one
// is ignored. The text is passed on and never logged.
func (m *Manager) Sync(ctx context.Context, ref DocRef, version int64, content string, closed bool) error {
	if len(content) > MaxDocBytes {
		return errcode.New(errcode.InvalidArgument, "the document text is above 1 MiB")
	}
	p, err := m.prepare(ctx, ref)
	if err != nil {
		return err
	}
	if closed {
		return m.closeDocument(p)
	}
	timer := m.clk.NewTimer(RequestTimeout)
	defer timer.Stop()
	inst, err := m.acquire(ctx, p, timer.C())
	if err != nil {
		return publicErr(err)
	}
	return publicErr(inst.syncText(p, version, content))
}

func (m *Manager) closeDocument(p *prepared) error {
	inst := m.running(p.key)
	if inst == nil {
		return nil
	}
	inst.docMu.Lock()
	defer inst.docMu.Unlock()
	uri := fileURI(p.doc.Abs)
	if _, open := inst.docs[uri]; !open {
		return nil
	}
	delete(inst.docs, uri)
	return publicErr(inst.cl.notify("textDocument/didClose", map[string]any{
		keyTextDocument: map[string]string{keyURI: uri},
	}))
}

// syncText sends didOpen for a document the server does not hold and didChange
// for one it does.
func (inst *instance) syncText(p *prepared, version int64, content string) error {
	inst.docMu.Lock()
	defer inst.docMu.Unlock()
	uri := fileURI(p.doc.Abs)
	have, open := inst.docs[uri]
	switch {
	case open && version <= have:
		return nil
	case !open && len(inst.docs) >= MaxDocs:
		return errcode.New(errcode.InvalidArgument, "too many documents are open in the language server")
	case !open:
		inst.docs[uri] = version
		return inst.cl.notify("textDocument/didOpen", map[string]any{
			keyTextDocument: map[string]any{keyURI: uri, "languageId": p.id, "version": version, "text": content},
		})
	default:
		inst.docs[uri] = version
		return inst.cl.notify("textDocument/didChange", map[string]any{
			keyTextDocument:  map[string]any{keyURI: uri, "version": version},
			"contentChanges": []map[string]string{{"text": content}},
		})
	}
}
