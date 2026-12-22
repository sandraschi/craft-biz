//! Schema forms: an edit form generated from an MCP tool's `inputSchema`.
//!
//! The command palette draws its forms with this module, and so does any view
//! that wants a form of its own ([`Form::ui`] draws into any `Ui`). One form
//! code path means a field kind added here shows up everywhere.
//!
//! Field kinds come from the JSON schema of the property:
//!
//! | schema | kind | what the user types | what the tool gets |
//! |---|---|---|---|
//! | `"type": "string"` | [`Kind::Str`] | text | string |
//! | `"type": "string", "format": "multiline"` | [`Kind::Text`] | several lines | string |
//! | `"type": "string", "format": "date"` | [`Kind::Date`] | `24.12.2026` or `2026-12-24` | `"2026-12-24"` |
//! | `"type": "integer"` | [`Kind::Int`] | whole number | integer |
//! | `"type": "integer", "format": "money-cents"` | [`Kind::Money`] | `1.250,50` | `125050` |
//! | `"type": "number"` | [`Kind::Num`] | `0,9` or `0.9` | number |
//! | `"type": "boolean"` | [`Kind::Bool`] | checkbox | bool |
//! | `"enum": [...]` | [`Kind::Enum`] | pick one | string |
//! | `"type": "object"` / `"array"` | [`Kind::Json`] | JSON | value |
//!
//! Money is opt-in by `format` on purpose: an integer argument whose name ends
//! in `_cents` stays a plain whole number, so existing tools keep their meaning.
//! A view can still switch a field with [`Form::kind`], and turn a free-text
//! field into a pick list with [`Form::options`] (a lookup of existing keys).

use crate::theme::{self, semibold, Tone};
use egui::{RichText, Ui};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Str,
    Int,
    Num,
    Bool,
    Enum(Vec<String>),
    Json,
    /// Calendar date; typed as DD.MM.YYYY or ISO, sent as ISO `YYYY-MM-DD`.
    Date,
    /// Amount typed in ONORM A 1080 form ("1.250,50"), sent as integer cents.
    Money,
    /// Text over several lines.
    Text,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub required: bool,
    pub nullable: bool,
    pub description: String,
    pub text: String,
    pub flag: bool,
    pub null: bool,
    /// Shown in place of `name` when set (e.g. a translated column title).
    pub label: Option<String>,
}

impl Field {
    /// The argument value this field sends. `Ok(None)` = leave the argument out.
    pub fn value(&self) -> Result<Option<Value>, String> {
        if self.nullable && self.null {
            return Ok(Some(Value::Null));
        }
        let t = self.text.trim();
        if let Kind::Bool = self.kind {
            return Ok(if self.flag || self.required {
                Some(Value::Bool(self.flag))
            } else {
                None
            });
        }
        if t.is_empty() {
            return if self.required {
                Err(crate::catalog::trf(
                    "{field} is required",
                    &[("field", &self.name)],
                ))
            } else {
                Ok(None)
            };
        }
        let v = match &self.kind {
            Kind::Bool => Value::Bool(self.flag),
            Kind::Str | Kind::Enum(_) => Value::String(t.to_string()),
            // Keep the line breaks the user typed; only the ends are trimmed.
            Kind::Text => Value::String(t.to_string()),
            Kind::Int => t.parse::<i64>().map(Value::from).map_err(|_| {
                crate::catalog::trf("{field}: whole number expected", &[("field", &self.name)])
            })?,
            Kind::Num => t
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .and_then(|n| serde_json::Number::from_f64(n).map(Value::Number))
                .ok_or_else(|| {
                    crate::catalog::trf("{field}: number expected", &[("field", &self.name)])
                })?,
            Kind::Date => craft_biz::at::parse_date(t)
                .map(|d| Value::String(d.to_string()))
                .map_err(|_| {
                    crate::catalog::trf(
                        "{field}: date expected (DD.MM.YYYY)",
                        &[("field", &self.name)],
                    )
                })?,
            Kind::Money => craft_biz::Money::parse_de(t)
                .map(|m| Value::from(m.cents()))
                .map_err(|_| {
                    crate::catalog::trf(
                        "{field}: amount expected (1.250,50)",
                        &[("field", &self.name)],
                    )
                })?,
            Kind::Json => {
                serde_json::from_str(t).map_err(|e| format!("{}: JSON: {e}", self.name))?
            }
        };
        Ok(Some(v))
    }

