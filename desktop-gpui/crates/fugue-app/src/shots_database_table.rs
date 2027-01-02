//! Offscreen Dark/Light screenshots of the Database table workbench (FUG-531).

use std::path::Path;

use fugue_module_database::{TableTabs, TableTarget};
use fugue_store::{database_table_answer, database_table_scene, database_table_store, DbIdent, DbObjectKind};
use gpui::{size, AppContext as _, VisualTestAppContext};
use gpui_component::Root;
use ui_kit::px;

fn target(name: &str) -> TableTarget {
    TableTarget {
        connection_id: "conn-pg".to_owned(),
        database: DbIdent::of("shop".to_owned()),
        schema: DbIdent::of("public".to_owned()),
        object: DbIdent::of(name.to_owned()),
        kind: DbObjectKind::Table,
    }
}

pub(crate) fn run(cx: &mut VisualTestAppContext, dir: &Path, suffix: &str) {
    let path = dir.join(format!("database-table-data-{suffix}.png"));
    let overflow = suffix == "light";
    let opened = cx.open_offscreen_window(size(px(1160.0), px(520.0)), |window, cx| {
        let store = cx.new(|_| database_table_store());
        let ws = "ws-shot".to_owned();
        let orders = target("orders");
        store.update(cx, |s, cx| {
            database_table_scene(s, &ws, cx);
        });
        let tabs = cx.new(|cx| TableTabs::new(store.clone(), ws.clone(), cx));
        let owner = tabs.read(cx).owner();
        let orders_key = orders.key(owner, &ws);
        let others: &[&str] = if overflow {
            &[
                "customers",
                "invoices",
                "line_items",
                "payments",
                "shipments",
                "warehouses",
                "inventory_levels",
                "audit_events",
                "webhook_deliveries",
            ]
        } else {
            &["customers"]
        };
        tabs.update(cx, |tabs, cx| {
            for name in others {
                tabs.open(target(name), None, window, cx);
            }
            tabs.open(orders, None, window, cx);
        });
        store.update(cx, |s, cx| {
            database_table_answer(s, &orders_key, cx);
        });
        cx.new(|cx| Root::new(tabs, window, cx))
    });
    let Ok(handle) = opened else {
        eprintln!("could not open window for database-table-data-{suffix}");
        return;
    };
    cx.run_until_parked();
    let _ = cx.update_window(handle.into(), |_, window, _| window.refresh());
    cx.run_until_parked();
    match cx.capture_screenshot(handle.into()) {
        Ok(image) => match image.save(&path) {
            Ok(()) => println!("{}", path.display()),
            Err(err) => eprintln!("could not write {}: {err}", path.display()),
        },
        Err(err) => eprintln!("could not capture database-table-data-{suffix}: {err}"),
    }
    let _ = cx.update_window(handle.into(), |_, window, _| window.remove_window());
}
