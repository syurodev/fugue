package uiactions

import (
	"context"
	"slices"
	"testing"
)

func TestUIAE01RegistryListsOnlyRegisteredScreensAndFields(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	views := f.svc.ListScreens()
	if len(views) != 2 || views[0].ID != screenForm || views[1].ID != "test.list" {
		t.Fatalf("screens = %+v, want test.form and test.list sorted by id", views)
	}
	form := views[0]
	if form.Title != "Test form" || form.ItemKind != "test_item" {
		t.Fatalf("form view = %+v", form)
	}
	names := make([]string, 0, len(form.Fields))
	for _, fv := range form.Fields {
		names = append(names, fv.Name)
	}
	if want := []string{fName, fHost, fPort, fMode, fFlag, fKeyPath, fJump}; !slices.Equal(names, want) {
		t.Fatalf("fields = %v, want %v", names, want)
	}
	assertFieldViews(t, form.Fields)
	if len(views[1].Fields) != 0 {
		t.Fatalf("an open-only screen lists fields: %+v", views[1].Fields)
	}
	if form.Fields[0].MaxBytes != 40 || form.Fields[2].MaxBytes != DefaultFieldBytes {
		t.Fatalf("max_bytes = %d and %d, want 40 and the 1 KiB default", form.Fields[0].MaxBytes, form.Fields[2].MaxBytes)
	}
}

func assertFieldViews(t *testing.T, fields []FieldView) {
	t.Helper()
	for _, fv := range fields {
		if IsSecretName(fv.Name) {
			t.Fatalf("the list shows a secret-looking field %q", fv.Name)
		}
		if fv.MaxBytes == 0 {
			t.Fatalf("field %q lists no max_bytes", fv.Name)
		}
		if fv.Name == fMode && !slices.Equal(fv.Values, []string{"A", "B"}) {
			t.Fatalf("enum values = %v", fv.Values)
		}
	}
}

func TestUIAE01RegistrationRules(t *testing.T) {
	t.Parallel()
	valid := validScreen
	cases := map[string]func(s *Screen){
		"id without a dot":         func(s *Screen) { s.ID = "ms" },
		"id of another module":     func(s *Screen) { s.ID = "x.s" },
		"id with upper case":       func(s *Screen) { s.ID = "m.S" },
		"module mismatch":          func(s *Screen) { s.Module = "other" },
		"empty title":              func(s *Screen) { s.Title = " " },
		"multi line title":         func(s *Screen) { s.Title = "a\nb" },
		"item kind without item":   func(s *Screen) { s.ItemKind = "kind" },
		"duplicate field":          func(s *Screen) { s.Fields = append(s.Fields, Field{Name: "a", Type: TypeText}) },
		"bad field name":           func(s *Screen) { s.Fields[0].Name = "Bad-Name" },
		"unsupported type":         func(s *Screen) { s.Fields[0].Type = "blob" },
		"enum without values":      func(s *Screen) { s.Fields[0].Type = TypeEnum },
		"ref without resolver":     func(s *Screen) { s.Fields[0].Type = TypeRef },
		"negative max bytes":       func(s *Screen) { s.Fields[0].MaxBytes = -1 },
		"max bytes over the draft": func(s *Screen) { s.Fields[0].MaxBytes = MaxDraftBytes + 1 },
	}
	for name, mutate := range cases {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			s := valid()
			mutate(&s)
			if err := NewRegistry().RegisterModule("m", []Screen{s}); err == nil {
				t.Fatalf("registered a screen with %s", name)
			}
		})
	}
}

func validScreen() Screen {
	return Screen{ID: screenMS, Title: "T", Module: "m", Fields: []Field{{Name: "a", Type: TypeText}}}
}

