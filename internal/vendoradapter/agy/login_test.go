package agy

// The login probe (VR-03): `agy models` over the fake binary.

import (
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

func TestAgyLoginProbeReadsSignedInAndSignedOutFromModels(t *testing.T) {
	t.Parallel()
	for name, tc := range map[string]struct {
		configDir string
		want      vendor.LoginState
	}{
		"signed in":  {"", vendor.LoginActive},
		"signed out": {fakeModelsSignedOutConfigDir, vendor.LoginMissing},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			a := &Adapter{Binary: fakeAgyBinary(t), ProbeTimeout: 5 * time.Second}
			report, err := a.Probe(t.Context(), vendor.AccountHome{ConfigDir: tc.configDir})
			if err != nil {
				t.Fatal(err)
			}
			if report.Login != tc.want || report.Version != fixtureCLI {
				t.Fatalf("login = %s version = %q, want %s and the version kept", report.Login, report.Version, tc.want)
			}
		})
	}
}

func TestAgyLoginProbeOtherFailuresAreTypedErrorsNeverSignedIn(t *testing.T) {
	t.Parallel()
	for name, tc := range map[string]struct {
		configDir string
		want      errcode.Code
	}{
		"another failure":             {fakeModelsOtherFailConfigDir, errcode.Unavailable},
		"exit 2 with the notice text": {fakeModelsSignedOutExit1Text, errcode.Unavailable},
		"status command hung":         {fakeModelsHangConfigDir, errcode.DeadlineExceeded},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			a := &Adapter{Binary: fakeAgyBinary(t), ProbeTimeout: 5 * time.Second}
			if tc.want == errcode.DeadlineExceeded {
				a.ProbeTimeout = 1500 * time.Millisecond
			}
			report, err := a.Probe(t.Context(), vendor.AccountHome{ConfigDir: tc.configDir})
			if errcode.CodeOf(err) != tc.want {
				t.Fatalf("error = %v, want code %s", err, tc.want)
			}
			if report.Login == vendor.LoginActive {
				t.Fatalf("a failed status command reported signed in: %+v", report)
			}
		})
	}
}

func TestAgyLoginProbeSendsOnlyTheModelsArgumentWithNoSecretAndNoTerminal(t *testing.T) {
	t.Parallel()
	a := &Adapter{
		Binary:  fakeAgyBinary(t),
		HostEnv: []string{"HOME=" + fakeHome, "FUGUE_VAULT_KEY=secret", "FUGUE_TEST_OUTER_SECRET=secret"},
	}
	report, err := a.Probe(t.Context(), vendor.AccountHome{})
	if err != nil || report.Login != vendor.LoginActive {
		t.Fatalf("login = %s, err = %v: the fake refuses a leaked secret, a terminal or extra arguments", report.Login, err)
	}
}
