package uiactions

import (
	"context"
	"encoding/json"
	"errors"
	"slices"
)

// draftBytes is the size a value counts for against the draft's 8 KiB.
func draftBytes(v any) int {
	switch x := v.(type) {
	case string:
		return len(x)
	case json.Number:
		return len(x.String())
	case bool:
		return len("false")
	}
	return 0
}

// checkDraft validates a whole prefill draft and returns its cleaned values.
// One bad field refuses the whole draft: nothing partial is ever sent, and an
// unknown field is never dropped quietly (UIA-06). Names are checked before
// values, so a made-up or secret-looking name wins over a bad value.
func (s *Service) checkDraft(ctx context.Context, a *attempt, sc *Screen, saved Snapshot) (map[string]string, error) {
	if a.kind != KindPrefill {
		return map[string]string{}, nil
	}
	if err := checkDraftSize(a.draft); err != nil {
		return nil, err
	}
	names := make([]string, 0, len(a.draft))
	for name := range a.draft {
		names = append(names, name)
	}
	slices.Sort(names)
	fields, err := draftFields(sc, names)
	if err != nil {
		return nil, err
	}
	a.fields = append(a.fields, names...)
	cleaned := make(map[string]string, len(names))
	for _, name := range names {
		v, err := s.checkField(ctx, a.info.WorkspaceID, fields[name], a.draft[name])
		if err != nil {
			return nil, err
		}
		cleaned[name] = v
	}
	if sc.DraftValidator != nil {
		if err := sc.DraftValidator(cleaned, saved); err != nil {
			var named *Error
			if errors.As(err, &named) && named.Code == CodeInvalidValue {
				return nil, &Error{Code: CodeInvalidValue, Field: named.Field}
			}
			return nil, invalidValue("")
		}
	}
	return cleaned, nil
}

func checkDraftSize(draft Draft) error {
	if len(draft) > MaxDraftFields {
		return &Error{Code: CodeTooLarge}
	}
	total := 0
	for _, v := range draft {
		total += draftBytes(v)
	}
	if total > MaxDraftBytes {
		return &Error{Code: CodeTooLarge}
	}
	return nil
}

// draftFields resolves every name to a registered field, or refuses the draft.
func draftFields(sc *Screen, names []string) (map[string]*Field, error) {
	fields := make(map[string]*Field, len(names))
	for _, name := range names {
		// The name is checked again here, before the lookup: a screen that
		// reached the registry without Register must not open a path for a
		// secret (UIA-05).
		if IsSecretName(name) {
			return nil, &Error{Code: CodeSecretField}
		}
		f := findField(sc, name)
		if f == nil {
			return nil, &Error{Code: CodeUnknownField}
		}
		fields[name] = f
	}
	return fields, nil
}

// InvalidField is the error a DraftValidator returns to name the field whose
// value does not fit the others.
func InvalidField(name string) error { return invalidValue(name) }

func (s *Service) checkField(ctx context.Context, workspaceID string, f *Field, raw any) (string, error) {
	v, orig, err := normalize(f, raw)
	if err != nil {
		return "", err
	}
	// A value that is a known secret never reaches the desktop; the match is
	// reported by field and never repeats the value (UIA-21). Both the text as
	// sent and its NFC form are checked, so normalisation cannot hide a secret.
	if s.opts.Redactor.Redact(v) != v || s.opts.Redactor.Redact(orig) != orig {
		return "", &Error{Code: CodeSecretField, Field: f.Name}
	}
	if err := checkValue(ctx, f, workspaceID, v); err != nil {
		return "", err
	}
	return v, nil
}

func findField(sc *Screen, name string) *Field {
	for i := range sc.Fields {
		if sc.Fields[i].Name == name {
			return &sc.Fields[i]
		}
	}
	return nil
}
