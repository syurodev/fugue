-- FUG-215: the title the vendor gave the session (vendor-runtime §5.1.1). A title
-- is made from the user's prompt, so it is protected content (INV-09): it lives
-- sealed in vendor_payloads (kind 'title') and the session row keeps only the id
-- of the payload that holds the current one. Empty until the vendor reports one;
-- a new title appends a new payload and moves the id.
ALTER TABLE vendor_sessions ADD COLUMN title_payload_id TEXT NOT NULL DEFAULT '';