    /// What is wrong with the text typed so far. An empty field is never a
    /// problem here: "required" is only reported when the form is sent.
    pub fn problem(&self) -> Option<String> {
        if self.text.trim().is_empty() || (self.nullable && self.null) {
            return None;
        }
        self.value().err()
    }

    fn caption(&self) -> String {
        let base = self.label.as_deref().unwrap_or(&self.name);
        if self.required {
            format!("{base} *")
        } else {
            base.to_string()
        }
    }
}

#[derive(Debug, Clone)]
pub struct Form {
    pub tool: String,
    pub description: String,
    pub fields: Vec<Field>,
    pub error: Option<String>,
}

fn kind_of(p: &Value, main: &str) -> Kind {
    if let Some(e) = p["enum"].as_array() {
        return Kind::Enum(
            e.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
        );
    }
    let format = p["format"].as_str().unwrap_or("");
    match (main, format) {
        ("string", "date") => Kind::Date,
        ("string", "multiline") => Kind::Text,
        ("integer", "money-cents") => Kind::Money,
        ("integer", _) => Kind::Int,
        ("number", _) => Kind::Num,
        ("boolean", _) => Kind::Bool,
        ("object" | "array", _) => Kind::Json,
        _ => Kind::Str,
    }
}

impl Form {
    /// Build a form from an MCP tool object (`name`, `description`, `inputSchema`).
    pub fn from_tool(tool: &Value) -> Form {
        let schema = &tool["inputSchema"];
        let required: Vec<&str> = schema["required"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let mut fields = Vec::new();
        if let Some(props) = schema["properties"].as_object() {
            for (name, p) in props {
                let types: Vec<String> = match &p["type"] {
                    Value::String(s) => vec![s.clone()],
                    Value::Array(a) => a
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                    _ => vec!["string".into()],
                };
                let nullable = types.iter().any(|t| t == "null");
                let main = types
                    .iter()
                    .find(|t| *t != "null")
                    .cloned()
                    .unwrap_or_else(|| "string".into());
                fields.push(Field {
                    name: name.clone(),
                    kind: kind_of(p, &main),
                    required: required.contains(&name.as_str()),
                    nullable,
                    description: p["description"].as_str().unwrap_or("").to_string(),
                    text: String::new(),
                    flag: false,
                    null: false,
                    label: None,
                });
            }
        }
        fields.sort_by_key(|f| !f.required);
        Form {
            tool: tool["name"].as_str().unwrap_or("").to_string(),
            description: tool["description"].as_str().unwrap_or("").to_string(),
            fields,
            error: None,
        }
    }

    /// Arguments for `Command::from_tool`. Empty optional fields are left out.
    pub fn args(&self) -> Result<Value, String> {
        let mut m = Map::new();
        for f in &self.fields {
            if let Some(v) = f.value()? {
                m.insert(f.name.clone(), v);
            }
        }
        Ok(Value::Object(m))
    }

    /// Prefill a field (e.g. the selected record's key).
    pub fn set(&mut self, name: &str, value: &str) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.name == name) {
            if f.kind == Kind::Bool {
                f.flag = matches!(value, "true" | "1" | "yes");
            } else {
                f.text = value.to_string();
            }
        }
    }

    /// Prefill a money field from integer cents (shown as "1.250,50").
    pub fn set_cents(&mut self, name: &str, cents: i64) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.name == name) {
            f.text = craft_biz::Money::from_cents(cents).format_de();
        }
    }

    /// Change how a field is edited (e.g. an integer cents argument as [`Kind::Money`]).
    pub fn kind(&mut self, name: &str, kind: Kind) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.name == name) {
            f.kind = kind;
        }
    }

    /// Turn a field into a pick list of `options` (a lookup of existing keys).
    /// An empty list leaves the field as it is, so the user can still type.
    pub fn options(&mut self, name: &str, options: Vec<String>) {
        if !options.is_empty() {
            self.kind(name, Kind::Enum(options));
        }
    }

    /// Show `label` for a field in place of its argument name.
    pub fn label(&mut self, name: &str, label: impl Into<String>) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.name == name) {
            f.label = Some(label.into());
        }
    }

    /// First problem among the fields typed so far (empty fields are skipped).
    pub fn first_problem(&self) -> Option<String> {
        self.fields.iter().find_map(Field::problem)
    }

    /// Draw the fields and the error box. The caller draws its own buttons and
    /// calls [`Form::args`] when the user sends the form.
    pub fn ui(&mut self, ui: &mut Ui) {
        let t = theme::current(ui.ctx());
        let (danger, danger_bg) = theme::tone_colors(Tone::Danger, t.dark);
        egui::Grid::new(("craft_form", &self.tool))
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                for f in &mut self.fields {
                    ui.label(RichText::new(f.caption()).family(semibold()))
                        .on_hover_text(&f.description);
                    ui.horizontal(|ui| {
                        let enabled = !(f.nullable && f.null);
                        ui.add_enabled_ui(enabled, |ui| field_editor(ui, f));
                        if f.nullable {
                            ui.checkbox(&mut f.null, crate::catalog::tr("clear"))
                                .on_hover_text(crate::catalog::tr("Send null: removes the value"));
                        }
                        if let Some(p) = f.problem() {
                            ui.label(RichText::new(p).color(danger).size(12.5));
                        }
                    });
                    ui.end_row();
                }
            });
        if let Some(e) = &self.error {
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(danger_bg)
                .corner_radius(6)
                .inner_margin(8)
                .show(ui, |ui| {
                    ui.label(RichText::new(e).color(danger));
                });
        }
    }
}

