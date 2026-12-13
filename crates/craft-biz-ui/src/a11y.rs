//! Stable automation ids: the language-independent handle for UI Automation (Windows),
//! AT-SPI (Linux) and test drivers such as the craftapp-demobench stepper.
//!
//! egui does not publish an id for a widget on its own, so a control that a driver must find
//! gets one explicitly:
//!
//! ```ignore
//! use craft_biz_ui::a11y::AutomationId;
//! widgets::primary(ui, "Refresh fleet").automation_id("devcraft.refresh_fleet");
//! ```
//!
//! Rules: lowercase ASCII, digits and `_`, with `.` between segments, at most 64 bytes, and
//! unique among siblings. An id is a public contract: renaming one breaks drivers, so change
//! it as carefully as a command name. An invalid id is ignored (the control keeps working and
//! stays findable by its text). The call does nothing when AccessKit is off or the widget is
//! invisible, so it is safe in every app.

use egui::Response;

/// Longest id accepted, in bytes.
pub const MAX_ID_LEN: usize = 64;

/// Is `id` a well-formed automation id?
pub fn is_valid(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id.split('.').all(|seg| {
            !seg.is_empty()
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

/// Turn free text (a tool name, an action id) into a valid id: lowercase, anything else `_`.
pub fn sanitize(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dot = true;
    for c in raw.chars() {
        let c = c.to_ascii_lowercase();
        if c == '.' {
            if !prev_dot {
                out.push('.');
            }
            prev_dot = true;
        } else if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
            out.push(c);
            prev_dot = false;
        } else {
            out.push('_');
            prev_dot = false;
        }
    }
    while out.ends_with('.') {
        out.pop();
    }
    out.truncate(MAX_ID_LEN);
    out
}

/// `base`, or `base_2`, `base_3` ... when `used` already holds it. Records the result.
pub fn unique(base: &str, used: &mut Vec<String>) -> String {
    let mut candidate = base.to_string();
    let mut n = 2;
    while used.contains(&candidate) {
        candidate = format!("{base}_{n}");
        n += 1;
    }
    used.push(candidate.clone());
    candidate
}

/// Give a widget's response a stable automation id.
pub trait AutomationId: Sized {
    fn automation_id(self, id: &str) -> Self;
}

impl AutomationId for Response {
    fn automation_id(self, id: &str) -> Self {
        if is_valid(id) {
            self.ctx
                .accesskit_node_builder(self.id, |node| node.set_author_id(id));
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::{self, Item, Menu};
    use crate::widgets;
    use egui_kittest::kittest::{NodeT, Queryable};
    use egui_kittest::Harness;

    #[test]
    fn id_rules() {
        assert!(is_valid("devcraft.refresh_fleet"));
        assert!(is_valid("run.x_add"));
        assert!(!is_valid(""));
        assert!(!is_valid("Upper.case"));
        assert!(!is_valid("a..b"));
        assert!(!is_valid(".a"));
        assert!(!is_valid("has space"));
        assert!(!is_valid(&"a".repeat(MAX_ID_LEN + 1)));
    }

    #[test]
    fn sanitize_makes_valid_ids() {
        for raw in ["shell.Zoom-In", "App Quit!", "a..b", "x.", "", "?n?"] {
            let s = sanitize(raw);
            assert!(s.is_empty() || is_valid(&s), "{raw:?} -> {s:?}");
        }
        assert_eq!(sanitize("shell.Zoom-In"), "shell.zoom_in");
    }

    #[test]
    fn unique_suffixes_collisions() {
        let mut used = Vec::new();
        assert_eq!(unique("run.x", &mut used), "run.x");
        assert_eq!(unique("run.x", &mut used), "run.x_2");
        assert_eq!(unique("run.x", &mut used), "run.x_3");
    }

    fn author_id_of(h: &Harness<'_, ()>, label: &str) -> Option<String> {
        h.get_by_label(label)
            .accesskit_node()
            .author_id()
            .map(str::to_string)
    }

    /// Every node's author ids must differ among its siblings.
    fn assert_unique_sibling_ids(h: &Harness<'_, ()>) {
        fn walk<'t, N: NodeT<'t> + 't>(n: &N) {
            let mut seen: Vec<String> = Vec::new();
            for c in n.children() {
                if let Some(id) = c.accesskit_node().author_id() {
                    assert!(!seen.iter().any(|s| s == id), "duplicate sibling id {id}");
                    seen.push(id.to_string());
                }
                walk(&c);
            }
        }
        walk(&h.root());
    }

    #[test]
    fn button_carries_its_id_in_the_tree() {
        let mut h = Harness::new_ui(|ui| {
            crate::theme::install_fonts(ui.ctx());
            widgets::primary(ui, "Refresh fleet").automation_id("demo.refresh_fleet");
            widgets::danger(ui, "Delete all").automation_id("Bad Id");
        });
        h.run();
        assert_eq!(
            author_id_of(&h, "Refresh fleet").as_deref(),
            Some("demo.refresh_fleet")
        );
        assert_eq!(
            author_id_of(&h, "Delete all"),
            None,
            "invalid id is ignored"
        );
        assert_unique_sibling_ids(&h);
    }

    #[test]
    fn status_bar_buttons_carry_ids() {
        let mut h = Harness::new_ui(|ui| {
            crate::theme::install_fonts(ui.ctx());
            let _ = crate::shell::status_bar(ui, None, 1.0, true, "v0");
        });
        h.run();
        assert_eq!(
            author_id_of(&h, "Light").as_deref(),
            Some("shell.theme_toggle")
        );
        assert_eq!(
            author_id_of(&h, "100%").as_deref(),
            Some("shell.zoom_reset")
        );
        assert_unique_sibling_ids(&h);
    }

    #[test]
    fn menu_bar_titles_and_items_get_ids() {
        let menus = vec![
            Menu::new("File", vec![Item::action("Quit", "shell.Quit")]).id("file"),
            Menu::new(
                "Window",
                vec![Item::view("Home", 0), Item::view("Board", 1)],
            ),
        ];
        let mut h = Harness::new_ui(move |ui| {
            let _ = menu::bar(ui, &menus);
        });
        h.run();
        assert_eq!(author_id_of(&h, "File").as_deref(), Some("file"));
        assert_eq!(author_id_of(&h, "Window").as_deref(), Some("menu.1"));
        h.get_by_label("File").click();
        h.run();
        assert_eq!(
            author_id_of(&h, "Quit").as_deref(),
            Some("action.shell.quit")
        );
        assert_unique_sibling_ids(&h);
    }
}
