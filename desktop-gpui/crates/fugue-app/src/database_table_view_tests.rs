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

#[gpui::test]
fn vault_lock_preserves_edited_form_when_table_tab_behind(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::load_fonts(cx);
        ui_kit::apply(ThemeMode::Light, cx);
    });
    let store = cx.new(|_| DatabaseStore::new(None));
    store.update(cx, |s, _| s.fake_host());
    let slot = cx.new(|cx| DatabaseSlot::new(store.clone(), cx));
    let handle = cx.add_window(|window, cx| {
        store.update(cx, |s, cx| {
            s.fake(|state| state.fake_list("ws-1", vec![conn()]), cx);
        });
        slot.update(cx, |slot, cx| {
            slot.sync(true, true, false, Some(("ws-1".to_owned(), "WS1".to_owned())), cx);
            slot.open_table(target("orders"), window, cx);
        });
        store.update(cx, answer_open_with_rows);
        slot.update(cx, |slot, cx| slot.new_connection(window, cx));
        Root::new(slot.clone(), window, cx)
    });
    cx.run_until_parked();
    let _ = cx.update_window(handle.into(), |_, window, _| window.refresh());
    cx.simulate_input(handle.into(), "edited-name");
    cx.run_until_parked();
    assert!(slot.read_with(cx, |s, _| s.shows_form()));

    store.update(cx, |s, cx| s.fake(DatabaseState::fake_lock, cx));
    cx.run_until_parked();
    assert!(slot.read_with(cx, |s, _| s.shows_form()), "vault lock must not discard an edited form when a table tab was behind");
}

#[gpui::test]
fn workspace_switch_preserves_edited_form_when_table_tab_behind(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::load_fonts(cx);
        ui_kit::apply(ThemeMode::Light, cx);
    });
    let store = cx.new(|_| DatabaseStore::new(None));
    store.update(cx, |s, _| s.fake_host());
    let slot = cx.new(|cx| DatabaseSlot::new(store.clone(), cx));
    let handle = cx.add_window(|window, cx| {
        store.update(cx, |s, cx| {
            s.fake(|state| state.fake_list("ws-1", vec![conn()]), cx);
        });
        slot.update(cx, |slot, cx| {
            slot.sync(true, true, false, Some(("ws-1".to_owned(), "WS1".to_owned())), cx);
            slot.open_table(target("orders"), window, cx);
        });
        store.update(cx, answer_open_with_rows);
        slot.update(cx, |slot, cx| slot.new_connection(window, cx));
        Root::new(slot.clone(), window, cx)
    });
    cx.run_until_parked();
    let _ = cx.update_window(handle.into(), |_, window, _| window.refresh());
    cx.simulate_input(handle.into(), "edited-name");
    cx.run_until_parked();
    assert!(slot.read_with(cx, |s, _| s.shows_form()));

    slot.update(cx, |slot, cx| {
        slot.sync(true, true, false, Some(("ws-2".to_owned(), "WS2".to_owned())), cx);
    });
    cx.run_until_parked();
    assert!(slot.read_with(cx, |s, _| s.shows_form()), "workspace switch must not discard an edited form when a table tab was behind");
}

