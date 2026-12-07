-- FUG-215: the title the vendor gave the session (vendor-runtime §5.1.1), kept
-- as one plain line. Empty until the vendor reports one; a new title replaces
-- the old one. A closed session never takes a title write: the vendor's
-- reports end with its process.
ALTER TABLE vendor_sessions ADD COLUMN title TEXT NOT NULL DEFAULT '';
