package crypto

import (
	"bytes"
	"crypto/rand"
	"encoding/json"
	"io"
	"sync"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const cheapRecoveryKey = "recovery-secret"

var cheapTemplate struct {
	once sync.Once
	raw  []byte
}

// cheapKeyring returns a fresh copy of a keyring built like NewKeyring does but
// at the lowest accepted KDF cost. The two derivations (about a second each
// under the race detector) run once per test binary, not once per test; each
// caller gets its own copy because ChangePassword and tamper tests mutate it.
func cheapKeyring(t *testing.T) *Keyring {
	t.Helper()
	cheapTemplate.once.Do(func() {
		raw, err := json.Marshal(buildCheapKeyring(t))
		if err != nil {
			t.Fatal(err)
		}
		cheapTemplate.raw = raw
	})
	var keyring Keyring
	if err := json.Unmarshal(cheapTemplate.raw, &keyring); err != nil {
		t.Fatal(err)
	}
	return &keyring
}

func buildCheapKeyring(t *testing.T) *Keyring {
	t.Helper()
	random := newStream()
	dek := make([]byte, dekLength)
	if _, err := io.ReadFull(random, dek); err != nil {
		t.Fatal(err)
	}
	wrap := func(associatedData AssociatedData, secret string) (KDFParams, Envelope) {
		params, err := newKDFParams(random)
		if err != nil {
			t.Fatal(err)
		}
		params.Memory, params.Iterations, params.Parallelism = kdfMinMemoryKiB, kdfMinIterations, kdfMinParallelism
		key, err := DeriveKey(secret, params)
		if err != nil {
			t.Fatal(err)
		}
		wrapped, err := sealV2(random, associatedData, key, dek)
		if err != nil {
			t.Fatal(err)
		}
		return params, wrapped
	}
	keyring := &Keyring{Version: keyringVersion}
	keyring.MasterKDF, keyring.MasterWrapped = wrap(keyringMasterAssociatedData(), primaryPhrase)
	keyring.RecoveryKDF, keyring.RecoveryWrapped = wrap(keyringRecoveryAssociatedData(), cheapRecoveryKey)
	return keyring
}

func TestExportedEntryPointsBuildChangeAndUnlockAKeyring(t *testing.T) {
	t.Parallel()
	keyring, recovery, err := NewKeyring(primaryPhrase)
	if err != nil {
		t.Fatal(err)
	}
	if err = keyring.ChangePassword(primaryPhrase, replacementPhrase); err != nil {
		t.Fatal(err)
	}
	byPassword, err := keyring.UnlockWithPassword(replacementPhrase)
	if err != nil {
		t.Fatal(err)
	}
	if len(byPassword) != dekLength || recovery == "" {
		t.Error("expected a 32-byte data key and a recovery key")
	}
}

func TestKeyringRejectsAWrongSecret(t *testing.T) {
	t.Parallel()
	keyring := cheapKeyring(t)
	tests := map[string]func() error{
		"wrong password":               func() error { _, err := keyring.UnlockWithPassword("wrong"); return err },
		"wrong recovery key":           func() error { _, err := keyring.UnlockWithRecovery("wrong"); return err },
		"recovery key as the password": func() error { _, err := keyring.UnlockWithPassword(cheapRecoveryKey); return err },
		"password as the recovery key": func() error { _, err := keyring.UnlockWithRecovery(primaryPhrase); return err },
	}
	for name, unlock := range tests {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			wantCode(t, unlock(), errcode.PermissionDenied)
		})
	}
}

func TestUnlockRequiresASecret(t *testing.T) {
	t.Parallel()
	keyring := cheapKeyring(t)
	_, err := keyring.UnlockWithPassword("")
	wantCode(t, err, errcode.InvalidArgument)
	_, err = keyring.UnlockWithRecovery("")
	wantCode(t, err, errcode.InvalidArgument)
}

func TestKeyringRejectsATamperedWrap(t *testing.T) {
	t.Parallel()
	keyring := cheapKeyring(t)
	keyring.MasterWrapped.Ciphertext[0] ^= 0xFF
	_, err := keyring.UnlockWithPassword(primaryPhrase)
	wantCode(t, err, errcode.PermissionDenied)
}

func TestKeyringRejectsTamperedKDFParameters(t *testing.T) {
	t.Parallel()
	keyring := cheapKeyring(t)
	keyring.MasterKDF.Memory = 1 << 30
	_, err := keyring.UnlockWithPassword(primaryPhrase)
	wantCode(t, err, errcode.InvalidArgument)
}

func TestKeyringRequiresAMasterPassword(t *testing.T) {
	t.Parallel()
	_, _, err := NewKeyring("")
	wantCode(t, err, errcode.InvalidArgument)
}