#[gpui::test]
fn two_table_tabs_on_one_store_use_separate_sessions(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::load_fonts(cx);
        ui_kit::apply(ThemeMode::Light, cx);
    });
    let store = cx.new(|_| DatabaseStore::new(None));
    store.update(cx, |s, _| s.fake_host());
    let tabs_a = cx.new(|cx| TableTabs::new(store.clone(), "ws-1".to_owned(), cx));
    let tabs_b = cx.new(|cx| TableTabs::new(store.clone(), "ws-1".to_owned(), cx));
    let answer_with = |session_id: &str, store: &mut DatabaseStore, cx: &mut Context<DatabaseStore>| {
        for cmd in store.fake_sent() {
            if let DatabaseCommand::OpenSession { ticket, .. } = cmd {
                store.fake_update(DatabaseUpdate::SessionOpened { ticket, result: Ok(session_id.to_owned()) }, cx);
            }
        }
        for cmd in store.fake_sent() {
            if let DatabaseCommand::BrowseTable { ticket, .. } = cmd {
                let resp = DbBrowseResponse {
                    query_id: format!("q-{session_id}"),
                    applied_filter: String::new(),
                    result: DbResult {
                        columns: vec![DbResultColumn { name: "id".to_owned(), type_name: "bigint".to_owned(), ..Default::default() }],
                        rows: vec![DbRow { cells: vec![DbValue { kind: DbValueKind::Int, int_value: 1, ..Default::default() }] }],
                        ..Default::default()
                    },
                    no_backslash_escapes: false,
                };
                store.fake_update(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(resp)) }, cx);
            }
        }
    };
    let handle_a = cx.add_window(|window, cx| {
        store.update(cx, |s, cx| s.fake(|state| state.fake_list("ws-1", vec![conn()]), cx));
        tabs_a.update(cx, |t, cx| t.open(target("orders"), None, window, cx));
        store.update(cx, |s, cx| answer_with("s1", s, cx));
        Root::new(tabs_a.clone(), window, cx)
    });
    let handle_b = cx.add_window(|window, cx| {
        tabs_b.update(cx, |t, cx| t.open(target("orders"), None, window, cx));
        let opens = store.update(cx, |s, _| s.fake_sent());
        assert_eq!(opens.len(), 1, "second window must open its own session");
        assert!(matches!(opens.first(), Some(DatabaseCommand::OpenSession { .. })));
        for cmd in opens {
            if let DatabaseCommand::OpenSession { ticket, .. } = cmd {
                store.update(cx, |s, cx| {
                    s.fake_update(DatabaseUpdate::SessionOpened { ticket, result: Ok("s2".to_owned()) }, cx);
                });
            }
        }
        store.update(cx, |s, cx| {
            for cmd in s.fake_sent() {
                if let DatabaseCommand::BrowseTable { ticket, .. } = cmd {
                    let resp = DbBrowseResponse {
                        query_id: "q-s2".to_owned(),
                        applied_filter: String::new(),
                        result: DbResult {
                            columns: vec![DbResultColumn { name: "id".to_owned(), type_name: "bigint".to_owned(), ..Default::default() }],
                            rows: vec![DbRow { cells: vec![DbValue { kind: DbValueKind::Int, int_value: 1, ..Default::default() }] }],
                            ..Default::default()
                        },
                        no_backslash_escapes: false,
                    };
                    s.fake_update(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(resp)) }, cx);
                }
            }
        });
        Root::new(tabs_b.clone(), window, cx)
    });
    cx.run_until_parked();
    let _ = cx.update_window(handle_a.into(), |_, window, _| window.refresh());
    let _ = cx.update_window(handle_b.into(), |_, window, _| window.refresh());
    cx.run_until_parked();

    let key_a = target("orders").key(tabs_a.read_with(cx, |t, _| t.owner()), "ws-1");
    let key_b = target("orders").key(tabs_b.read_with(cx, |t, _| t.owner()), "ws-1");
    assert_ne!(key_a, key_b);
    assert_eq!(tabs_a.read_with(cx, |t, cx| t.active_row_count(cx)), 1);
    assert_eq!(tabs_b.read_with(cx, |t, cx| t.active_row_count(cx)), 1);

    let tab_key = target("orders").tab_key();
    tabs_b.update(cx, |t, cx| t.close(&tab_key, cx));
    cx.run_until_parked();

    let sent = store.update(cx, |s, _| s.fake_sent());
    assert!(
        sent.iter().any(|cmd| matches!(cmd, DatabaseCommand::CloseSession { session_id, .. } if session_id == "s2")),
        "closing second window tab must close s2"
    );
    assert!(tabs_b.read_with(cx, |t, _| t.is_empty()));
    assert!(!tabs_a.read_with(cx, |t, _| t.is_empty()), "first window tab must remain open");
    assert_eq!(tabs_a.read_with(cx, |t, cx| t.active_row_count(cx)), 1);
    assert_eq!(store.read_with(cx, |s, _| s.state().table_session(&key_a).and_then(|t| t.session_id.clone())), Some("s1".to_owned()));
}
