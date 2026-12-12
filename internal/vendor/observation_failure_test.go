package vendor

import "testing"

func TestObservationAccountFailure(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name string
		obs  Observation
		want FailureClass
	}{
		{"nothing", Observation{}, FailureNone},
		{"reported sign-in failure", Observation{AuthFailed: true}, FailureAuth},
		{"turn failure", Observation{TurnEnd: &TurnEnd{Failure: FailureQuota}}, FailureQuota},
		{"sign-in failure wins over a quiet turn end", Observation{AuthFailed: true, TurnEnd: &TurnEnd{}}, FailureAuth},
	}
	for _, tc := range cases {
		if got := tc.obs.AccountFailure(); got != tc.want {
			t.Errorf("%s: AccountFailure() = %q, want %q", tc.name, got, tc.want)
		}
	}
}
