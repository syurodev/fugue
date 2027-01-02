//! The General tab: what the connection is called and where its server is. The sign-in and what follows it are in
//! `sign_in.rs`.

use fugue_store::{DbNodeContent, DbRead, DbStatus};
use gpui::prelude::*;
use gpui::{div, AnyElement, ClickEvent, Context, Entity, Pixels, Point, SharedString, Window};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    button, field_row, icon_button, shown_file_name, text_input, ButtonKind, ControlSize, FormField, MenuEntry, MenuItem, SegmentedTabs,
    SwatchPicker, TabItem,
};

use super::Form;
use crate::engines::{engine, ENGINES};
use crate::fields::{Edit, Field};

/// The element id of the control of a setting, by the setting's name.
pub(super) fn control_id(field: Field) -> SharedString {
    format!("database-{}", field.name()).into()
}

impl Form {
    /// A one-line field under its label, with the error of its setting.
    pub(super) fn text_field(&self, label: &'static str, input: &Entity<InputState>, field: Field) -> FormField {
        let control = text_input(input, ControlSize::Default).aria_label(label).disabled(self.draft.saving);
        FormField::new(label, control).error(self.error(field)).filled_by_agent(self.marked(field))
    }

    /// Two or three choices, one of which is taken.
    pub(super) fn segmented<V: PartialEq + Clone + 'static>(
        &self,
        field: Field,
        choices: impl IntoIterator<Item = (V, &'static str)>,
        chosen: V,
        pick: impl Fn(&mut Self, V, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.draft.saving;
        let items = choices.into_iter().enumerate().map(|(at, (value, label))| {
            TabItem::new(value, SharedString::from(format!("database-{}-{at}", field.name())), label).disabled(busy)
        });
        let on_pick = cx.listener(move |this, value: &V, window, cx| pick(this, value.clone(), window, cx));
        let id = control_id(field);
        // The track is as wide as its choices, not as the form.
        h_flex().w_full().child(SegmentedTabs::new(id, items, chosen, on_pick)).into_any_element()
    }

    pub(super) fn general(&mut self, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let name = self.at(Field::Name, self.text_field("Name", &self.inputs.name, Field::Name));
        let pick = cx.listener(|this, color: &SharedString, window, cx| this.edit(Edit::Color(color.to_string()), window, cx));
        let swatches = SwatchPicker::new(control_id(Field::Color), self.draft.color.clone(), pick).disabled(self.draft.saving);
        let color = FormField::new("Color", swatches).into_any_element();
        let engines = ENGINES.iter().map(|row| (row.id, row.label));
        let pick = |this: &mut Self, id, window: &mut Window, cx: &mut Context<Self>| this.edit(Edit::Engine(id), window, cx);
        let kind = FormField::new("Database Type", self.segmented(Field::Engine, engines, self.draft.engine, pick, cx));
        let kind = kind.filled_by_agent(self.marked(Field::Engine));
        let host = self.at(Field::Host, self.text_field("Host", &self.inputs.host, Field::Host));
        let port = self.at(Field::Port, self.text_field("Port", &self.inputs.port, Field::Port));
        // Room for the mark beside the port's label, for as long as there is a fill: not by the mark, which goes with
        // the first key the user types.
        let port_share = if self.fill().is_some() { 0.35 } else { 0.25 };
        v_flex()
            .w_full()
            .gap_3()
            .child(name)
            .child(color)
            .child(kind)
            // A URL only starts a new connection: pasted into a saved one, the host could keep its old password.
            .children((!self.draft.saved()).then(|| self.url_field(cx)))
            .child(field_row(stacked, [(1.0 - port_share, host), (port_share, port)]))
            .child(self.sign_in(stacked, cx))
            .child(self.database_field(cx))
            .child(self.comment_field())
            .child(self.environment(cx))
            .into_any_element()
    }

    fn url_field(&self, cx: &mut Context<Self>) -> AnyElement {
        let reading = self.draft.url_read.is_some();
        let busy = reading || self.draft.saving;
        let read = button("database-read-url", "Read URL", ButtonKind::Secondary, ControlSize::Default)
            .loading(reading)
            .disabled(busy || crate::form::inputs::is_blank(&self.inputs.url, cx))
            .on_click(cx.listener(|this, _, window, cx| this.read_url(window, cx)));
        let input = text_input(&self.inputs.url, ControlSize::Default).aria_label("Connection URL").disabled(busy);
        let control = h_flex().w_full().gap_2().items_center().child(div().flex_1().min_w_0().child(input)).child(read);
        let field = FormField::new("Connection URL", control)
            .help("Optional. Paste one to fill the fields below; its password is not shown.")
            .error(self.url_error);
        self.at(Field::Url, field)
    }

    fn database_field(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let listed = self.draft.saved() && engine(self.draft.engine).lists_databases;
        let state = self.store.read(cx).state();
        let read = state.databases_of(&self.workspace.0, &self.draft.id);
        let loading = read.is_some_and(|read| *read.status() == DbStatus::Loading);
        let failed = read.and_then(|read| match read.status() {
            DbStatus::Failed(failure) => Some(failure.message),
            _ => None,
        });
        let input = text_input(&self.inputs.database, ControlSize::Default).aria_label("Database").disabled(self.draft.saving);
        let list = listed.then(|| {
            let label = "Choose from the Server's Databases";
            let ask = cx.listener(|this, event: &ClickEvent, window, cx| this.offer_databases(event.position(), window, cx));
            icon_button("database-databases", ButtonKind::Secondary, Lucide::ChevronsUpDown, label, ControlSize::Default, cx, ask)
                .loading(loading)
                .disabled(loading || self.draft.saving)
        });
        let control = h_flex().w_full().gap_2().items_center().child(div().flex_1().min_w_0().child(input)).children(list);
        let help = match listed {
            true => "Leave empty for the server's default, or choose one the saved connection's server lists.",
            false => "Leave empty for the server's default.",
        };
        let field = FormField::new("Database", control).error(self.error(Field::Database).or(failed));
        let field = field.filled_by_agent(self.marked(Field::Database));
        self.at(Field::Database, field.help(help))
    }

    /// Reads the databases, or opens the menu of those already read.
    fn offer_databases(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (workspace, id) = (self.workspace.0.clone(), self.draft.id.clone());
        let read = self.store.read(cx).state().databases_of(&workspace, &id).and_then(DbRead::value);
        if read.is_some() {
            return self.open_databases(at, window, cx);
        }
        self.menu_wanted = Some(at);
        self.store.update(cx, |store, cx| store.read_databases(&workspace, &id, cx));
    }

    pub(super) fn open_databases(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let read = self.store.read(cx).state().databases_of(&self.workspace.0, &self.draft.id);
        let Some(DbNodeContent::Databases(names)) = read.and_then(DbRead::value) else { return };
        let names = names.clone();
        let current = self.draft.database.trim();
        let mut entries: Vec<MenuEntry> = names
            .iter()
            .enumerate()
            .map(|(ix, ident)| {
                let item = MenuItem::new(ix.to_string(), shown_file_name(&ident.name));
                // The one the form names now is marked.
                MenuEntry::Item(if ident.name == current { item.icon(Lucide::Check) } else { item })
            })
            .collect();
        if entries.is_empty() {
            entries.push(MenuEntry::Heading("The server lists no database".into()));
        }
        let form = cx.entity().downgrade();
        let pick = move |picked: &SharedString, window: &mut Window, cx: &mut gpui::App| {
            let Some(ident) = picked.parse::<usize>().ok().and_then(|ix| names.get(ix)) else { return };
            let name = ident.name.clone();
            form.update(cx, |form, cx| form.edit(Edit::Database(name), window, cx)).ok();
        };
        self.menu.update(cx, |menu, cx| menu.open(at, entries, pick, window, cx));
    }
}
