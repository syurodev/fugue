package secretstore

import (
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Owner names the host service that owns a record. A record with an owner is
// internal: it is never listed, journaled, offered as an agent answer or
// reachable through the public secret API, and only its owner may read,
// replace or delete it. The empty Owner is an ordinary user secret. An owner is
// a Go constant a service passes in; no request field can set it.
type Owner string

const (
	// OwnerNone marks an ordinary user secret.
	OwnerNone Owner = ""
	// OwnerSSH owns the passphrases and passwords of SSH configurations.
	OwnerSSH Owner = "sshconn"
	// OwnerDatabase owns the passwords of database connections.
	OwnerDatabase Owner = "database"
	// OwnerArgoCD owns the passwords and API tokens of ArgoCD profiles.
	OwnerArgoCD Owner = "argocd"
)

// reservedPrefixes are the names each owner may use. The public API refuses
// them, so a user or agent cannot name a record into an owner's space.
func reservedPrefixes() map[Owner]string {
	return map[Owner]string{OwnerSSH: "ssh.", OwnerDatabase: "database.", OwnerArgoCD: "argocd."}
}

// ValidateOwnedName checks that owner is a known owner and name is a valid name
// in that owner's reserved space.
func ValidateOwnedName(owner Owner, name string) error {
	prefix, ok := reservedPrefixes()[owner]
	if !ok {
		return errcode.New(errcode.InvalidArgument, "unknown secret owner")
	}
	if err := ValidateName(name); err != nil {
		return err
	}
	if !hasReservedPrefix(name, prefix) {
		return errcode.New(errcode.SecretsInvalidName, "secret name is outside the owner's reserved space")
	}
	return nil
}

// ValidatePublicName is ValidateName plus the reserved owner prefixes, which
// only a host service may use. Every name a user or agent supplies goes here.
func ValidatePublicName(name string) error {
	if err := ValidateName(name); err != nil {
		return err
	}
	for _, prefix := range reservedPrefixes() {
		if hasReservedPrefix(name, prefix) {
			return errcode.New(errcode.SecretsInvalidName, "secret names starting with ssh., database. or argocd. are reserved for host services")
		}
	}
	return nil
}

func hasReservedPrefix(name, prefix string) bool {
	return len(name) >= len(prefix) && strings.EqualFold(name[:len(prefix)], prefix)
}
