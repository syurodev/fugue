//! Served RPC tests for `ListSchemas`, `ListObjects`, `DescribeTable`, and `RefreshSchema`.

use std::net::SocketAddr;

use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_proto::generated::fugue::vault::v1 as vaultpb;
use fugue_rpc::CallError;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::{started, DEADLINE};

struct TinyCatPg {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for TinyCatPg {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn write_frame(s: &mut tokio::net::TcpStream, tag: u8, body: &[u8]) {
    let len = u32::try_from(body.len() + 4).unwrap();
    let mut hdr = [0u8; 5];
    hdr[0] = tag;
    hdr[1..].copy_from_slice(&len.to_be_bytes());
    let _ = s.write_all(&hdr).await;
    let _ = s.write_all(body).await;
    let _ = s.flush().await;
}

async fn write_row(s: &mut tokio::net::TcpStream, cols: &[&[u8]]) {
    let mut body = Vec::new();
    body.extend_from_slice(&i16::try_from(cols.len()).unwrap().to_be_bytes());
    for col in cols {
        body.extend_from_slice(&i32::try_from(col.len()).unwrap().to_be_bytes());
        body.extend_from_slice(col);
    }
    write_frame(s, b'D', &body).await;
}

impl TinyCatPg {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut hdr = [0u8; 8];
                    if s.read_exact(&mut hdr).await.is_err() {
                        return;
                    }
                    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                    if len > 8 {
                        let mut rest = vec![0u8; len - 8];
                        let _ = s.read_exact(&mut rest).await;
                    }
                    write_frame(&mut s, b'R', &0i32.to_be_bytes()).await;
                    write_frame(&mut s, b'Z', b"I").await;
                    let mut tx = b'I';
                    let mut sqls = Vec::new();
                    loop {
                        let mut fh = [0u8; 5];
                        if s.read_exact(&mut fh).await.is_err() {
                            return;
                        }
                        let fl = u32::from_be_bytes([fh[1], fh[2], fh[3], fh[4]]) as usize;
                        let mut body = vec![0u8; fl.saturating_sub(4)];
                        if !body.is_empty() && s.read_exact(&mut body).await.is_err() {
                            return;
                        }
                        match fh[0] {
                            b'X' => return,
                            b'Q' => {
                                let sql = std::str::from_utf8(&body).unwrap_or("");
                                if sql.starts_with("BEGIN") {
                                    tx = b'T';
                                } else if sql.starts_with("COMMIT") || sql.starts_with("ROLLBACK") {
                                    tx = b'I';
                                }
                                write_frame(&mut s, b'C', b"OK\0").await;
                                write_frame(&mut s, b'Z', &[tx]).await;
                            }
                            b'P' => {
                                let end = body.iter().position(|&b| b == 0).unwrap_or(0);
                                let rest = &body[end + 1..];
                                let send = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
                                sqls.push(String::from_utf8_lossy(&rest[..send]).into_owned());
                            }
                            b'S' => {
                                for sql in sqls.drain(..) {
                                    write_frame(&mut s, b'1', &[]).await;
                                    write_frame(&mut s, b'2', &[]).await;
                                    if sql.contains("pg_namespace n WHERE n.nspname !~") {
                                        write_row(&mut s, &[b"public", b"main", b"t"]).await;
                                    } else if sql.contains("current_database") {
                                        write_row(&mut s, &[b"shop"]).await;
                                    } else if sql.contains("nspname = ANY($1::text[])") && sql.contains("has_schema_privilege") {
                                        write_row(&mut s, &[b"public", b"t"]).await;
                                    } else if sql.contains("ORDER BY n.nspname, c.relname, a.attnum") {
                                        write_row(&mut s, &[b"public", b"users", b"r", b"id", b"integer"]).await;
                                    } else if sql.contains("has_schema_privilege(n.oid, 'USAGE') FROM pg_catalog.pg_namespace") {
                                        write_row(&mut s, &[b"t"]).await;
                                    } else if sql.contains("c.relname::text, c.relkind::text") {
                                        write_row(&mut s, &[b"users", b"r"]).await;
                                    } else if sql.contains("c.reltuples") {
                                        write_row(&mut s, &[b"10", b"r", b"55", b"users table", b"t"]).await;
                                    } else if sql.contains("a.attname::text, pg_catalog.left(pg_catalog.format_type")
                                        && sql.contains("a.attidentity")
                                    {
                                        if sql.contains("col_description") {
                                            write_row(&mut s, &[b"id", b"integer", b"f", b"", b"f", b"pk", b"1", b"", b""]).await;
                                        } else {
                                            write_row(
                                                &mut s,
                                                &[b"id", b"integer", b"f", b"", b"f", b"", b"", b"", b"", b"", b"", b"", b"", b"", b"f"],
                                            )
                                            .await;
                                        }
                                    } else if sql.contains("c.oid::bigint, c.relkind::text, pg_catalog.has_schema_privilege") {
                                        write_row(&mut s, &[b"10", b"r", b"t", b"p", b"f", b"f", b"f", b"f", b"{}"]).await;
                                    }
                                    write_frame(&mut s, b'C', b"SELECT\0").await;
                                }
                                write_frame(&mut s, b'Z', &[tx]).await;
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
        Self { addr, task }
    }
}

fn save_req(name: &str, engine: pb::DbEngine, port: u32, database: &str) -> pb::SaveConnectionRequest {
    pb::SaveConnectionRequest {
        connection: Some(pb::DbConnection {
            name: name.to_owned(),
            engine: engine.into(),
            host: "127.0.0.1".to_owned(),
            port,
            database: database.to_owned(),
            user: "app".to_owned(),
            auth: pb::DbAuth::DB_AUTH_NONE.into(),
            save_mode: pb::DbSaveMode::DB_SAVE_MODE_NEVER.into(),
            ssl: Some(pb::DbSsl { mode: pb::DbSslMode::DB_SSL_MODE_DISABLE.into(), ..Default::default() }).into(),
            env_label: "dev".to_owned(),
            scope_kind: pb::DbScopeKind::DB_SCOPE_KIND_GLOBAL.into(),
            ..Default::default()
        })
        .into(),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn catalog_rpcs_enforce_auth_engine_database_and_round_trip() {
    let pg = TinyCatPg::start().await;
    let (host, app) = started().await;
    let cli = host.client(hostpb::ClientKind::CLIENT_KIND_CLI).await;

    let pg_saved: pb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            save_req("pg", pb::DbEngine::DB_ENGINE_POSTGRES, u32::from(pg.addr.port()), "shop"),
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let pg_id = pg_saved.connection.into_option().unwrap().id;
    let my_saved: pb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            save_req("my", pb::DbEngine::DB_ENGINE_MYSQL, 3306, "shop"),
            Some(DEADLINE),
        )
        .await
        .unwrap();
    let my_id = my_saved.connection.into_option().unwrap().id;

    let denied: Result<pb::ListSchemasResponse, CallError> = cli
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/ListSchemas",
            pb::ListSchemasRequest { id: pg_id.clone(), ..Default::default() },
            Some(DEADLINE),
        )
        .await;
    assert_eq!(denied.unwrap_err().code, "permission_denied");

    let my_err: Result<pb::ListSchemasResponse, CallError> = app
        .0
        .unary("/fugue.database.v1.DatabaseService/ListSchemas", pb::ListSchemasRequest { id: my_id, ..Default::default() }, Some(DEADLINE))
        .await;
    assert_eq!(my_err.unwrap_err().code, "unimplemented");

    let other_err: Result<pb::ListSchemasResponse, CallError> = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/ListSchemas",
            pb::ListSchemasRequest { id: pg_id.clone(), database: "other".to_owned(), ..Default::default() },
            Some(DEADLINE),
        )
        .await;
    assert_eq!(other_err.unwrap_err().code, "unimplemented");

    let schemas: pb::ListSchemasResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/ListSchemas",
            pb::ListSchemasRequest { id: pg_id.clone(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert_eq!(schemas.database_name, "shop");
    assert_eq!(schemas.schemas[0].name.name, "public");

    let objs: pb::ListObjectsResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/ListObjects",
            pb::ListObjectsRequest { id: pg_id.clone(), schema: "public".to_owned(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert_eq!(objs.objects[0].name.name, "users");

    let desc: pb::DescribeTableResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/DescribeTable",
            pb::DescribeTableRequest { id: pg_id.clone(), schema: "public".to_owned(), table: "users".to_owned(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert_eq!(desc.estimated_rows, 55);
    assert_eq!(desc.columns[0].name.name, "id");

    let _: pb::RefreshSchemaResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/RefreshSchema",
            pb::RefreshSchemaRequest { id: pg_id.clone(), schema: "public".to_owned(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();

    let ddl: pb::TableDdlResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/TableDdl",
            pb::TableDdlRequest { id: pg_id.clone(), schema: "public".to_owned(), table: "users".to_owned(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert!(ddl.ddl.contains("CREATE TABLE \"public\".\"users\""));

    let comp: pb::CompletionSnapshotResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/CompletionSnapshot",
            pb::CompletionSnapshotRequest { id: pg_id.clone(), schemas: vec!["public".to_owned()], ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap();
    assert_eq!(comp.schemas[0].tables[0].name.name, "users");
    assert_eq!(comp.schemas[0].tables[0].columns[0].name.name, "id");

    let _: vaultpb::LockResponse =
        app.0.unary("/fugue.vault.v1.VaultService/Lock", vaultpb::LockRequest::default(), Some(DEADLINE)).await.unwrap();
    let locked: Result<pb::ListSchemasResponse, CallError> = app
        .0
        .unary("/fugue.database.v1.DatabaseService/ListSchemas", pb::ListSchemasRequest { id: pg_id, ..Default::default() }, Some(DEADLINE))
        .await;
    assert_eq!(locked.unwrap_err().code, "failed_precondition");

    host.stop().await;
}