fn field_editor(ui: &mut Ui, f: &mut Field) {
    match &f.kind {
        Kind::Bool => {
            ui.checkbox(&mut f.flag, "");
        }
        Kind::Enum(opts) => {
            egui::ComboBox::from_id_salt(("pal_enum", &f.name))
                .selected_text(if f.text.is_empty() {
                    "(choose)"
                } else {
                    f.text.as_str()
                })
                .show_ui(ui, |ui| {
                    if !f.required {
                        ui.selectable_value(&mut f.text, String::new(), "(none)");
                    }
                    for o in opts {
                        ui.selectable_value(&mut f.text, o.clone(), o);
                    }
                });
        }
        Kind::Json => {
            ui.add(
                egui::TextEdit::multiline(&mut f.text)
                    .code_editor()
                    .desired_rows(3)
                    .desired_width(380.0)
                    .hint_text("JSON"),
            );
        }
        Kind::Text => {
            ui.add(
                egui::TextEdit::multiline(&mut f.text)
                    .desired_rows(4)
                    .desired_width(380.0)
                    .hint_text(&f.description),
            );
        }
        Kind::Date => {
            ui.add(
                egui::TextEdit::singleline(&mut f.text)
                    .desired_width(130.0)
                    .hint_text("DD.MM.YYYY"),
            );
        }
        Kind::Money => {
            ui.add(
                egui::TextEdit::singleline(&mut f.text)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(130.0)
                    .hint_text("0,00"),
            );
            ui.label("EUR");
        }
        Kind::Str | Kind::Int | Kind::Num => {
            let pathlike = f.kind == Kind::Str && is_path_field(&f.name);
            ui.add(
                egui::TextEdit::singleline(&mut f.text)
                    .desired_width(if pathlike { 300.0 } else { 380.0 })
                    .hint_text(&f.description),
            );
            if pathlike && ui.button(crate::catalog::tr("Browse...")).clicked() {
                let dlg = rfd::FileDialog::new();
                let picked = if f.name.contains("dir") || f.name.contains("folder") {
                    dlg.pick_folder()
                } else if f.name.starts_with("out") || f.name.contains("target") {
                    dlg.save_file()
                } else {
                    dlg.pick_file()
                };
                if let Some(p) = picked {
                    f.text = p.display().to_string();
                }
            }
        }
    }
}