func TestRecoveryKeysAreFreshAndURLSafe(t *testing.T) {
	t.Parallel()
	first, err := newRecoveryKeyBytes(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	defer clear(first)
	second, err := newRecoveryKeyBytes(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	defer clear(second)
	if bytes.Equal(first, second) || len(first) != 32 {
		t.Errorf("recovery keys must differ and be 32 characters long, got lengths %d and %d", len(first), len(second))
	}
}

func TestNewKeyringFailsWhenTheRandomSourceFailsAtAnyStage(t *testing.T) {
	t.Parallel()
	// Bytes read before each stage: data key 32, then salt 16, nonce 24, recovery
	// key 24, salt 16, nonce 24. A source that dies one byte short fails the data
	// key, the first wrap's salt and nonce, the recovery key and the second wrap's
	// salt. The second nonce shares the first one's error path through wrapDEK.
	for _, limit := range []int64{31, 47, 71, 95, 111} {
		_, _, err := newKeyring(io.LimitReader(newStream(), limit), primaryPhrase)
		wantCode(t, err, errcode.Internal)
	}
}

func TestWrapDEKRejectsAnEmptySecret(t *testing.T) {
	t.Parallel()
	_, _, err := wrapDEK(newStream(), keyringMasterAssociatedData(), "", make([]byte, dekLength))
	wantCode(t, err, errcode.InvalidArgument)
}

func TestChangePasswordKeepsTheDataKeyAndRetiresTheOldPassword(t *testing.T) {
	t.Parallel()
	keyring := cheapKeyring(t)
	before, err := keyring.UnlockWithPassword(primaryPhrase)
	if err != nil {
		t.Fatal(err)
	}
	oldSalt := bytes.Clone(keyring.MasterKDF.Salt)

	if err = keyring.changePassword(newStream(), primaryPhrase, replacementPhrase); err != nil {
		t.Fatal(err)
	}
	_, err = keyring.UnlockWithPassword(primaryPhrase)
	wantCode(t, err, errcode.PermissionDenied)
	after, err := keyring.UnlockWithPassword(replacementPhrase)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(before, after) {
		t.Error("the data key changed with the password")
	}
	if bytes.Equal(oldSalt, keyring.MasterKDF.Salt) {
		t.Error("the salt was not renewed")
	}
	if _, err := keyring.UnlockWithRecovery(cheapRecoveryKey); err != nil {
		t.Errorf("recovery key stopped working: %v", err)
	}
}

func TestChangePasswordFailsWithoutChangingTheKeyring(t *testing.T) {
	t.Parallel()
	tests := map[string]struct {
		random   io.Reader
		old, new string
		want     errcode.Code
	}{
		"wrong old password":       {newStream(), "wrong", replacementPhrase, errcode.PermissionDenied},
		"empty new password":       {newStream(), primaryPhrase, "", errcode.InvalidArgument},
		"random fails at the salt": {io.LimitReader(newStream(), 3), primaryPhrase, replacementPhrase, errcode.Internal},
	}
	for name, tc := range tests {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			keyring := cheapKeyring(t)
			wantCode(t, keyring.changePassword(tc.random, tc.old, tc.new), tc.want)
			if _, err := keyring.UnlockWithPassword(primaryPhrase); err != nil {
				t.Errorf("the original password stopped working: %v", err)
			}
		})
	}
}

func TestBytesEntryPointsAndZeroing(t *testing.T) {
	t.Parallel()
	pass := []byte(primaryPhrase)
	kr, rec, err := NewKeyringBytes(pass)
	if err != nil {
		t.Fatal(err)
	}
	dek1, err := kr.UnlockWithPasswordBytes(pass)
	if err != nil {
		t.Fatal(err)
	}
	dek2, err := kr.UnlockWithRecoveryBytes(rec)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(dek1, dek2) {
		t.Fatal("password and recovery DEK mismatch")
	}
	clear(dek1)
	clear(dek2)
	clear(rec)

	// Trigger error path on second wrapDEKBytes inside newKeyringWithDEKBytes (limit 95 -> fails recovery wrap).
	if _, _, err := newKeyringBytes(io.LimitReader(newStream(), 95), pass); err == nil {
		t.Fatal("expected error when random fails during recovery wrap")
	}
}

func TestNewKeyringWithDEKBytes(t *testing.T) {
	t.Parallel()
	pass := []byte(primaryPhrase)
	krWithDEK, dek, recWithDEK, err := NewKeyringWithDEKBytes(pass)
	if err != nil {
		t.Fatal(err)
	}
	defer clear(dek)
	defer clear(recWithDEK)
	if len(dek) != dekLength {
		t.Fatalf("DEK length = %d, want %d", len(dek), dekLength)
	}
	openedByPW, err := krWithDEK.UnlockWithPasswordBytes(pass)
	if err != nil {
		t.Fatal(err)
	}
	defer clear(openedByPW)
	openedByRec, err := krWithDEK.UnlockWithRecoveryBytes(recWithDEK)
	if err != nil {
		t.Fatal(err)
	}
	defer clear(openedByRec)
	if !bytes.Equal(dek, openedByPW) || !bytes.Equal(dek, openedByRec) {
		t.Fatal("NewKeyringWithDEKBytes DEK does not match unlocked DEK")
	}
	if _, _, _, err := NewKeyringWithDEKBytes(nil); err == nil {
		t.Fatal("expected error for empty password")
	}
}
