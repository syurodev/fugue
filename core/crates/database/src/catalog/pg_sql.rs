//! Parameterized PostgreSQL `pg_catalog` SQL constants.

pub(crate) const PG_CURRENT_DB_SQL: &str = "SELECT pg_catalog.current_database()::text";

pub(crate) const PG_SCHEMAS_SQL: &str = "\
SELECT n.nspname::text, pg_catalog.left(COALESCE(pg_catalog.obj_description(n.oid, 'pg_namespace'), ''), $2::int), \
pg_catalog.has_schema_privilege(n.oid, 'USAGE') \
FROM pg_catalog.pg_namespace n \
WHERE n.nspname !~ '^pg_' AND n.nspname <> 'information_schema' \
ORDER BY n.nspname LIMIT $1::bigint";

pub(crate) const PG_SCHEMA_USABLE_SQL: &str =
    "SELECT pg_catalog.has_schema_privilege(n.oid, 'USAGE') FROM pg_catalog.pg_namespace n WHERE n.nspname = $1";

pub(crate) const PG_RELATIONS_SQL: &str = "\
SELECT c.relname::text, c.relkind::text \
FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'v', 'm', 'S', 'f') \
ORDER BY c.relname LIMIT $2::bigint";

pub(crate) const PG_ROUTINES_SQL: &str = "\
SELECT DISTINCT p.proname::text, p.prokind::text \
FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace \
WHERE n.nspname = $1 AND p.prokind IN ('f', 'p') \
ORDER BY 1, 2 LIMIT $2::bigint";

pub(crate) const PG_TABLE_SQL: &str = "\
SELECT c.oid::bigint, c.relkind::text, c.reltuples::float8, \
pg_catalog.left(COALESCE(pg_catalog.obj_description(c.oid, 'pg_class'), ''), $3::int), \
pg_catalog.has_schema_privilege(n.oid, 'USAGE') \
FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p', 'v', 'm', 'f')";

pub(crate) const PG_COLUMNS_SQL: &str = "\
SELECT a.attname::text, pg_catalog.left(pg_catalog.format_type(a.atttypid, a.atttypmod), $3::int), \
NOT a.attnotnull, pg_catalog.left(COALESCE(pg_catalog.pg_get_expr(d.adbin, d.adrelid), ''), $3::int), \
d.adbin IS NOT NULL, pg_catalog.left(COALESCE(pg_catalog.col_description(a.attrelid, a.attnum), ''), $4::int), \
a.attnum::int, a.attidentity::text, a.attgenerated::text \
FROM pg_catalog.pg_attribute a LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
WHERE a.attrelid = $1::bigint::oid AND a.attnum > 0 AND NOT a.attisdropped \
ORDER BY a.attnum LIMIT $2::bigint";

pub(crate) const PG_KEYS_SQL: &str = "\
SELECT con.conname::text, con.contype::text, \
ARRAY(SELECT a.attname::text FROM pg_catalog.unnest(con.conkey) WITH ORDINALITY k(attnum, ord) \
JOIN pg_catalog.pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.attnum ORDER BY k.ord LIMIT $2::bigint)::text \
FROM pg_catalog.pg_constraint con \
WHERE con.conrelid = $1::bigint::oid AND con.contype IN ('p', 'u') \
ORDER BY con.conname, con.oid LIMIT $3::bigint";

pub(crate) const PG_INDEXES_SQL: &str = "\
SELECT ic.relname::text, i.indisunique, i.indisprimary, am.amname::text, \
pg_catalog.left(pg_catalog.pg_get_indexdef(i.indexrelid), $4::int), \
ARRAY(SELECT pg_catalog.left(pg_catalog.pg_get_indexdef(i.indexrelid, k, true), $4::int) \
FROM pg_catalog.generate_series(1, i.indnkeyatts::int) k ORDER BY k LIMIT $2::bigint)::text, \
EXISTS (SELECT 1 FROM pg_catalog.pg_constraint c WHERE c.conindid = i.indexrelid AND c.contype IN ('p', 'u', 'x')) \
FROM pg_catalog.pg_index i JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid \
JOIN pg_catalog.pg_am am ON am.oid = ic.relam \
WHERE i.indrelid = $1::bigint::oid \
ORDER BY ic.relname LIMIT $3::bigint";

// Partitioned-table FK deduplication (DBA-17): skip child constraints whose parent constraint
// belongs to the same conrelid, while keeping constraints on partitions of a referencing table.
pub(crate) const PG_FK_OUTGOING_SQL: &str = "\
SELECT con.conname::text, ns.nspname::text, cl.relname::text, \
ARRAY(SELECT a.attname::text FROM pg_catalog.unnest(con.conkey) WITH ORDINALITY k(attnum, ord) \
JOIN pg_catalog.pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.attnum ORDER BY k.ord LIMIT $2::bigint)::text, \
rns.nspname::text, rcl.relname::text, \
ARRAY(SELECT a.attname::text FROM pg_catalog.unnest(con.confkey) WITH ORDINALITY k(attnum, ord) \
JOIN pg_catalog.pg_attribute a ON a.attrelid = con.confrelid AND a.attnum = k.attnum ORDER BY k.ord LIMIT $2::bigint)::text, \
con.confupdtype::text, con.confdeltype::text, pg_catalog.has_schema_privilege(ns.oid, 'USAGE') \
FROM pg_catalog.pg_constraint con \
JOIN pg_catalog.pg_class cl ON cl.oid = con.conrelid JOIN pg_catalog.pg_namespace ns ON ns.oid = cl.relnamespace \
JOIN pg_catalog.pg_class rcl ON rcl.oid = con.confrelid JOIN pg_catalog.pg_namespace rns ON rns.oid = rcl.relnamespace \
WHERE con.contype = 'f' \
AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint p WHERE p.oid = con.conparentid AND p.conrelid = con.conrelid) \
AND con.conrelid = $1::bigint::oid \
ORDER BY con.conname, con.oid LIMIT $3::bigint";

pub(crate) const PG_FK_INCOMING_SQL: &str = "\
SELECT con.conname::text, ns.nspname::text, cl.relname::text, \
ARRAY(SELECT a.attname::text FROM pg_catalog.unnest(con.conkey) WITH ORDINALITY k(attnum, ord) \
JOIN pg_catalog.pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.attnum ORDER BY k.ord LIMIT $2::bigint)::text, \
rns.nspname::text, rcl.relname::text, \
ARRAY(SELECT a.attname::text FROM pg_catalog.unnest(con.confkey) WITH ORDINALITY k(attnum, ord) \
JOIN pg_catalog.pg_attribute a ON a.attrelid = con.confrelid AND a.attnum = k.attnum ORDER BY k.ord LIMIT $2::bigint)::text, \
con.confupdtype::text, con.confdeltype::text, pg_catalog.has_schema_privilege(ns.oid, 'USAGE') \
FROM pg_catalog.pg_constraint con \
JOIN pg_catalog.pg_class cl ON cl.oid = con.conrelid JOIN pg_catalog.pg_namespace ns ON ns.oid = cl.relnamespace \
JOIN pg_catalog.pg_class rcl ON rcl.oid = con.confrelid JOIN pg_catalog.pg_namespace rns ON rns.oid = rcl.relnamespace \
WHERE con.contype = 'f' \
AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint p WHERE p.oid = con.conparentid AND p.conrelid = con.conrelid) \
AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint p WHERE p.oid = con.conparentid AND p.confrelid = con.confrelid) \
AND con.confrelid = $1::bigint::oid \
ORDER BY ns.nspname, cl.relname, con.conname, con.oid LIMIT $3::bigint";
