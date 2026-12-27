//! `Help > Connect AI Assistants...` modal dialog powered by `craft_biz::mcp_setup`
//! and `craft_mcp_connect::control`.

use crate::theme::{self, semibold, Tone};
use craft_biz::mcp_setup::{
    apply_to_file, discover_clients, manual_snippet, ClientKind, ClientTarget, EntryStatus,
    ServerEntry, SetupOptions,
};
use egui::{Context, RichText, Ui};
use std::path::PathBuf;

/// Non-modal dialog state for connecting AI clients and toggling live GUI control.
pub struct AiConnectDialog {
    entry: ServerEntry,
    targets: Vec<ClientTarget>,
    last_message: Option<(String, bool)>,
}

/// Action requested by the dialog on the current frame.
#[derive(Debug, Default)]
pub struct AiConnectOutcome {
    pub toggle_live_control: Option<bool>,
}

impl AiConnectDialog {
    pub fn open(app_id: &str) -> Self {
        let command = resolve_mcp_exe(app_id);
        let entry = ServerEntry {
            server_name: app_id.to_string(),
            command,
            args: vec!["--mcp".to_string()],
        };
        let targets = discover_clients(&entry);
        Self {
            entry,
            targets,
            last_message: None,
        }
    }

    fn refresh(&mut self) {
        self.targets = discover_clients(&self.entry);
    }

    pub fn show(
        &mut self,
        ctx: &Context,
        open: &mut bool,
        live_enabled: bool,
        live_port: Option<u16>,
        live_error: Option<&str>,
    ) -> AiConnectOutcome {
        let mut outcome = AiConnectOutcome::default();
        let title = crate::catalog::pick("KI-Assistenten verbinden", "Connect AI Assistants");
        egui::Window::new(title)
            .open(open)
            .default_size([620.0, 480.0])
            .min_size([480.0, 360.0])
            .resizable(true)
            .show(ctx, |ui| {
                self.render(ui, live_enabled, live_port, live_error, &mut outcome);
            });
        outcome
    }