/// Arguments that name a file or folder get a Browse button.
pub fn is_path_field(name: &str) -> bool {
    let n = name.to_lowercase();
    n == "path"
        || n.ends_with("_path")
        || n.ends_with("path")
        || n.ends_with("_dir")
        || n == "dir"
        || n.ends_with("_file")
        || n == "file"
        || n == "folder"
        || n == "out"
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool() -> Value {
        json!({ "name": "bill_invoice_add", "description": "Add an invoice", "inputSchema": { "type": "object", "properties": {
            "customer": {"type": "string"},
            "due": {"type": "string", "format": "date"},
            "net": {"type": "integer", "format": "money-cents"},
            "fee_cents": {"type": "integer"},
            "note": {"type": "string", "format": "multiline"}
        }, "required": ["customer"] } })
    }

    fn kind(f: &Form, name: &str) -> Kind {
        f.fields
            .iter()
            .find(|x| x.name == name)
            .map(|x| x.kind.clone())
            .unwrap_or(Kind::Str)
    }

    #[test]
    fn formats_pick_date_money_and_multiline() {
        let f = Form::from_tool(&tool());
        assert_eq!(kind(&f, "due"), Kind::Date);
        assert_eq!(kind(&f, "net"), Kind::Money);
        assert_eq!(kind(&f, "note"), Kind::Text);
        assert_eq!(
            kind(&f, "fee_cents"),
            Kind::Int,
            "a _cents name alone stays a whole number"
        );
    }

    #[test]
    fn date_and_money_are_sent_in_machine_form() {
        let mut f = Form::from_tool(&tool());
        f.set("customer", "Mockinger GmbH");
        f.set("due", "24.12.2026");
        f.set("net", "1.250,50");
        f.set("fee_cents", "300");
        f.set("note", "line one\nline two");
        let a = f.args().unwrap();
        assert_eq!(
            a,
            json!({ "customer": "Mockinger GmbH", "due": "2026-12-24", "net": 125050,
                    "fee_cents": 300, "note": "line one\nline two" })
        );
        f.set("due", "2026-12-24");
        assert_eq!(
            f.args().unwrap()["due"],
            "2026-12-24",
            "ISO is accepted too"
        );
    }

    #[test]
    fn problems_show_while_typing_but_not_for_empty_fields() {
        let mut f = Form::from_tool(&tool());
        assert_eq!(f.first_problem(), None, "an untouched form has no problems");
        f.set("due", "31.02.2026");
        assert!(f.first_problem().unwrap().contains("date expected"));
        f.set("due", "");
        f.set("net", "twelve");
        assert!(f.first_problem().unwrap().contains("amount expected"));
        assert!(f.args().is_err());
    }

    #[test]
    fn views_can_retype_label_and_offer_options() {
        let mut f = Form::from_tool(&tool());
        f.kind("fee_cents", Kind::Money);
        f.set_cents("fee_cents", 1999);
        f.options("customer", vec!["Mockinger GmbH".into(), "Mocky KG".into()]);
        f.options("note", Vec::new());
        f.label("customer", "Kunde");
        f.set("customer", "Mocky KG");
        assert_eq!(f.args().unwrap()["fee_cents"], 1999);
        assert!(matches!(kind(&f, "customer"), Kind::Enum(o) if o.len() == 2));
        assert_eq!(kind(&f, "note"), Kind::Text, "no options: field unchanged");
        let customer = f.fields.iter().find(|x| x.name == "customer").unwrap();
        assert_eq!(customer.caption(), "Kunde *");
    }
}
