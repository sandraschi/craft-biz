//! Resource screens: declare a record type once, get the list screen.
//!
//! A [`Resource`] names the columns of a record and the tools that act on it.
//! From that it draws the toolbar (New, the actions of the selected row, Copy
//! CSV, row count), the sortable virtual table filtered by the window's search
//! box, and the detail pane. Rows are the JSON objects a list tool returns (or
//! `serde_json::to_value` of the app's structs), so the screen, the CLI and
//! MCP show the same fields.
//!
//! Like every widget of the kit it never changes data: buttons queue tool
//! calls or open the tool's generated form through [`Frame`].
//!
//! ```ignore
//! let items = Resource::new("stock.items", "sku")
//!     .column(Column::new("sku", "SKU").mono())
//!     .column(Column::new("name", "Name").weight(2.0))
//!     .column(Column::new("unit_cost_cents", "Avg cost").cents())
//!     .create("New SKU", "stock_item_upsert")
//!     .action(Action::form("Receive", "stock_receive").arg("sku", "sku"))
//!     .action(Action::form("Edit", "stock_item_upsert").args(&["sku", "name"]).on_open());
//! items.show(ui, &self.item_rows, &mut self.items_state, f);
//! // in SuiteApp::detail:
//! items.detail(ui, &self.item_rows, &self.items_state, f)
//! ```

use crate::a11y::{self, AutomationId};
use crate::app::Frame;
use crate::palette::scalar;
use crate::table::{Cell, Col, Table, TableEvent};
use crate::theme::{self, semibold};
use crate::widgets;
use egui::{RichText, Ui};
use serde_json::{Map, Value};

type CellFn = Box<dyn Fn(&Value) -> Cell>;

/// How a column shows its field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColKind {
    Text,
    Strong,
    Weak,
    Mono,
    /// Whole number, right-aligned, sorted numerically.
    Int,
    /// Integer cents shown as an ONORM amount ("1.250,50"), red when negative.
    Cents,
    /// ISO date shown as DD.MM.YYYY.
    Date,
    /// A person's name with an avatar.
    Person,
}

/// One column of a [`Resource`]: a field of the row and how to show it.
pub struct Column {
    pub field: String,
    pub title: String,
    pub weight: f32,
    pub kind: ColKind,
    /// 0 = always shown; higher numbers are hidden first in a narrow window.
    pub prio: u8,
    cell: Option<CellFn>,
}

impl Column {
    pub fn new(field: impl Into<String>, title: impl Into<String>) -> Column {
        Column {
            field: field.into(),
            title: title.into(),
            weight: 1.0,
            kind: ColKind::Text,
            prio: 0,
            cell: None,
        }
    }
    pub fn weight(mut self, w: f32) -> Column {
        self.weight = w;
        self
    }
    pub fn prio(mut self, p: u8) -> Column {
        self.prio = p;
        self
    }
    pub fn kind(mut self, k: ColKind) -> Column {
        self.kind = k;
        self
    }
    pub fn strong(self) -> Column {
        self.kind(ColKind::Strong)
    }
    pub fn weak(self) -> Column {
        self.kind(ColKind::Weak)
    }
    pub fn mono(self) -> Column {
        self.kind(ColKind::Mono)
    }
    pub fn int(self) -> Column {
        self.kind(ColKind::Int)
    }
    pub fn cents(self) -> Column {
        self.kind(ColKind::Cents)
    }
    pub fn date(self) -> Column {
        self.kind(ColKind::Date)
    }
    pub fn person(self) -> Column {
        self.kind(ColKind::Person)
    }
    /// Compute the cell from the whole row (a pill by status, a derived
    /// amount). `kind` still decides alignment and numeric sorting.
    pub fn cell(mut self, f: impl Fn(&Value) -> Cell + 'static) -> Column {
        self.cell = Some(Box::new(f));
        self
    }

    /// The cell this column shows for `row`.
    pub fn render(&self, row: &Value) -> Cell {
        if let Some(f) = &self.cell {
            return f(row);
        }
        let v = &row[self.field.as_str()];
        if v.is_null() {
            return Cell::Empty;
        }
        match self.kind {
            ColKind::Text | ColKind::Int => Cell::Text(scalar(v)),
            ColKind::Strong => Cell::Strong(scalar(v)),
            ColKind::Weak => Cell::Weak(scalar(v)),
            ColKind::Mono => Cell::Mono(scalar(v)),
            ColKind::Person => Cell::Person(scalar(v)),
            ColKind::Cents => match v.as_i64() {
                Some(c) => Cell::Money(craft_biz::Money::from_cents(c).format_de()),
                None => Cell::Text(scalar(v)),
            },
            ColKind::Date => {
                let s = scalar(v);
                // A timestamp keeps its date part; anything else shows as it is.
                let day = s.get(..10).unwrap_or(&s);
                match craft_biz::at::parse_date(day) {
                    Ok(d) => Cell::Text(craft_biz::at::format_date_de(d)),
                    Err(_) => Cell::Text(s),
                }
            }
        }
    }

