package vendorstore

import "context"

// SessionTitle opens the session's sealed title. It returns "" when the session
// has none and while the vault is locked or the payload cannot be opened: the
// title is protected content (INV-09), so a locked vault shows no title and
// callers fall back to the vendor and root name.
func (s *Store) SessionTitle(ctx context.Context, info *Session) string {
	if info.TitlePayloadID == "" {
		return ""
	}
	plain, err := s.OpenPayload(ctx, info.ID, info.TitlePayloadID)
	if err != nil {
		return ""
	}
	defer clear(plain)
	return string(plain)
}
