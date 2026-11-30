-- FUG-134: the permission mode the vendor reported as in effect for the
-- session (vendor-runtime §7). Empty until the vendor reports one; the vendor's
-- own names, validated against a host allowlist before they are sent.
ALTER TABLE vendor_sessions ADD COLUMN permission_mode TEXT NOT NULL DEFAULT '';
-- The change journal behind the vendor-sessions topic carries the mode the
-- session had when the change committed, so a client updates without a re-list.
ALTER TABLE vendor_session_changes ADD COLUMN permission_mode TEXT NOT NULL DEFAULT '';
