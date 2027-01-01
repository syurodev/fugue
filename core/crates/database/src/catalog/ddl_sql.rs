//! Parameterized PostgreSQL `pg_catalog` SQL constants for `TableDdl`.

pub(crate) const PG_DDL_TABLE_SQL: &str = "\
SELECT c.oid::bigint, c.relkind::text, pg_catalog.has_schema_privilege(n.oid, 'USAGE'), \
c.relpersistence::text, c.relrowsecurity, c.relforcerowsecurity, c.relispartition, \
EXISTS (SELECT 1 FROM pg_catalog.pg_inherits WHERE inhrelid = c.oid), \
COALESCE(c.reloptions, '{}'::text[])::text \
FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p', 'v', 'm', 'f')";

pub(crate) const PG_DDL_COLUMNS_SQL: &str = "\
SELECT a.attname::text, pg_catalog.left(pg_catalog.format_type(a.atttypid, a.atttypmod), $3::int), \
NOT a.attnotnull, pg_catalog.left(COALESCE(pg_catalog.pg_get_expr(d.adbin, d.adrelid), ''), $3::int), \
d.adbin IS NOT NULL, a.attidentity::text, a.attgenerated::text, \
COALESCE(coln.nspname::text, ''), COALESCE(col.collname::text, ''), \
COALESCE(seq.seqstart::text, ''), COALESCE(seq.seqincrement::text, ''), \
COALESCE(seq.seqmin::text, ''), COALESCE(seq.seqmax::text, ''), \
COALESCE(seq.seqcache::text, ''), COALESCE(seq.seqcycle, false) \
FROM pg_catalog.pg_attribute a \
JOIN pg_catalog.pg_type t ON t.oid = a.atttypid \
LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
LEFT JOIN pg_catalog.pg_collation col ON col.oid = a.attcollation AND a.attcollation <> 0 AND a.attcollation <> t.typcollation \
LEFT JOIN pg_catalog.pg_namespace coln ON coln.oid = col.collnamespace \
LEFT JOIN pg_catalog.pg_depend dep ON dep.refclassid = 'pg_catalog.pg_class'::regclass \
  AND dep.refobjid = a.attrelid AND dep.refobjsubid = a.attnum \
  AND dep.classid = 'pg_catalog.pg_class'::regclass AND dep.deptype = 'i' \
LEFT JOIN pg_catalog.pg_sequence seq ON seq.seqrelid = dep.objid \
WHERE a.attrelid = $1::bigint::oid AND a.attnum > 0 AND NOT a.attisdropped \
ORDER BY a.attnum LIMIT $2::bigint";

// Uses pg_get_constraintdef so DEFERRABLE, MATCH, NOT VALID, CHECK, EXCLUDE, PK, UNIQUE, and FK
// clauses all survive verbatim.
pub(crate) const PG_DDL_CONSTRAINTS_SQL: &str = "\
SELECT con.conname::text, pg_catalog.left(pg_catalog.pg_get_constraintdef(con.oid), $3::int) \
FROM pg_catalog.pg_constraint con \
WHERE con.conrelid = $1::bigint::oid AND con.contype IN ('p', 'u', 'c', 'x', 'f') \
AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint p WHERE p.oid = con.conparentid AND p.conrelid = con.conrelid) \
ORDER BY CASE con.contype WHEN 'p' THEN 1 WHEN 'u' THEN 2 WHEN 'c' THEN 3 WHEN 'x' THEN 4 ELSE 5 END, con.conname, con.oid \
LIMIT $2::bigint";

pub(crate) const PG_DDL_OWNED_SEQS_SQL: &str = "\
SELECT sn.nspname::text, sc.relname::text, pg_catalog.format_type(s.seqtypid, NULL), \
s.seqstart::text, s.seqincrement::text, s.seqmin::text, s.seqmax::text, s.seqcache::text, s.seqcycle, \
a.attname::text, pg_catalog.has_schema_privilege(sn.oid, 'USAGE') \
FROM pg_catalog.pg_depend dep \
JOIN pg_catalog.pg_class sc ON sc.oid = dep.objid AND sc.relkind = 'S' \
JOIN pg_catalog.pg_namespace sn ON sn.oid = sc.relnamespace \
JOIN pg_catalog.pg_sequence s ON s.seqrelid = sc.oid \
JOIN pg_catalog.pg_attribute a ON a.attrelid = dep.refobjid AND a.attnum = dep.refobjsubid AND NOT a.attisdropped \
WHERE dep.classid = 'pg_catalog.pg_class'::regclass AND dep.refclassid = 'pg_catalog.pg_class'::regclass \
AND dep.refobjid = $1::bigint::oid AND dep.deptype = 'a' \
ORDER BY a.attnum, sn.nspname, sc.relname LIMIT $2::bigint";

pub(crate) const PG_DDL_INDEXES_SQL: &str = "\
SELECT pg_catalog.left(pg_catalog.pg_get_indexdef(i.indexrelid), $3::int) \
FROM pg_catalog.pg_index i JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid \
WHERE i.indrelid = $1::bigint::oid \
AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint c WHERE c.conindid = i.indexrelid AND c.contype IN ('p', 'u', 'x')) \
ORDER BY ic.relname LIMIT $2::bigint";

pub(crate) const PG_DDL_VIEW_DEF_SQL: &str = "SELECT pg_catalog.left(pg_catalog.pg_get_viewdef($1::bigint::oid, true), $2::int)";
