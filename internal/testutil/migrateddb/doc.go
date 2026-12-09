// Package migrateddb hands a test a database that already holds the migrated
// schema. Applying the built-in migrations costs about 60 ms, but about 2.3 s
// under the race detector, where it instruments the whole SQLite engine; a
// package with hundreds of store tests paid that on every test. The package
// migrates once per test binary and copies the file for each caller, so every
// test still has its own database and the migrations still run (at least once
// per binary, and in internal/storage's own migration tests).
//
// The package only writes the file; the test opens it through storage.Open, so
// the production durability pragmas (journal_mode=DELETE, synchronous=FULL)
// apply and are verified exactly as in production. A test that needs a partially migrated or older database builds
// it itself with storage.Open and storage.RunMigrations.
//
// Owner: quality gates (docs/quality-gates.md section 6). Allowed callers:
// test files only; the arch tests reject production imports.
package migrateddb
