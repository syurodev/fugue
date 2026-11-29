package workitems

import (
	"encoding/json"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vault"
)

type sealedSnapshotPayload struct {
	Title    string            `json:"title"`
	Assignee string            `json:"assignee,omitempty"`
	Fields   map[string]string `json:"fields,omitempty"`
}

func (s *Store) isUnlocked() bool {
	return s.vault != nil && s.vault.Snapshot().State == vault.StateUnlocked
}

func (s *Store) requireUnlocked() error {
	if !s.isUnlocked() {
		return errVaultLocked()
	}
	return nil
}

func itemBinding(itemID string) vault.RecordBinding {
	return vault.RecordBinding{RecordType: recordTypeItem, RecordID: itemID, KeyID: recordKeyID}
}

func snapshotBinding(itemID string) vault.RecordBinding {
	return vault.RecordBinding{RecordType: recordTypeSnapshot, RecordID: itemID, KeyID: recordKeyID}
}

func stepBinding(stepID string) vault.RecordBinding {
	return vault.RecordBinding{RecordType: recordTypeStep, RecordID: stepID, KeyID: recordKeyID}
}

func noteBinding(itemID string) vault.RecordBinding {
	return vault.RecordBinding{RecordType: recordTypeNote, RecordID: itemID, KeyID: recordKeyID}
}

func (s *Store) sealString(binding vault.RecordBinding, plaintext string) ([]byte, error) {
	if err := s.requireUnlocked(); err != nil {
		return nil, err
	}
	sealed, err := s.vault.SealRecord(binding, []byte(plaintext))
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "seal workitem record", err)
	}
	return sealed, nil
}

func (s *Store) openString(binding vault.RecordBinding, sealed []byte) (string, error) {
	if len(sealed) == 0 {
		return "", nil
	}
	plain, err := s.vault.OpenRecord(binding, sealed)
	if err != nil {
		return "", errcode.Wrap(errcode.CodeOf(err), "open workitem record", err)
	}
	out := string(plain)
	clear(plain)
	return out, nil
}

func (s *Store) sealSnapshotPayload(itemID string, snap *Snapshot) ([]byte, error) {
	if err := s.requireUnlocked(); err != nil {
		return nil, err
	}
	raw, err := json.Marshal(sealedSnapshotPayload{
		Title:    snap.Title,
		Assignee: snap.Assignee,
		Fields:   snap.Fields,
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "marshal snapshot payload", err)
	}
	sealed, err := s.vault.SealRecord(snapshotBinding(itemID), raw)
	clear(raw)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "seal snapshot record", err)
	}
	return sealed, nil
}

func (s *Store) openSnapshotPayload(itemID string, sealed []byte) (sealedSnapshotPayload, error) {
	if len(sealed) == 0 {
		return sealedSnapshotPayload{}, nil
	}
	plain, err := s.vault.OpenRecord(snapshotBinding(itemID), sealed)
	if err != nil {
		return sealedSnapshotPayload{}, errcode.Wrap(errcode.CodeOf(err), "open snapshot record", err)
	}
	defer clear(plain)
	var p sealedSnapshotPayload
	if err := json.Unmarshal(plain, &p); err != nil {
		return sealedSnapshotPayload{}, errcode.Wrap(errcode.Internal, "unmarshal snapshot payload", err)
	}
	return p, nil
}
