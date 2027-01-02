//! View-level GPUI tests for table tabs: vault lock drops all UI rows/filter/description and returns
//! `DatabaseSlot` to the start page, and workspace switch resets `Page::Tables` to `Page::Start` (FUG-531).

use fugue_module_database::{DatabaseSlot, TableTabs, TableTarget};
use fugue_store::{
    DatabaseCommand, DatabaseState, DatabaseStore, DatabaseUpdate, DbBrowseResponse, DbColumn, DbConnection, DbEngine, DbIdent,
    DbObjectKind, DbResult, DbResultColumn, DbRow, DbTableDescription, DbValue, DbValueKind,
};
use gpui::{AppContext as _, Context, TestAppContext};
use gpui_component::{Root, ThemeMode};

fn conn() -> DbConnection {
    DbConnection {
        id: "c1".to_owned(),
        name: "pg".to_owned(),
        engine: DbEngine::Postgres,
        database: "shop".to_owned(),
        env_label: "dev".to_owned(),
        ..DbConnection::draft()
    }
}

fn target(name: &str) -> TableTarget {
    TableTarget {
        connection_id: "c1".to_owned(),
        database: DbIdent::of("shop".to_owned()),
        schema: DbIdent::of("public".to_owned()),
        object: DbIdent::of(name.to_owned()),
        kind: DbObjectKind::Table,
    }
}

fn answer_open_with_rows(store: &mut DatabaseStore, cx: &mut Context<DatabaseStore>) {
    let commands = store.fake_sent();
    for cmd in commands {
        if let DatabaseCommand::OpenSession { ticket, .. } = cmd {
            store.fake_update(DatabaseUpdate::SessionOpened { ticket, result: Ok("s1".to_owned()) }, cx);
        }
    }
    for cmd in store.fake_sent() {
        match cmd {
            DatabaseCommand::DescribeTable { ticket, .. } => {
                let desc = DbTableDescription {
                    schema: DbIdent::of("public".to_owned()),
                    name: DbIdent::of("orders".to_owned()),
                    kind: DbObjectKind::Table,
                    columns: vec![DbColumn {
                        name: DbIdent::of("secret_col".to_owned()),
                        col_type: "text".to_owned(),
                        ..Default::default()
                    }],
                    estimated_rows: 1,
                    ..Default::default()
                };
                store.fake_update(DatabaseUpdate::TableDescribed { ticket, result: Ok(Box::new(desc)) }, cx);
            }
            DatabaseCommand::BrowseTable { ticket, .. } => {
                let resp = DbBrowseResponse {
                    query_id: "q1".to_owned(),
                    applied_filter: "secret_col = 'token-123'".to_owned(),
                    result: DbResult {
                        columns: vec![DbResultColumn { name: "secret_col".to_owned(), type_name: "text".to_owned(), ..Default::default() }],
                        rows: vec![DbRow {
                            cells: vec![DbValue { kind: DbValueKind::Text, text: "token-123".to_owned(), ..Default::default() }],
                        }],
                        ..Default::default()
                    },
                    no_backslash_escapes: false,
                };
                store.fake_update(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(resp)) }, cx);
            }
            _ => {}
        }
    }
}

#[gpui::test]
fn vault_lock_clears_table_view_data_and_returns_slot_to_start(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::load_fonts(cx);
        ui_kit::apply(ThemeMode::Light, cx);
    });
    let store = cx.new(|_| DatabaseStore::new(None));
    store.update(cx, |s, _| s.fake_host());
    let slot = cx.new(|cx| DatabaseSlot::new(store.clone(), cx));
    let tabs = cx.new(|cx| TableTabs::new(store.clone(), "ws-1".to_owned(), cx));
    let handle = cx.add_window(|window, cx| {
        store.update(cx, |s, cx| {
            s.fake(|state| state.fake_list("ws-1", vec![conn()]), cx);
        });
        slot.update(cx, |slot, cx| {
            slot.sync(true, true, false, Some(("ws-1".to_owned(), "WS1".to_owned())), cx);
            slot.open_table(target("orders"), window, cx);
        });
        tabs.update(cx, |tabs, cx| tabs.open(target("orders"), None, window, cx));
        store.update(cx, answer_open_with_rows);
        Root::new(tabs.clone(), window, cx)
    });
    cx.run_until_parked();
    let _ = cx.update_window(handle.into(), |_, window, _| window.refresh());
    cx.run_until_parked();

    assert!(slot.read_with(cx, |s, _| s.shows_tables()));
    assert_eq!(tabs.read_with(cx, |t, cx| t.active_row_count(cx)), 1);
    assert_eq!(tabs.read_with(cx, |t, cx| t.active_filter_text(cx)), "secret_col = 'token-123'");

    store.update(cx, |s, cx| s.fake(DatabaseState::fake_lock, cx));
    cx.run_until_parked();

    assert!(!slot.read_with(cx, |s, _| s.shows_tables()), "slot must return to start page after lock");
    assert!(tabs.read_with(cx, |t, _| t.is_empty()), "TableTabs must drop all tabs after lock");
    assert_eq!(tabs.read_with(cx, |t, cx| t.active_row_count(cx)), 0);
    assert!(tabs.read_with(cx, |t, cx| t.active_filter_text(cx)).is_empty());
}

#[gpui::test]
fn workspace_switch_closes_tables_and_returns_slot_to_start(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::load_fonts(cx);
        ui_kit::apply(ThemeMode::Light, cx);
    });
    let store = cx.new(|_| DatabaseStore::new(None));
    store.update(cx, |s, _| s.fake_host());
    let slot = cx.new(|cx| DatabaseSlot::new(store.clone(), cx));
    let _ = cx.add_window(|window, cx| {
        store.update(cx, |s, cx| {
            s.fake(|state| state.fake_list("ws-1", vec![conn()]), cx);
        });
        slot.update(cx, |slot, cx| {
            slot.sync(true, true, false, Some(("ws-1".to_owned(), "WS1".to_owned())), cx);
            slot.open_table(target("orders"), window, cx);
        });
        Root::new(slot.clone(), window, cx)
    });
    cx.run_until_parked();
    assert!(slot.read_with(cx, |s, _| s.shows_tables()));

    slot.update(cx, |slot, cx| {
        slot.sync(true, true, false, Some(("ws-2".to_owned(), "WS2".to_owned())), cx);
    });
    cx.run_until_parked();
    assert!(!slot.read_with(cx, |s, _| s.shows_tables()), "workspace switch must reset Page::Tables to Page::Start");
}
