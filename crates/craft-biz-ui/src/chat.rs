//! The shared chat dock in every suite window (CRAFT_SKILLS_AND_CHAT_STANDARD
//! section 4: "Window > Chat when the app implements ChatHost").
//!
//! [`SuiteChatHost`] turns any [`SuiteApp`] into a `craft_ai_ui::ChatHost`:
//! the tools are the app's MCP table (a tool with `annotations.readOnlyHint`
//! runs without asking, every other tool waits for Allow once / Deny), the live
//! status is the app's smoke tool, the skills are Help > Bundled Skills, and
//! tool calls go through [`SuiteApp::call_as`] with the actor
//! `chat:<provider>/<model>`. Apps opt in with [`SuiteApp::chat`].

use crate::app::SuiteApp;
use serde_json::Value;

/// For apps that are not a [`SuiteApp`] (own window, own menus): implement
/// [`ChatHost`], keep a [`ChatPanel`] and call its `dock` each frame. No
/// direct dependency on craft-ai-ui needed.
pub use craft_ai_ui::craft_ai_core::chat::{ChatOutcome, ChatReply, ToolCall, ToolSpec};
pub use craft_ai_ui::craft_ai_core::CraftAiConfig;
pub use craft_ai_ui::{ChatEntry, ChatHost, ChatPanel, LlmSettingsPanel, ToolJob};

pub struct SuiteChatHost<'a, A: SuiteApp> {
    pub app: &'a mut A,
    /// The view on screen, for [`SuiteApp::chat_selection`].
    pub view: usize,
}

