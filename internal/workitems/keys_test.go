package workitems

import "testing"

func TestValidateLocalKey(t *testing.T) {
	t.Parallel()
	valid := []string{"F-1", "A-42", "WRK-100", "A1B2C3-999", "F-9999999"}
	for _, key := range valid {
		if err := ValidateLocalKey(key); err != nil {
			t.Errorf("ValidateLocalKey(%q) = %v, want nil", key, err)
		}
	}
	invalid := []string{"", "f-1", "F-0", "F-01", "1-1", "F-", "-1", "F-1-2", "ABCDEFG-1", "AB_C-1", "F-12345678"}
	for _, key := range invalid {
		if err := ValidateLocalKey(key); err == nil {
			t.Errorf("ValidateLocalKey(%q) = nil, want error", key)
		}
	}
}

func TestValidateItemKey(t *testing.T) {
	t.Parallel()
	valid := []string{"F-1", "A-9", "WRK-1", "PROJ-123", "AB_CD-42", "ABCDEFGHIJ-9999999"}
	for _, key := range valid {
		if err := ValidateItemKey(key); err != nil {
			t.Errorf("ValidateItemKey(%q) = %v, want nil", key, err)
		}
	}
	invalid := []string{
		"",
		"f-1",
		"F-0",
		"F-01",
		"1-1",
		"F-",
		"-1",
		"F-1-2",
		"ABCDEFGHIJK-1",
		"F-12345678",
		"https://acme.atlassian.net/browse/PROJ-123",
	}
	for _, key := range invalid {
		if err := ValidateItemKey(key); err == nil {
			t.Errorf("ValidateItemKey(%q) = nil, want error", key)
		}
	}
}