    fn col(&self) -> Col {
        let c = if matches!(self.kind, ColKind::Int | ColKind::Cents) {
            Col::num(self.title.clone(), self.weight)
        } else {
            Col::new(self.title.clone(), self.weight)
        };
        c.prio(self.prio)
    }
}

/// What a row action does with its tool.
#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    /// Open the tool's generated form, prefilled from the row.
    Form,
    /// Run the tool at once with arguments taken from the row.
    Run,
    /// Ask first (`{key}` in the question is replaced by the row key), then run.
    Confirm(String),
}

/// A tool offered for the selected row.
#[derive(Debug, Clone)]
pub struct Action {
    pub label: String,
    pub tool: String,
    /// (tool argument, row field) pairs.
    pub args: Vec<(String, String)>,
    pub mode: Mode,
    pub danger: bool,
    /// Double-clicking a row fires this action.
    pub on_open: bool,
}

impl Action {
    fn new(label: impl Into<String>, tool: &str, mode: Mode) -> Action {
        Action {
            label: label.into(),
            tool: tool.to_string(),
            args: Vec::new(),
            mode,
            danger: false,
            on_open: false,
        }
    }
    pub fn form(label: impl Into<String>, tool: &str) -> Action {
        Action::new(label, tool, Mode::Form)
    }
    pub fn run(label: impl Into<String>, tool: &str) -> Action {
        Action::new(label, tool, Mode::Run)
    }
    pub fn confirm(label: impl Into<String>, tool: &str, question: impl Into<String>) -> Action {
        Action::new(label, tool, Mode::Confirm(question.into()))
    }
    /// Fill tool argument `arg` from row field `field`.
    pub fn arg(mut self, arg: &str, field: &str) -> Action {
        self.args.push((arg.to_string(), field.to_string()));
        self
    }
    /// Fill each argument from the row field of the same name.
    pub fn args(mut self, names: &[&str]) -> Action {
        for n in names {
            self.args.push((n.to_string(), n.to_string()));
        }
        self
    }
    /// Draw the button in the danger colour (delete, storno).
    pub fn danger(mut self) -> Action {
        self.danger = true;
        self
    }
    /// Fire this action when a row is double-clicked.
    pub fn on_open(mut self) -> Action {
        self.on_open = true;
        self
    }

    /// Queue this action for `row` on the frame. Null fields are left out.
    pub fn fire(&self, row: &Value, key: &str, f: &mut Frame) {
        match &self.mode {
            Mode::Form => {
                let filled: Vec<(String, String)> = self
                    .args
                    .iter()
                    .filter(|(_, field)| !row[field.as_str()].is_null())
                    .map(|(arg, field)| (arg.clone(), scalar(&row[field.as_str()])))
                    .collect();
                let refs: Vec<(&str, &str)> = filled
                    .iter()
                    .map(|(a, v)| (a.as_str(), v.as_str()))
                    .collect();
                f.form(&self.tool, &refs);
            }
            Mode::Run => f.run(self.label.clone(), &self.tool, self.typed_args(row)),
            Mode::Confirm(question) => f.run_confirm(
                question.replace("{key}", key),
                self.label.clone(),
                &self.tool,
                self.typed_args(row),
            ),
        }
    }

    /// Arguments with the row's own JSON types (numbers stay numbers).
    fn typed_args(&self, row: &Value) -> Value {
        let mut m = Map::new();
        for (arg, field) in &self.args {
            let v = &row[field.as_str()];
            if !v.is_null() {
                m.insert(arg.clone(), v.clone());
            }
        }
        Value::Object(m)
    }
}

/// Selection of one resource screen, owned by the app.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResourceState {
    pub selected: Option<String>,
}

/// A record type: its key field, columns and tools.
pub struct Resource {
    /// Stable id, also the prefix of the automation ids (`stock.items`).
    pub id: String,
    /// Row field that identifies a record.
    pub key: String,
    pub columns: Vec<Column>,
    /// (button label, tool) for a new record.
    pub create: Option<(String, String)>,
    pub actions: Vec<Action>,
    /// (title, hint) shown when there are no rows at all.
    pub empty: (String, String),
}