func TestUIAE01RegistrationIsAllOrNone(t *testing.T) {
	t.Parallel()
	noop := func(context.Context, string, string) error { return nil }
	t.Run("a valid ref registers", func(t *testing.T) {
		t.Parallel()
		s := validScreen()
		s.Fields[0] = Field{Name: "j", Type: TypeRef, Resolve: noop}
		if err := NewRegistry().RegisterModule("m", []Screen{s}); err != nil {
			t.Fatal(err)
		}
	})
	t.Run("a module registers all or none", func(t *testing.T) {
		t.Parallel()
		reg := NewRegistry()
		bad := validScreen()
		bad.ID = "m.bad"
		bad.Fields[0].Name = wordPassword
		if err := reg.RegisterModule("m", []Screen{validScreen(), bad}); err == nil {
			t.Fatal("registered a module with a secret field")
		}
		if len(reg.Screens()) != 0 {
			t.Fatalf("a failed module left %d screens behind", len(reg.Screens()))
		}
	})
	t.Run("a duplicate id is refused", func(t *testing.T) {
		t.Parallel()
		reg := NewRegistry()
		if err := reg.RegisterModule("m", []Screen{validScreen(), validScreen()}); err == nil {
			t.Fatal("registered two screens with one id")
		}
		if err := reg.RegisterModule("m", []Screen{validScreen()}); err != nil {
			t.Fatal(err)
		}
		if err := reg.RegisterModule("m", []Screen{validScreen()}); err == nil {
			t.Fatal("registered an id that exists")
		}
	})
}

func TestUIAE02RegistrationRefusesSecretLookingFields(t *testing.T) {
	t.Parallel()
	for _, name := range []string{"passphrase", wordPassword, "token", wordSecret, "key_material", "ssh_password", "api_token_value", "key_material_pem", "keymaterial"} {
		reg := NewRegistry()
		s := Screen{ID: screenMS, Title: "T", Module: "m", Fields: []Field{{Name: name, Type: TypeText}}}
		if err := reg.RegisterModule("m", []Screen{s}); err == nil {
			t.Errorf("registered the secret-looking field %q", name)
		}
		if len(reg.Screens()) != 0 {
			t.Errorf("a refused registration of %q left a screen", name)
		}
	}
	// A path to a key file is not key material (SSH-02), and a word only
	// counts whole.
	for _, name := range []string{fKeyPath, "keyboard", "tokens", "passwords", "secrets_dir", "key", "material"} {
		s := Screen{ID: screenMS, Title: "T", Module: "m", Fields: []Field{{Name: name, Type: TypePath}}}
		if err := NewRegistry().RegisterModule("m", []Screen{s}); err != nil {
			t.Errorf("refused the field %q: %v", name, err)
		}
	}
	if err := NewRegistry().RegisterModule("m", []Screen{{ID: screenMS, Title: "T", Module: "m", Fields: []Field{{Name: "x", Type: wordSecret}}}}); err == nil {
		t.Error("registered a field of type secret")
	}
}

func TestUIAE02PrefillRefusesSecretNamesAndValues(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	for _, name := range []string{"passphrase", wordPassword, "token", wordSecret, "key_material", "ssh_password"} {
		_, err := f.svc.Prefill(t.Context(), sessA1, screenForm, Draft{name: "hunter2"})
		wantCode(t, err, CodeSecretField, "")
	}
	f.clk.Advance(RateWindow)
	// A registered field whose value is a known secret is refused with the
	// field named and without the value.
	_, err := f.svc.Prefill(t.Context(), sessA1, screenForm, Draft{fName: "x " + knownKey})
	wantCode(t, err, CodeSecretField, fName)
	if got := err.Error(); got != "secret_field: name" {
		t.Fatalf("error text = %q", got)
	}
	// key_path is a path, not key material.
	if res, err := f.svc.Prefill(t.Context(), sessA1, screenForm, Draft{fKeyPath: "~/.ssh/id_ed25519"}); err != nil || res.Status != StatusDelivered {
		t.Fatalf("a key path prefill = %+v, %v", res, err)
	}
	if n := len(f.windows.payloads(wsA)); n != 1 {
		t.Fatalf("%d requests reached the desktop, want only the key path prefill", n)
	}
}
