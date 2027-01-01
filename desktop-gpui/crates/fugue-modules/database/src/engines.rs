//! What a database engine is to the form and the tree: one row of a table. The views and the draft ask the row
//! and never compare an engine's name, so a new engine is a new row.

use fugue_store::DbEngine;
use gpui_kit_assets::IconName as Lucide;

pub struct Engine {
    pub id: DbEngine,
    pub label: &'static str,
    /// The mark of a connection in the tree.
    pub icon: Lucide,
    /// The tree has databases between a connection and its schemas.
    pub database_level: bool,
    pub default_port: u32,
    /// The scheme a read URL is shown with.
    pub url_scheme: &'static str,
    /// The query parameter that carries the SSL mode in that URL.
    pub url_ssl_param: Option<&'static str>,
    pub ssl: bool,
    pub client_cert: bool,
    pub lists_databases: bool,
    /// The schemas are those of one database, so the read names it (MySQL's schemas are its databases).
    pub schemas_of_database: bool,
    pub schemas_hint: &'static str,
}

/// In the order the form offers them. MariaDB speaks the MySQL protocol.
pub const ENGINES: &[Engine] = &[
    Engine {
        id: DbEngine::Postgres,
        label: "PostgreSQL",
        icon: Lucide::Database,
        database_level: true,
        default_port: 5432,
        url_scheme: "postgresql",
        url_ssl_param: Some("sslmode"),
        ssl: true,
        client_cert: true,
        lists_databases: true,
        schemas_of_database: true,
        schemas_hint: "Choose the schemas the tree shows. With every one ticked, all of them show.",
    },
    Engine {
        id: DbEngine::MySql,
        label: "MySQL",
        icon: Lucide::Cylinder,
        database_level: false,
        default_port: 3306,
        url_scheme: "mysql",
        url_ssl_param: None,
        ssl: true,
        client_cert: true,
        lists_databases: true,
        schemas_of_database: false,
        schemas_hint: "Choose the databases the tree shows (MySQL calls them schemas). With every one ticked, all of them show.",
    },
];

/// The row of an engine. One this app does not know reads as the first: the store refuses to send it.
pub fn engine(id: DbEngine) -> &'static Engine {
    ENGINES.iter().find(|row| row.id == id).unwrap_or(&ENGINES[0])
}