impl Resource {
    pub fn new(id: impl Into<String>, key: impl Into<String>) -> Resource {
        Resource {
            id: id.into(),
            key: key.into(),
            columns: Vec::new(),
            create: None,
            actions: Vec::new(),
            empty: (String::new(), String::new()),
        }
    }
    pub fn column(mut self, c: Column) -> Resource {
        self.columns.push(c);
        self
    }
    pub fn create(mut self, label: impl Into<String>, tool: &str) -> Resource {
        self.create = Some((label.into(), tool.to_string()));
        self
    }
    pub fn action(mut self, a: Action) -> Resource {
        self.actions.push(a);
        self
    }
    pub fn empty(mut self, title: impl Into<String>, hint: impl Into<String>) -> Resource {
        self.empty = (title.into(), hint.into());
        self
    }

    /// Key of `row` as text.
    pub fn key_of(&self, row: &Value) -> String {
        scalar(&row[self.key.as_str()])
    }

    /// The selected row, if it still exists.
    pub fn selected<'a>(&self, rows: &'a [Value], st: &ResourceState) -> Option<&'a Value> {
        let key = st.selected.as_deref()?;
        rows.iter().find(|r| self.key_of(r) == key)
    }

    /// Table rows for `rows`, keeping those where some cell contains every
    /// word of `search` (case-insensitive). Empty search keeps all.
    pub fn table_rows(&self, rows: &[Value], search: &str) -> Vec<(String, Vec<Cell>)> {
        let words: Vec<String> = search
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        rows.iter()
            .map(|r| {
                (
                    self.key_of(r),
                    self.columns.iter().map(|c| c.render(r)).collect::<Vec<_>>(),
                )
            })
            .filter(|(_, cells)| {
                let hay = cells
                    .iter()
                    .map(|c| c.text().to_lowercase())
                    .collect::<Vec<_>>()
                    .join(" ");
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .collect()
    }

    fn cols(&self) -> Vec<Col> {
        self.columns.iter().map(Column::col).collect()
    }

    /// Semicolon CSV of the rows that match `search`, in the given order.
    pub fn csv(&self, rows: &[Value], search: &str) -> String {
        let cols = self.cols();
        let data = self.table_rows(rows, search);
        Table::new(("resource_csv", self.id.as_str()), &cols, &data).csv()
    }

    fn automation(&self, part: &str) -> String {
        a11y::sanitize(&format!("{}.{part}", self.id))
    }

    fn action_buttons(&self, ui: &mut Ui, row: &Value, f: &mut Frame, place: &str) {
        let key = self.key_of(row);
        for a in &self.actions {
            let resp = if a.danger {
                widgets::danger(ui, &a.label)
            } else {
                ui.button(a.label.as_str())
            };
            let id = self.automation(&format!("{place}.{}", a.tool));
            if resp.automation_id(&id).clicked() {
                a.fire(row, &key, f);
            }
        }
    }

    /// Toolbar and table. Selection goes into `st`; the window's search box
    /// (`f.search`) filters the rows.
    pub fn show(&self, ui: &mut Ui, rows: &[Value], st: &mut ResourceState, f: &mut Frame) {
        let t = theme::current(ui.ctx());
        let data = self.table_rows(rows, &f.search);
        if st.selected.is_some() && self.selected(rows, st).is_none() {
            // The record is gone (deleted, or another company was opened).
            st.selected = None;
        }
        ui.horizontal_wrapped(|ui| {
            if let Some((label, tool)) = &self.create {
                let id = self.automation("new");
                if widgets::primary(ui, label).automation_id(&id).clicked() {
                    f.form(tool, &[]);
                }
            }
            if let Some(row) = self.selected(rows, st) {
                ui.separator();
                ui.label(RichText::new(self.key_of(row)).family(semibold()));
                self.action_buttons(ui, row, f, "row");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let id = self.automation("copy_csv");
                if ui
                    .button(crate::catalog::tr("Copy CSV"))
                    .on_hover_text(crate::catalog::tr(
                        "Copy the rows shown here to the clipboard",
                    ))
                    .automation_id(&id)
                    .clicked()
                {
                    ui.ctx().copy_text(self.csv(rows, &f.search));
                    f.toast(crate::catalog::tr("CSV copied"), crate::Tone::Ok);
                }
                ui.label(
                    RichText::new(crate::catalog::trf(
                        "{shown} of {total}",
                        &[("shown", &data.len()), ("total", &rows.len())],
                    ))
                    .color(t.text_weak),
                );
            });
        });
        ui.add_space(6.0);
        if rows.is_empty() {
            if !self.empty.0.is_empty() {
                widgets::empty_state(ui, &self.empty.0, &self.empty.1);
            }
            return;
        }
        let cols = self.cols();
        let events = Table::new(("resource", self.id.as_str()), &cols, &data)
            .selected(st.selected.as_deref())
            .filter_box(false)
            .show(ui);
        for ev in events {
            match ev {
                TableEvent::Select(id) => st.selected = Some(id),
                TableEvent::Open(id) => {
                    st.selected = Some(id.clone());
                    let row = rows.iter().find(|r| self.key_of(r) == id);
                    if let (Some(row), Some(a)) = (row, self.actions.iter().find(|a| a.on_open)) {
                        a.fire(row, &id, f);
                    }
                }
            }
        }
    }

    /// Detail pane of the selected row: every column, then the row's other
    /// plain fields, then the actions. With nothing selected it shows a hint
    /// and returns false; an app that wants the pane only for a selection
    /// answers `SuiteApp::has_detail` from its own selection.
    pub fn detail(&self, ui: &mut Ui, rows: &[Value], st: &ResourceState, f: &mut Frame) -> bool {
        let Some(row) = self.selected(rows, st) else {
            widgets::empty_state(
                ui,
                crate::catalog::tr("Nothing selected"),
                crate::catalog::tr("Select a row to see its details."),
            );
            return false;
        };
        widgets::section(ui, &self.key_of(row), None);
        for c in &self.columns {
            let text = c.render(row).text();
            widgets::field(ui, &c.title, |ui| {
                ui.label(if text.is_empty() { "-" } else { text.as_str() });
            });
        }
        if let Some(obj) = row.as_object() {
            for (k, v) in obj {
                let shown = self.columns.iter().any(|c| &c.field == k);
                if !shown && !v.is_object() && !v.is_array() && !v.is_null() {
                    widgets::field(ui, k, |ui| {
                        ui.label(scalar(v));
                    });
                }
            }
        }
        if !self.actions.is_empty() {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| self.action_buttons(ui, row, f, "detail"));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tone;
    use serde_json::json;

    fn rows() -> Vec<Value> {
        vec![
            json!({ "sku": "MOCK-1", "name": "Mock bolt M8", "qty": 40, "min": 10,
                    "cost_cents": 125050, "since": "2026-11-09", "bin": "A-01" }),
            json!({ "sku": "MOCK-2", "name": "Mock washer", "qty": 3, "min": 10,
                    "cost_cents": -250, "since": "2026-12-01T08:15:00Z", "bin": null }),
        ]
    }

    fn resource() -> Resource {
        Resource::new("stock.items", "sku")
            .column(Column::new("sku", "SKU").mono())
            .column(Column::new("name", "Name").weight(2.0))
            .column(Column::new("qty", "Qty").int().cell(|r| {
                let q = r["qty"].as_i64().unwrap_or(0);
                if q <= r["min"].as_i64().unwrap_or(0) {
                    Cell::Pill(q.to_string(), Tone::Warn)
                } else {
                    Cell::Text(q.to_string())
                }
            }))
            .column(Column::new("cost_cents", "Cost").cents())
            .column(Column::new("since", "Since").date())
            .create("New SKU", "stock_item_upsert")
            .action(Action::form("Receive", "stock_receive").arg("sku", "sku"))
            .action(
                Action::form("Edit", "stock_item_upsert")
                    .args(&["sku", "name", "bin"])
                    .on_open(),
            )
            .action(
                Action::run("Count", "stock_count")
                    .arg("sku", "sku")
                    .arg("qty", "qty"),
            )
            .action(
                Action::confirm("Delete", "stock_delete", "Delete {key}?")
                    .arg("sku", "sku")
                    .danger(),
            )
    }

    #[test]
    fn columns_render_cents_dates_and_computed_cells() {
        let res = resource();
        let data = res.table_rows(&rows(), "");
        assert_eq!(data.len(), 2);
        assert_eq!(data[0].0, "MOCK-1");
        assert_eq!(data[0].1[0], Cell::Mono("MOCK-1".into()));
        assert_eq!(data[0].1[2], Cell::Text("40".into()));
        assert_eq!(
            data[0].1[3],
            Cell::Money(craft_biz::Money::from_cents(125_050).format_de())
        );
        assert_eq!(data[0].1[4], Cell::Text("09.11.2026".into()));
        assert_eq!(data[1].1[2], Cell::Pill("3".into(), Tone::Warn));
        assert_eq!(
            data[1].1[4],
            Cell::Text("01.12.2026".into()),
            "a timestamp shows its date"
        );
        let cols = res.cols();
        assert!(cols[2].numeric && cols[3].numeric && !cols[1].numeric);
    }

    #[test]
    fn search_needs_every_word_in_some_cell() {
        let res = resource();
        assert_eq!(res.table_rows(&rows(), "WASHER").len(), 1);
        assert_eq!(res.table_rows(&rows(), "mock m8").len(), 1);
        assert_eq!(res.table_rows(&rows(), "mock").len(), 2);
        assert_eq!(res.table_rows(&rows(), "invoice").len(), 0);
        let csv = res.csv(&rows(), "washer");
        assert!(csv.starts_with("SKU;Name;Qty;Cost;Since\n"));
        assert_eq!(csv.lines().count(), 2, "header and the one matching row");
    }

    #[test]
    fn actions_queue_forms_and_typed_calls() {
        let res = resource();
        let all = rows();
        let mut f = Frame::idle();
        // Edit on the second row: the null bin is left out of the prefill.
        res.actions[1].fire(&all[1], "MOCK-2", &mut f);
        assert_eq!(
            f.queued_forms(),
            &[(
                "stock_item_upsert".to_string(),
                vec![
                    ("sku".to_string(), "MOCK-2".to_string()),
                    ("name".to_string(), "Mock washer".to_string()),
                ]
            )]
        );
        res.actions[2].fire(&all[0], "MOCK-1", &mut f);
        res.actions[3].fire(&all[0], "MOCK-1", &mut f);
        let calls = f.queued_calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].tool, "stock_count");
        assert_eq!(
            calls[0].args,
            json!({ "sku": "MOCK-1", "qty": 40 }),
            "numbers stay numbers"
        );
        assert_eq!(calls[0].confirm, None);
        assert_eq!(calls[1].confirm.as_deref(), Some("Delete MOCK-1?"));
    }

    #[test]
    fn selection_follows_the_rows() {
        let res = resource();
        let all = rows();
        let st = ResourceState {
            selected: Some("MOCK-2".into()),
        };
        assert_eq!(
            res.selected(&all, &st).map(|r| res.key_of(r)),
            Some("MOCK-2".to_string())
        );
        let gone = ResourceState {
            selected: Some("MOCK-9".into()),
        };
        assert!(res.selected(&all, &gone).is_none());
    }

    struct Screen {
        st: ResourceState,
        forms: Vec<String>,
        detail_shown: bool,
    }

    /// Real frames: toolbar, table and detail pane draw, and the buttons work.
    #[test]
    fn screen_draws_and_buttons_queue_their_tools() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let res = resource();
        let all = rows();
        let mut fonts_ready = false;
        let mut h = egui_kittest::Harness::builder()
            .with_size([1100.0, 700.0])
            .build_ui_state(
                move |ui, s: &mut Screen| {
                    if !fonts_ready {
                        theme::install_fonts(ui.ctx());
                        theme::apply(ui.ctx(), false);
                        fonts_ready = true;
                        return;
                    }
                    let mut f = Frame::idle();
                    res.show(ui, &all, &mut s.st, &mut f);
                    ui.separator();
                    s.detail_shown = res.detail(ui, &all, &s.st, &mut f);
                    for (tool, _) in f.queued_forms() {
                        s.forms.push(tool.clone());
                    }
                },
                Screen {
                    st: ResourceState::default(),
                    forms: Vec::new(),
                    detail_shown: false,
                },
            );
        h.run_steps(3);
        assert!(!h.state().detail_shown, "nothing selected yet");
        assert_eq!(
            h.get_by_label("New SKU")
                .accesskit_node()
                .author_id()
                .map(str::to_string)
                .as_deref(),
            Some("stock.items.new")
        );
        h.get_by_label("New SKU").click();
        h.run_steps(2);
        assert_eq!(h.state().forms, vec!["stock_item_upsert".to_string()]);

        h.state_mut().st.selected = Some("MOCK-2".into());
        h.run_steps(2);
        assert!(h.state().detail_shown);
        assert_eq!(
            h.query_all_by_label("Receive").count(),
            2,
            "once in the toolbar, once in the detail pane"
        );
        h.state_mut().st.selected = Some("MOCK-9".into());
        h.run_steps(2);
        assert_eq!(
            h.state().st.selected,
            None,
            "a vanished record is deselected"
        );
    }

    #[test]
    fn automation_ids_are_valid() {
        let res = resource();
        for part in [
            "new",
            "copy_csv",
            "row.stock_receive",
            "detail.stock_delete",
        ] {
            let id = res.automation(part);
            assert!(a11y::is_valid(&id), "{id}");
        }
    }
}