impl<A: SuiteApp> ChatHost for SuiteChatHost<'_, A> {
    fn app_name(&self) -> String {
        self.app.name().to_string()
    }

    fn app_id(&self) -> String {
        self.app.id().to_string()
    }

    fn skills(&self) -> Vec<(String, String)> {
        self.app
            .help_skills()
            .into_iter()
            .filter_map(|d| {
                let text = d
                    .text
                    .map(str::to_string)
                    .or_else(|| std::fs::read_to_string(&d.path).ok())?;
                Some((d.title, text))
            })
            .collect()
    }

    fn tools(&self) -> Vec<ToolSpec> {
        self.app
            .tools()
            .iter()
            .filter_map(ToolSpec::from_mcp)
            .collect()
    }

    fn status(&mut self) -> Value {
        let tool = self.app.smoke_tool();
        self.app
            .call(tool, &serde_json::json!({}))
            .unwrap_or_else(|e| serde_json::json!({ "status_error": e }))
    }

    fn selection(&mut self) -> Option<Value> {
        self.app.chat_selection(self.view)
    }

    fn call_tool(&mut self, name: &str, args: &Value, actor: &str) -> Result<Value, String> {
        self.app.call_as(name, args, actor)
    }

    fn call_is_read_only(&self, spec: &ToolSpec, args: &Value) -> bool {
        self.app
            .chat_call_reads_only(&spec.name, args)
            .unwrap_or(spec.read_only)
    }

    fn confirm_note(&self, name: &str, args: &Value) -> Option<String> {
        self.app.chat_confirm_note(name, args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Frame, NavEntry, Shell, Wiring};
    use crate::help::Doc;
    use crate::menu::Kind;
    use crate::Tone;
    use craft_biz::bus::Bus;
    use serde_json::json;

    struct Demo {
        bus: Bus,
        chat: bool,
        actors: Vec<String>,
    }

    impl SuiteApp for Demo {
        fn name(&self) -> &'static str {
            "DemoCraft"
        }
        fn id(&self) -> &'static str {
            "democraft"
        }
        fn tone(&self) -> Tone {
            Tone::Accent
        }
        fn version(&self) -> &'static str {
            "0.0.1"
        }
        fn tools(&self) -> Vec<Value> {
            vec![
                json!({"name": "demo_status", "description": "Status",
                       "inputSchema": {"type": "object", "properties": {}},
                       "annotations": {"readOnlyHint": true}}),
                json!({"name": "demo_delete", "description": "Delete a record",
                       "inputSchema": {"type": "object", "properties": {"id": {"type": "string"}}}}),
            ]
        }
        fn call(&mut self, tool: &str, _args: &Value) -> Result<Value, String> {
            match tool {
                "demo_status" => Ok(json!({"records": 3})),
                "demo_delete" => Ok(json!({"deleted": true})),
                other => Err(format!("unknown tool {other}")),
            }
        }
        fn call_as(&mut self, tool: &str, args: &Value, actor: &str) -> Result<Value, String> {
            self.actors.push(actor.to_string());
            self.call(tool, args)
        }
        fn reload(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn nav(&self, _f: &Frame) -> Vec<NavEntry> {
            vec![NavEntry::new("1", "Home")]
        }
        fn view(&mut self, ui: &mut egui::Ui, _view: usize, _f: &mut Frame) {
            ui.label("home");
        }
        fn bus(&self) -> &Bus {
            &self.bus
        }
        fn wiring(&self) -> Wiring {
            (Vec::new(), Vec::new())
        }
        fn smoke_tool(&self) -> &'static str {
            "demo_status"
        }
        fn chat(&self) -> bool {
            self.chat
        }
        fn chat_selection(&mut self, view: usize) -> Option<Value> {
            Some(json!({"view": view}))
        }
        fn chat_call_reads_only(&self, tool: &str, args: &Value) -> Option<bool> {
            (tool == "demo_delete" && args["dry_run"] == true).then_some(true)
        }
        fn chat_confirm_note(&self, tool: &str, _args: &Value) -> Option<String> {
            (tool == "demo_delete").then(|| "Cannot be undone.".to_string())
        }
        fn help_skills(&self) -> Vec<Doc> {
            vec![Doc::embedded(
                "demo-workflow",
                std::path::PathBuf::from("skills/demo/SKILL.md"),
                "Records are deleted only on request.",
            )]
        }
    }

    fn demo(chat: bool) -> Demo {
        Demo {
            bus: Bus::new(std::env::temp_dir().join("craft-biz-ui-chat-test-bus")),
            chat,
            actors: Vec::new(),
        }
    }

    #[test]
    fn suite_app_becomes_a_chat_host() {
        let mut app = demo(true);
        let mut host = SuiteChatHost {
            app: &mut app,
            view: 2,
        };
        let specs = host.tools();
        assert_eq!(specs.len(), 2);
        assert!(specs
            .iter()
            .find(|s| s.name == "demo_status")
            .is_some_and(|s| s.read_only));
        assert!(specs
            .iter()
            .find(|s| s.name == "demo_delete")
            .is_some_and(|s| !s.read_only));
        assert_eq!(host.status(), json!({"records": 3}));
        assert_eq!(host.selection(), Some(json!({"view": 2})));
        assert_eq!(host.skills()[0].0, "demo-workflow");
        host.call_tool("demo_delete", &json!({"id": "x"}), "chat:ollama/m")
            .ok();
        assert_eq!(app.actors, vec!["chat:ollama/m".to_string()]);
    }

    #[test]
    fn suite_app_decides_per_call_and_the_hint_stays_the_default() {
        let mut app = demo(true);
        let host = SuiteChatHost {
            app: &mut app,
            view: 0,
        };
        let specs = host.tools();
        let spec = |n: &str| specs.iter().find(|s| s.name == n).unwrap();
        assert!(host.call_is_read_only(spec("demo_status"), &json!({})));
        assert!(!host.call_is_read_only(spec("demo_delete"), &json!({"id": "x"})));
        assert!(host.call_is_read_only(spec("demo_delete"), &json!({"dry_run": true})));
        assert_eq!(
            host.confirm_note("demo_delete", &json!({})).as_deref(),
            Some("Cannot be undone.")
        );
        assert_eq!(host.confirm_note("demo_status", &json!({})), None);
    }

    fn window_ids(shell: &Shell<Demo>) -> Vec<String> {
        shell
            .menus()
            .iter()
            .filter(|m| m.id.as_deref() == Some("window"))
            .flat_map(|m| m.items.iter())
            .filter_map(|i| match &i.kind {
                Kind::Action(id) => Some(id.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn window_menu_has_chat_only_for_apps_that_opt_in() {
        let on = Shell::new(demo(true), None);
        assert!(window_ids(&on).contains(&"shell.toggle_chat".to_string()));
        let off = Shell::new(demo(false), None);
        assert!(!window_ids(&off).contains(&"shell.toggle_chat".to_string()));
    }

    #[test]
    fn open_dock_renders_in_both_themes_without_error() {
        use crate::app::Args;
        use egui_kittest::Harness;
        for dark in [false, true] {
            let sh = Shell::new(demo(true), None).with_args(&Args {
                chat: true,
                dark: Some(dark),
                lang: Some("en".into()),
                ..Args::default()
            });
            let mut h = Harness::builder()
                .with_size([1280.0, 800.0])
                .build_ui_state(|ui, sh: &mut Shell<Demo>| sh.show(ui), sh);
            h.run_steps(3);
            assert!(h.state().last_error.is_none(), "{:?}", h.state().last_error);
            use egui_kittest::kittest::Queryable;
            assert!(h.query_by_label("Send").is_some(), "the dock is drawn");
        }
    }

    #[test]
    fn opted_in_shell_still_passes_menu_parity() {
        let mut sh = Shell::new(demo(true), None);
        assert!(sh.menu_check().is_ok(), "{:?}", sh.menu_check());
    }

    #[test]
    fn shell_chrome_follows_every_suite_locale() {
        let mut sh = Shell::new(demo(false), None);
        let title = |sh: &mut Shell<Demo>, code: &str| {
            sh.set_lang(code);
            crate::catalog::set_locale(code);
            sh.menus()
                .first()
                .map(|m| m.title.clone())
                .unwrap_or_default()
        };
        assert_eq!(title(&mut sh, "en"), "File");
        assert_eq!(title(&mut sh, "de"), "Datei");
        assert_eq!(title(&mut sh, "fr"), "Fichier");
        assert_eq!(title(&mut sh, "es"), "Archivo");
        for code in ["ja", "ko", "zh"] {
            assert_ne!(title(&mut sh, code), "File", "{code}");
        }
        // fr is not German: apps get set_lang(false), not German text.
        sh.set_lang("fr");
        assert!(!sh.frame().lang_de);
        // The language menu offers every offered locale.
        let labels: Vec<String> = crate::menu::leaves(&sh.menus())
            .iter()
            .map(|i| i.label.clone())
            .collect();
        for code in crate::catalog::offered() {
            let name = crate::catalog::display_name(code);
            assert!(labels.iter().any(|l| l == name), "{code}");
        }
        // Parity and tofu over every offered locale.
        let check = sh.menu_check();
        assert!(check.is_ok(), "{check:?}");
        let check = check.unwrap_or_default();
        for code in crate::catalog::offered() {
            assert!(check.get(code).is_some(), "{code}");
        }
    }
}