    fn render(
        &mut self,
        ui: &mut Ui,
        live_enabled: bool,
        live_port: Option<u16>,
        live_error: Option<&str>,
        outcome: &mut AiConnectOutcome,
    ) {
        let tk = theme::current(ui.ctx());
        ui.label(
            RichText::new(crate::catalog::pick(
                "Live-Steuerung im offenen Fenster",
                "Live Control in Open Window",
            ))
            .family(semibold())
            .size(15.0),
        );
        ui.add_space(4.0);
        let mut checked = live_enabled;
        let label = crate::catalog::pick(
            "KI-Agenten erlauben, sich mit diesem offenen Fenster zu verbinden (Loopback + Token)",
            "Let AI agents connect to this open window (loopback + per-launch token)",
        );
        if ui.checkbox(&mut checked, label).changed() {
            outcome.toggle_live_control = Some(checked);
        }
        if let Some(port) = live_port {
            ui.label(
                RichText::new(format!(
                    "Listening on 127.0.0.1:{port} (token auth enabled)"
                ))
                .monospace()
                .color(theme::tone_colors(Tone::Ok, tk.dark).0),
            );
        } else if let Some(err) = live_error {
            ui.label(RichText::new(err).color(theme::tone_colors(Tone::Danger, tk.dark).0));
        } else {
            ui.label(
                RichText::new(crate::catalog::pick(
                    "Ausgeschaltet. Externe MCP-Clients laufen headless, bis du dies einschaltest.",
                    "Off. External MCP clients run headless until you turn this on.",
                ))
                .color(tk.text_weak),
            );
        }

        ui.add_space(10.0);
        ui.separator();
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(crate::catalog::pick(
                    "Erkannte KI-Clients auf diesem PC",
                    "Detected AI Clients on This PC",
                ))
                .family(semibold())
                .size(15.0),
            );
            if ui
                .button(crate::catalog::pick("Aktualisieren", "Refresh"))
                .clicked()
            {
                self.refresh();
            }
        });
        ui.label(
            RichText::new(format!(
                "MCP binary: {} {}",
                self.entry.command,
                self.entry.args.join(" ")
            ))
            .monospace()
            .size(11.5)
            .color(tk.text_weak),
        );
        ui.add_space(6.0);

        if let Some((msg, is_err)) = &self.last_message {
            let color = if *is_err {
                theme::tone_colors(Tone::Danger, tk.dark).0
            } else {
                theme::tone_colors(Tone::Ok, tk.dark).0
            };
            ui.label(RichText::new(msg).color(color));
            ui.add_space(4.0);
        }

        let mut action_to_run: Option<(usize, bool)> = None;
        egui::ScrollArea::vertical()
            .id_salt("ai_connect_clients")
            .max_height(210.0)
            .show(ui, |ui| {
                if self.targets.is_empty() {
                    ui.label(
                        RichText::new(crate::catalog::pick(
                            "Keine bekannten Client-Konfigurationsordner gefunden. Nutze das JSON unten.",
                            "No known AI client config folders found. Use the manual JSON snippet below.",
                        ))
                        .color(tk.text_weak),
                    );
                } else {
                    egui::Grid::new("ai_connect_grid")
                        .num_columns(3)
                        .spacing([14.0, 6.0])
                        .striped(true)
                        .show(ui, |ui| {
                            for (idx, t) in self.targets.iter().enumerate() {
                                let dup_label = self
                                    .targets
                                    .iter()
                                    .filter(|other| other.label == t.label)
                                    .count()
                                    > 1;
                                let display_label = if dup_label {
                                    let hint = t
                                        .config_path
                                        .parent()
                                        .and_then(|p| p.parent())
                                        .and_then(|p| p.file_name())
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("alt");
                                    format!("{} ({hint})", t.label)
                                } else {
                                    t.label.to_string()
                                };
                                ui.label(RichText::new(display_label).strong())
                                    .on_hover_text(t.config_path.display().to_string());
                                let (st_text, st_tone) = match t.status {
                                    EntryStatus::Connected => ("Connected", Tone::Ok),
                                    EntryStatus::Custom => ("Custom", Tone::Warn),
                                    EntryStatus::NotConfigured => ("Not configured", Tone::Neutral),
                                    EntryStatus::Unparseable => (
                                        if t.client == ClientKind::Codex {
                                            "Invalid TOML"
                                        } else {
                                            "Invalid JSON"
                                        },
                                        Tone::Danger,
                                    ),
                                };
                                ui.label(
                                    RichText::new(st_text)
                                        .color(theme::tone_colors(st_tone, tk.dark).0),
                                );
                                match t.status {
                                    EntryStatus::Connected => {
                                        if ui.button("Disconnect").clicked() {
                                            action_to_run = Some((idx, true));
                                        }
                                    }
                                    EntryStatus::NotConfigured => {
                                        if ui.button("Connect").clicked() {
                                            action_to_run = Some((idx, false));
                                        }
                                    }
                                    EntryStatus::Custom | EntryStatus::Unparseable => {
                                        ui.label(RichText::new("Manual").color(tk.text_weak));
                                    }
                                }
                                ui.end_row();
                            }
                        });
                }
            });

        if let Some((idx, remove)) = action_to_run {
            if let Some(target) = self.targets.get(idx) {
                let opts = SetupOptions {
                    dry_run: false,
                    force: false,
                    remove,
                };
                match apply_to_file(target.client, &target.config_path, &self.entry, &opts) {
                    Ok(res) => {
                        self.last_message = Some((
                            format!("{}: {} (restart client to apply)", res.client, res.detail),
                            false,
                        ));
                    }
                    Err(e) => {
                        self.last_message = Some((e, true));
                    }
                }
                self.refresh();
            }
        }

        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);
        let snippet = manual_snippet(&self.entry);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(crate::catalog::pick(
                    "Manuelle MCP-Konfiguration",
                    "Manual MCP Configuration",
                ))
                .family(semibold()),
            );
            if ui
                .button(crate::catalog::pick("Kopieren", "Copy JSON"))
                .clicked()
            {
                ui.ctx().copy_text(snippet.clone());
                self.last_message = Some(("Copied MCP JSON snippet to clipboard.".into(), false));
            }
        });
        egui::ScrollArea::vertical()
            .id_salt("ai_connect_snippet")
            .max_height(110.0)
            .show(ui, |ui| {
                ui.label(RichText::new(&snippet).monospace().size(11.5));
            });
    }
}

/// Locate `<app>-mcp.exe` beside the current GUI executable, falling back to `<app>-mcp`.
fn resolve_mcp_exe(app_id: &str) -> String {
    let exe_name = if cfg!(windows) {
        format!("{app_id}-mcp.exe")
    } else {
        format!("{app_id}-mcp")
    };
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let sibling: PathBuf = dir.join(&exe_name);
            if sibling.exists() {
                return craft_biz::confine::plain(sibling).display().to_string();
            }
        }
    }
    exe_name
}
