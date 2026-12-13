package uiactions

import (
	"context"
	"encoding/json"
	"errors"
	"slices"
	"strconv"
	"unicode"
	"unicode/utf8"

	"golang.org/x/text/unicode/norm"
)

func invalidValue(field string) *Error { return &Error{Code: CodeInvalidValue, Field: field} }

// cleanText refuses a value the desktop could not show faithfully: invalid
// UTF-8, control (Cc), format (Cf, which holds every bidi control) and line
// separator characters. Combining marks and Hangul jamo are legitimate input
// (Vietnamese, Thai, Korean); normalize composes them to NFC (UIA-21).
func cleanText(s string) bool {
	if !utf8.ValidString(s) {
		return false
	}
	for _, r := range s {
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) || unicode.Is(unicode.Zl, r) || unicode.Is(unicode.Zp, r) {
			return false
		}
	}
	return true
}

// asString converts the agent's JSON value to the text the rest of the
// pipeline works on. The JSON type must fit the field type; nothing is coerced
// beyond a number or a boolean written as text.
func asString(f *Field, raw any) (string, bool) {
	switch v := raw.(type) {
	case string:
		return v, true
	case json.Number:
		if f.Type == TypeInt {
			return v.String(), true
		}
	case bool:
		if f.Type == TypeBool {
			return strconv.FormatBool(v), true
		}
	}
	return "", false
}

// normalize turns the agent's value into clean NFC text, or refuses it, and
// returns the raw text next to it so the caller can check both forms. A host
// must be ASCII as sent: NFC would fold characters such as U+212A (Kelvin
// sign) into ASCII letters and so change the host the agent named. The error
// names the field and never the value.
func normalize(f *Field, raw any) (nfc, orig string, err error) {
	v, ok := asString(f, raw)
	if !ok || !cleanText(v) || (f.Type == TypeText && f.Host && !asciiOnly(v)) {
		return "", "", invalidValue(f.Name)
	}
	composed := norm.NFC.String(v)
	if !cleanText(composed) {
		return "", "", invalidValue(f.Name)
	}
	return composed, v, nil
}

// checkValue applies the field's type rule, byte cap and module validator.
func checkValue(ctx context.Context, f *Field, workspaceID, v string) error {
	if len(v) > f.MaxBytes {
		return &Error{Code: CodeTooLarge, Field: f.Name}
	}
	if !typeOK(f, v) {
		return invalidValue(f.Name)
	}
	if f.Validate != nil && f.Validate(v) != nil {
		return invalidValue(f.Name)
	}
	if f.Type == TypeRef {
		if err := f.Resolve(ctx, workspaceID, v); err != nil {
			if errors.Is(err, ErrNotResolved) {
				return invalidValue(f.Name)
			}
			return err
		}
	}
	return nil
}

func typeOK(f *Field, v string) bool {
	switch f.Type {
	case TypeInt:
		return intOK(f, v)
	case TypeEnum:
		return slices.Contains(f.Enum, v)
	case TypeBool:
		return v == "true" || v == "false"
	case TypeText:
		return !f.Host || asciiOnly(v)
	case TypePath, TypeRef:
		return v != ""
	}
	return false
}

// intOK accepts decimal digits only: no sign, no space, no exponent.
func intOK(f *Field, v string) bool {
	if v == "" || len(v) > 9 {
		return false
	}
	for i := range len(v) {
		if v[i] < '0' || v[i] > '9' {
			return false
		}
	}
	n, err := strconv.Atoi(v)
	if err != nil {
		return false
	}
	return n >= f.Min && (f.Max == 0 || n <= f.Max)
}

func asciiOnly(s string) bool {
	for i := range len(s) {
		if s[i] >= utf8.RuneSelf {
			return false
		}
	}
	return true
}
