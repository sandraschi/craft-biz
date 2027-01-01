# Changelog

## Unreleased

- craft-biz-ui: `SkinState::apply_to_ctx` pins egui to the light or dark side of the skin. Applied only once, a dark skin turned unreadable on a Windows in light mode (BUG-151).
- `craft-biz::confine`: passes clippy 1.101.0 on Linux and macOS (`needless_bool`), and its test runs when TEMP is an 8.3 short path, as on GitHub's Windows runner. The fence is unchanged: short names are still refused.
- `craft-biz::mcp_setup`: the Codex `config.toml` is read as TOML (new dependency `toml_edit`), no longer searched as text. A server written as `[mcp_servers."x"]`, in an inline table or in dotted keys was missed and got a second definition, after which Codex refused the whole file. Line ends stay, and so do comments outside the entry (one directly above an entry written as a key goes with it). A file that is not valid TOML is left alone.
- `craft-biz::mcp_setup`: on Linux and macOS a changed client file keeps its permissions and owner (a private one became readable by others) and a linked one stays a link; if the linked file cannot be written, setup says so and does not replace the link. Two changes within a second no longer share one backup, which lost the original.
- `craft-biz::mcp_setup`: a file with comments is skipped only when it would change, so removing an entry that is not there succeeds, also in a file setup cannot read. New `left_unchanged` gives all crafts the same message, which says what `--force` overwrites.
- `craft-biz::confine`: `--allow-path` refuses a mapped network drive at once. Before, `mcp setup` registered it, and then every file in it was refused.

## 0.3.13 - 2026-12-31

- craft-biz-ui: `shell::install` no longer sets the saved zoom itself; the first `shell::handle_zoom` after it does. Called before the first frame, it made egui lay that frame out at up to 20000 points (BUG-149). Apps on `Shell` need no change; an app that calls `install` without `handle_zoom` keeps 100%.
- craft-ai-ui pinned at aicraft 02c58fa: the chat, the LLM settings and the VRAM readout no longer open a black console window on Windows for `curl` and `nvidia-smi` (BUG-141).

## 0.3.12 - 2026-12-27

- `craft-biz::mcp` (2026-12-27): modular MCP `2026-07-28`..`2024-11-05` `Server<H>` (100% backwards-compatible with existing `ToolHost` callers) adding `instructions`, `ToolEffect` annotations (`readOnlyHint`/`destructiveHint`/`idempotentHint`/`openWorldHint`), centralized `inputSchema` validation (`--param-check off|warn|strict`, typo hints, quoted-boolean coercion), compact/core tool mode (`find_commands`, `describe_command`, `call_command`), transactional `batch` (preflight validation, `dry_run`, optional host checkpoint rollback, `timings`, `_meta.progressToken` `notifications/progress`), `resources/templates/list`, `resources/subscribe` + revision-driven `notifications/resources/updated` & `list_changed`, `prompts/list` + `prompts/get`, `completion/complete`, bounded line reading, `notifications/cancelled`, opt-in `structuredContent`, and PNG/SEP-1865 rich `ToolOutput`.
- `craft-biz::confine` (2026-12-27): pre-syscall Windows lexical fence (UNC, `\??\`, `\\.\`, drive-relative, ADS `:`, reserved device names, trailing dot/space, 8.3 short names), post-canonicalize re-check, `roots_required`, and `check_no_hidden`.
- `craft-biz::mcp_setup` (2026-12-27): atomic MCP client configurator across 11 AI clients (Antigravity, Claude Desktop including MSIX Store paths, Claude Code, Cursor, OpenCode, Codex TOML, Gemini CLI, Windsurf, VS Code, Copilot CLI, Zed) with `.bak` backup, staleness check, `--dry-run`, `--remove`, and custom-entry preservation.
- New crate `craft-mcp-connect` (2026-12-27): loopback-only MCP Streamable HTTP (`--http`, mandatory constant-time Bearer auth via `--http-token-file` / env / `--http-info-file`, DNS-rebinding `Host`/`Origin` `403`, `Mcp-Session-Id` up to 256 sessions, SSE + JSON, `DELETE /mcp`, `GET` -> `405`, FIFO serialization) and authenticated live GUI control bridge (`ControlServer` per-launch CSPRNG token + `connection.json`, `ControlClient`, and Auto / Bridged / Headless `LiveBridge`).
- `craft-biz-ui` (2026-12-27): `Help > Connect AI Assistants...` non-modal dialog (`ai_connect.rs`) plus opt-in `--control PORT` and persisted `allow_agent_control` live `ControlServer` integration in `Shell` (off by default).
- craft-ai-ui pinned at aicraft 4994b7c: cloud API keys move from plain text in `~/.craft/ai_config.json` to the system's credential store (service `craft-ai`) at the next save in the LLM settings, which also show where each key comes from and can remove one. Saving keeps other apps' fields in that file. Keys are no longer on curl's command line. An app built against an older craft-biz does not look in the store and needs the environment variable or a bump.

## 0.3.11 - 2026-12-24

- craft-host: sign-in for people. `serve_people` starts a host where each person signs in with a password on a device an owner approved; sessions end after 12 hours, and at once when the device is locked or the person disabled. Owners invite with a code that works once and for a day (`host_person_invite`, `host_person_reset`, `host_device_invite`), and manage roles, devices and agents (`host_person_role`, `host_device_list`, `host_device_approve`, `host_device_lock`, `host_agent_create`). Five wrong passwords block that device for 15 minutes. Listens on this PC or a Tailscale address only, since the connection itself is not encrypted. `serve` with tokens works as before.
- craft-host: `HostApp::call_as` gives the craft the caller with the craft's own role, `HostApp::app_roles` names the roles, `HostApp::events_since_as` lets it filter the history by caller. All have defaults, no craft has to change.
- craft-host: `RemoteSink::call` reports a call that was sent but not answered as `SinkError::Unknown`; it used to be `Offline`, as if nothing had happened. An answer that breaks off after `200` is `Unknown` too; it used to count as success without a result. Breaking for code that matches every `SinkError`. dealcraft's CLI returns exit code 1, not 3, for such a call until it handles `Unknown`.
- craft-host: a call that waited for the craft, and an open `/events` poll, check the caller again before they go on. A token rotated or a user disabled meanwhile now gets 401.
- craft-host: `people::recover_owner` makes a code on the host PC that lets an owner back in who lost the device or password, and gives a store with only tokens its first owner. Under people sign-in the last owner who can sign in cannot be disabled, demoted or have their last device locked.
- craft-host: a users file gets new tables and a column when it is opened. Older versions can still read it.

## 0.3.10 - 2026-12-23

- Tax keys for a business that buys or sells across the border: `RC20` (service received from a business abroad, the tax passes to the recipient; U30 lines 057 and 066), `IGL` (goods to a business in another EU country, line 017), `EXP` (export, line 011), `KU` (exempt small business, line 016) and `NSTB` (service to a business abroad, not taxable in Austria and not in the U30). `TaxKey::label()` gives one line per key. Seed chart: 2515, 3515, 4100, 4110, 4120, 7655. Breaking for code that builds `U30Fields` or matches every `TaxKey`: new fields `total_kz` and `owed_tax_kz`, five new keys. Import VAT (lines 061 and 083) has no key yet.
- Bus: `Bus::drain_once(app, already_applied, apply)` handles each waiting event at most once, also after a lost acknowledgement or with two programs draining one inbox. The app records the event id in the same database transaction as its changes (`bus::APPLIED_EVENTS_TABLE`); a repeated event is then only acknowledged. The `DrainReport` counts applied, repeated and rejected events and lists ids that could not be moved out of the inbox.
- Bus: `pending` returns events by the time they were written, then by id, so events from a sender with random ids are no longer handled in random order. `bus::new_event_id()` gives senders that write files themselves a time-ordered id.
- Bus: events carry `version` (`bus::EVENT_VERSION`, now 1; files without the field read as 1). An event in a newer format is moved to `failed/` with a reason instead of being half understood. Breaking for code that builds `bus::Event` by hand: new field `version`.

## 0.3.9 - 2026-12-23

- New `craft_biz_ui::form`: the schema form of the command palette as a module of its own (`Kind`, `Field`, `Form`; `palette` re-exports them). `Form::ui` draws the fields into any `Ui`, so a view can show a tool's form itself. New field kinds from the schema's `format`: `date` (typed DD.MM.YYYY or ISO, sent as ISO), `money-cents` (typed "1.250,50", sent as integer cents) and `multiline`. A problem shows next to its field while typing. `Form::kind`, `Form::options` (pick list of existing keys), `Form::label`, `Form::set_cents`. Money is opt-in by `format`: an integer argument named `..._cents` stays a whole number. Breaking for code that builds `palette::Field` by hand (new field `label`) or matches `palette::Kind` exhaustively (new variants `Date`, `Money`, `Text`).
- New `craft_biz_ui::resource`: declare a record type once (`Resource`: key field, `Column`s, create tool, row `Action`s) and get the list screen: toolbar, the actions of the selected row, row count, Copy CSV, the sortable virtual table filtered by the window's search box (`Resource::show`) and the detail pane (`Resource::detail`). Rows are JSON objects. Column kinds: text, strong, weak, mono, int, cents, date, person, or a cell computed from the row. Actions open the tool's form prefilled from the row, run it, or ask first; `on_open` fires on double-click. Buttons carry automation ids. First user: stockcraft's Inventory view. Plan: `mcp-central-docs/projects/craft-fleet-expansion/CRAFT_BIZ_UI_EXTENSION_PLAN.md`.
- `Frame::queued_calls` and `Frame::queued_forms`: what a view queued in this frame, for tests of views.
- Table: a number followed by a unit ("40 Stk", "12,5 kg") now sorts by the number in a numeric column.
- Chat: `SuiteApp::chat_call_reads_only(tool, args)` lets the arguments decide whether a call needs a confirm (default: the tool's `readOnlyHint`), and `SuiteApp::chat_confirm_note(tool, args)` puts a cost or cannot-undo warning on the confirm card. Both have defaults, no app has to change.
- Chat outside the suite shell: `craft_biz_ui::chat` now also exports `ChatHost`, `ToolSpec`, `ToolJob`, `ToolCall`, `ChatReply`, `ChatOutcome` and `CraftAiConfig`, so an app with its own window (first user: splatcraft) can use the shared dock without a second dependency on aicraft.
- Skins: warning and error text now reaches 4.5:1 on every skin (egui's default orange and red were too pale on the light ones, e.g. "This chat sends app data to ..."). Covered by the skin contrast test.
- LLM settings: provider, endpoint, model and key fields have names for screen readers.
- craft-ai-ui pinned at aicraft fe01390: tools can run off the UI thread (`ChatHost::tool_job`), the prompt's tool catalogue is one line per tool, and cancelling no longer leaves tool calls without a result in the history (OpenAI and Anthropic refused the next message).

## 0.3.8 - 2026-12-20

- Suite navigation rail: `NavEntry::group` captions are now clickable collapse headers. First launch collapses every group except the one that holds the current view; later toggles persist in `ui.json` (`nav_collapsed`, `nav_collapse_ready`). Opening a page expands its group.
- Shell chrome in every suite locale: en, de, fr, es, ja, ko, zh (non-German catalogs `i18n/{fr,es,ja,ko,zh}.tsv` are machine translations, unreviewed). `catalog::set_locale` / `locale` / `LOCALES` / `offered` (CJK only with a CJK font) / `pick`; `set_german` and `german()` keep working. The switch is per UI thread. View > Language and Preferences list every offered locale; `Shell::set_lang(code)`; `--lang` takes any code; `menu_check` covers every offered locale.
- Fix: `Frame::lang_de` and `SuiteApp::set_lang` were true for any non-English language; now only for de, so apps without that locale show English, not German.
- `PrefsChange::lang` carries the picked locale (`lang_en` still set for de/en). The bookend `Spec` stays de/en.

## 0.3.7 - 2026-12-16

- `craft_biz::founding`: company founding knowledge moved here from smbcraft-core so SetupCraft and SMBCraft share one copy (Sandra, 2026-12-16: fold SMBCraft's founding desk into SetupCraft). `Jurisdiction` (AT, UK, US) and `CurrencyCode` with their serde names unchanged, `FounderMode`, legal-form guides with step checklists (`LEGAL_FORMS`, `forms_for`, `find_form`), `estimate_employer_cost` (AT 14x salaries plus Lohnnebenkosten, UK, US), `simulate_convertible_dilution` (Wandeldarlehen / SAFE) and `GRANT_PROGRAMS` / `grants_for`. Orientation only, not legal or tax advice.

## 0.3.6 - 2026-12-16

- Shared chat dock (CRAFT_SKILLS_AND_CHAT_STANDARD): apps opt in with `SuiteApp::chat() -> true` and get Window > Chat (Ctrl+J) and Window > LLM & Chat Settings. `chat::SuiteChatHost` turns the app's MCP tool table into chat tools (`annotations.readOnlyHint` tools run directly, every other tool waits for Allow once / Deny), its smoke tool into the live status, Help > Bundled Skills into skills and `SuiteApp::chat_selection(view)` into the selection; tool calls go through the new `SuiteApp::call_as(tool, args, actor)` with actor `chat:<provider>/<model>`. Dock, prompt, tool loop and settings come from aicraft's craft-ai-ui (`ChatPanel`, `LlmSettingsPanel`) on craft-ai-core's `chat()` (pinned rev 08beb39). Off by default, so apps with their own `chat_panel` do not show two chats. Embedded windows (SMBCraft) never show it.
- Window options: `--open-help TAB` opens the Help Center at a tab, `--chat` opens the chat dock.

## 0.3.5 - 2026-12-15

- Skins in every suite window. View > Interface Theme lists Standard Dark, Standard Light and the eleven skins of `craft_biz_ui::skins` when the app brings no theme entries of its own (`AppMenus::theme` empty). The choice is stored in the window's ui.json (`UiSettings::skin`, absent in old files = Standard), drives egui visuals and `theme::current` tokens, and the status-bar light/dark toggle switches to the skin's own light or dark partner instead of dropping it. New `--skin NAME` switch. New `shell::{apply_look, select_skin, use_standard, theme_items, skin_by_name}`. Embedded windows (SMBCraft) still follow the host.
- Help Center fallback: when `SuiteApp::help_md` returns None, the shell uses a compiled-in HELP.md from `SuiteApp::docs` (`help::embedded_help`), so apps that list their HELP.md under Project Files & Docs get filled Help tabs.

## 0.3.4 - 2026-12-15

- Help Center: own Markdown renderer (`craft_biz_ui::markdown`, on pulldown-cmark 0.13) replaces egui_commonmark. Tables are no longer clipped: columns share the pane width, long words still break, and a table scrolls sideways only when its minimum widths exceed the pane. Bold is real bold, inline code sits on the baseline (own `inline-code` font family), line height 1.45, prose stays within a 680 pt reading width while tables and code blocks use the full pane, links are clickable (web and mailto). No public API change; apps pick it up by moving to this tag.
- Docs (2026-12-14): planned `gvk` rule pack and dossier fields for the Verrechnungskonto watch (Austrian § 8 Abs. 2a KStG), README section "Planned". Design only; no code changed.

## 0.3.3 - 2026-12-14

- Software renderer fallback. Every craft window now picks its graphics adapter itself (new craft_biz_ui::renderer): the best hardware adapter exactly as before, and a software rasterizer (Windows WARP, Mesa llvmpipe) when nothing else exists, instead of a black window or a failed start on GPU-less machines such as VirtualBox VMs with the basic display adapter. The environment variable CRAFT_RENDERER overrides it: uto (default), hardware (never software) or software (prefer the software adapter).

## 0.3.2 - 2026-12-14

- `AppMenus` gets `theme` and `language`. When an app fills them, View > Interface Theme lists those entries (an app's skins) and View > Language lists the app's locales, in place of the old fixed Dark/Light and Deutsch/English pairs. Empty keeps the old pairs.
- `SkinState::menu_items()` and `SkinState::apply_menu_action()` give every craft the full skin list for View > Interface Theme without writing its own.
## 0.3.1 - 2026-12-14

- The status bar no longer carries a Deutsch / English toggle button. The Language entry in the
  menu bar already switches the window language (all seven locales), so the button was a second,
  two-language-only control. No API change; the status bar now starts with the status text.

## 0.3.0 - 2026-12-13

- GmbH capital follows GesRAEG 2023 (2026-12-13): `FULL_SUBSCRIBED_CENTS` is now EUR 10,000
  and `FULL_MIN_PAID_CENTS` EUR 5,000 (were 35,000 / 17,500, the pre-2024 floor). New
  `LEGACY_FULL_SUBSCRIBED_CENTS` (35,000) and `gmbh_reform_date()` (2024-01-01).
  `CapitalMode::Privileged` is only accepted for a GmbH founded before 2024; validation of a
  newer dossier in that mode fails with a message saying the privilege was abolished. The
  sandrasteve demo is now a normal GmbH with the same EUR 10,000 / 5,000. The founding advice
  text says the same. Behaviour change for apps: a saved dossier with a 2024+ founding date
  in privileged mode no longer validates.
- Stable automation ids (`craft_biz_ui::a11y`, 2026-12-13): `response.automation_id("app.thing")`
  sets the AccessKit author id, which UI Automation reports as `AutomationId` (proven on a
  running DevCraft window). The menu bar now carries ids by itself: titles `menu.N` or the
  new `Menu::id("file")`, items `run.<tool>`, `form.<tool>`, `action.<id>`, `view.<n>`,
  unique among siblings. Invalid ids are ignored; the call does nothing with AccessKit off.
  `Menu` gained a public field `id`. Five tests, including the opened menu in the tree.
  The shell's own controls carry ids too: nav items `nav.<view>`, `shell.actions`,
  `shell.signals`, `shell.theme_toggle`, `shell.zoom_reset`.
  Also `shell.commands`, `shell.search`, `shell.skin_cycle`, `shell.skin_daylight`, and the
  standard menus `file`, `edit`, `view`, `window`, `help`. The nav rail items now announce
  their label and selected state to assistive technology (they were unlabelled custom paint).
- Help suite (`craft_biz_ui::help`) follows CRAFT_MENU_BAR_STANDARD 2B.1 to 2B.3 (2026-12-12):
  `HELP.md` sections and documents are rendered as markdown (`egui_commonmark` 0.26, parser
  only) in a 72-character reading column at 16 px, instead of raw monospace text. The Help
  Center has its tabs down the left with full English and German labels, opens at about 75% by
  80% of the main window (at least 760 by 520, never larger than the window), and every Help
  dialog is movable, resizable and has a minimum size. A missing `HELP.md` section says so in
  the warning colour instead of showing filler. The title uses a hyphen, not an em dash.
  New: `help::HELP_SECTIONS` and `help::missing_sections(md)` for the apps' smoke tests.
  Six headless tests, plus `help_screenshots` (ignored; needs a GPU, run with
  `WGPU_BACKEND=vulkan`) for review pictures. Apps get the new Help on their next build; the
  public API is unchanged apart from the two additions.
- `help_screenshots` renders any app's help: set `CRAFT_HELP_MD` to its `HELP.md` and get one
  PNG per Help Center tab (used to review the 2026-12-13 help sweep).

## 0.2.0 - 2026-12-12

First tagged version (`v0.2.0`). Everything below was on `main` untagged until now; 0.1.0 was
never tagged.

- `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE` and `ATTRIBUTION.md` added. `Cargo.toml` has said
  `MIT OR Apache-2.0` since the first commit; the files were missing.
- CI workflow (`.github/workflows/ci.yml`): fmt, clippy with `-D warnings`, tests, on Linux,
  Windows and macOS.
- `egui_gantt` is pinned to an exact rev, so a craft that pins this tag builds the same code
  every time.
- `dejavu` is taken from the workspace dependency table in both crates that use it.
- README: how to depend on a tagged version from another repo.

- `craft_biz_ui::catalog` now runs on `craft-i18n` (storytold/craft-libs, same rev as SMBCraft and StudioCraft), the fleet's one translation engine, instead of its own TSV reader. The API the crafts use (`Catalog::german`, `tr`, `trf`, `problems`, `has`, `set_german`) and the `de.tsv` files are unchanged; `Catalog::german` now takes a `&'static str`. ICU is pinned to 2.3 in the lock, as `CRAFT_I18N_STANDARD.md` describes.
- New crate `craft-fonts`: installs a system UI face, a DejaVu symbol fallback and
  the machine's CJK faces (Japanese, Chinese, Korean, in that order) on an egui
  context, CJK last in every chain so Latin never falls through to one. Ships a
  `cjk_available()` probe so a picker can offer CJK locales only when a face
  exists. `bundled_definitions()` gives the font set every machine can draw, for
  tests. Two apps use it (MagpieCraft, StudioCraft); DevCraft gets the same faces
  through `craft_biz_ui::theme::install_fonts`.
- Removed `craft-i18n-tsv`. It existed for a day: the three fleet Rust apps that
  had been copying the same engine now use `craft-i18n` (storytold/craft-libs),
  which is the same row format with real CLDR plural rules, numbers and dates.
  One implementation, upstream, instead of a local twin.
- German for the shared kit. New `craft_biz_ui::catalog`: English-keyed `de.tsv`
  catalogs in the craft-i18n format, read without new dependencies (`Catalog::tr`,
  `trf` with `{name}` placeholders, `problems` for tests), and one process-wide
  language switch (`set_german`) that the shell and bookend set every frame. The
  command palette, data table, kanban, signals dock, status bar, skin settings and
  the shell's tooltips, dialogs and toasts now show German from
  `crates/craft-biz-ui/i18n/de.tsv`.
- New crate `craft-host`: shared multi-user host for the back-office crafts.
  One process owns the craft's SQLite file; team members call the craft's tools
  over HTTP (`POST /cmd`) with per-user tokens and owner/member/viewer roles.
  Stale versions answer 409 with who changed the record, `GET /events` is a
  long-poll change feed, owners manage users, rotate tokens, back up and export
  the audit trail through `host_*` tools. Binds to localhost by default and
  refuses public and wildcard addresses. `LocalSink` / `RemoteSink` give crafts
  one `CommandSink` for local and `--server` mode; tokens live in Windows
  Credential Manager. AGENTS.md: craft-host is the one crate allowed to open sockets.
- `skins`: `apply_to_ctx` sets egui's `weak_text_color` to the skin's `text_secondary`.
  Before, `ui.weak()` text used egui's faded default, which was grey on cream/white in the
  light skins (found clicking through lenscraft on Archive Paper). Test covers every skin.
- `mcp`: `initialize` negotiates the protocol version. The client's requested
  version is echoed when it is in `SUPPORTED_PROTOCOL_VERSIONS` (2026-07-28,
  2025-11-25, 2025-06-18, 2025-03-26, 2024-11-05), else `PROTOCOL_VERSION`.
  Clients that do not know 2026-07-28 (Claude Code 2.1.x) no longer drop the
  connection after the handshake.
- `craft-biz-ui::NavEntry::view` + `nav_target`: rail, quick row and embedded
  list navigate to the entry's explicit view id instead of its list position,
  so reordering entries can no longer shift pages (Week landed on Graphs).
- `craft-biz-ui::app` View menu: Sidebar / Button bar / None navigation trio
  (`shell.nav_sidebar`, `shell.nav_quick`, `shell.nav_none`) instead of the
  per-page list (rail and quick row already list every page; custom
  `AppMenus::view` still wins when set). Fresh installs default to the
  sidebar only (`Layout.quick` now false); persisted settings are untouched.

- `company`: one dossier for any small Austrian GmbH or FlexKapG (UID, IBAN, SVNR, Firmenbuch shape, capital at or above the statutory floor, any Austrian seat, Wien PLZ 1010-1230). A live dossier is not written until the founder has acknowledged the preparation guide. `sandrasteve_demo` is labelled demo and is not written unless the caller accepts it. Unpaid capital is reported and not posted. No Lohnverrechnung.
- Mitarbeiterkarte on each team member: photo, SVNR, address, hire date, position, current-work text, monthly gross stored. `sandrasteve_demo` has two onboarding cards. A Geschaeftsfuehrer without an ASVG wage is not a team card. A `source: hirecraft` card may be incomplete. Payroll is not calculated.
- `advice`: the Gruendung guide the founder reads before typing a company. GmbH, Gruendungsprivilegierung, FlexKapG. The German UG is named as not an Austrian form.
- `craft-biz-ui::gantt`: `egui_gantt` styled from the suite theme tokens (surface, text, grid, accent, danger), with a contrast test for both modes. Path dependency on `../egui_gantt`.
- Docs: README "Planned: skills and in-app chat" (MCP resources for bundled skills, `<app>_skill_read`, `read_only` tool flag, Window > Chat, Skills help tab), per `CRAFT_SKILLS_AND_CHAT_STANDARD.md`. Not built.
- `craft-biz-ui::bookend`: palette window title uses a hyphen instead of an em dash.

- `craft-biz-ui::bookend`: File, Edit, View, Window, and Help for a window that does not use the suite shell. Help opens the five standard dialogs. Zoom and theme change the window. Canvas items that the window does not have stay disabled.

- `craft-biz-ui::menu`: Craft Menu Bar Standard bar for every suite window. The shell owns the bookends (File: open database, open recent, save, close, quit; Edit: undo / redo, cut / copy / paste / select all, preferences; View: zoom, theme, language, reload; Window: panel toggles, reset layout; Help: the five-item suite) and apps add their own items and middle menus through `SuiteApp::menus` (`AppMenus`). `switch_on_hover`, global shortcuts (`consume_shortcuts`), `parity` (menu items name real tools and real arguments, no duplicate shortcuts) and a real tofu guard (`missing_glyphs` asks the loaded fonts, not just for U+FFFD).
- `craft-biz-ui::help`: Keyboard Shortcuts (generated from the menus, filterable), Project Files & Docs (`Doc::embedded` so installed apps have their docs), Licenses & Notices (`AppInfo::third_party`), About (version, commit, build date), Preferences (theme, language, zoom). Esc closes.
- `Shell`: quick view row, Window toggles persisted in `ui.json` (`Layout`), recent databases (`UiSettings::recent`), `with_opener` so File > Open switches databases, `--smoke` adds `menu_check` (parity + tofu, DE and EN). Edit operations restore the focused text field and its selection after the menu took focus (egui collapses it). New optional `SuiteApp` hooks with defaults: `menus`, `menu_action`, `set_lang`, `undo`/`redo` + labels, `copy_text`, `save`, `close`, `preferences_view`, `info`, `docs`, `extra_shortcuts`; existing apps compile unchanged and get the bookend menus.
- `main_with` takes `open: impl Fn(&Path) -> ... + 'static` (was `FnOnce`) so the window can reopen databases. All ten suite apps that use it compile unchanged.
- Workspace lint `unsafe_code = "forbid"`.

- `kanban`: columns shrink to 180 px (was 220) before the board scrolls, so a 5-column board fits a 1440 px window without hiding the last column.
- New crate `craft-biz-ui`: shared egui kit for the back-office suite. High-contrast light and dark theme (contrast ratios enforced by a test: body text >= 12:1, secondary text and status pills >= 7:1), Segoe UI fonts, Ctrl+mouse-wheel zoom 50-300% with Ctrl+0 reset and saved zoom level, toasts, top bar, nav rail, status bar, screenshot helper.
- `craft-biz-ui::kanban`: board widget with workflow rules (a refused drop shows the reason), swimlanes, WIP limits, collapsible columns, insertion line, right-click Move to, keyboard moves, undo event. No usable egui kanban crate exists; built on egui's own drag and drop.
- `craft-biz-ui::table` (sort, filter, virtual scrolling, pills, amounts, sparklines, CSV), `palette` (Ctrl+K, forms generated from MCP tool schemas), `signals` (bus dock: waiting, applied, rejected with retry, sent), `coverage` (test helper: every MCP tool needs a place in the window).
- `bus`: `history`, `outgoing` and `retry` so a window can show applied, rejected and sent events.
- 46 tests (33 kernel, 13 kit incl. headless drag-and-drop with simulated pointer input).
- `craft-biz-ui::app`: the suite app frame. An app implements `SuiteApp` (views, dispatch, tools, wiring); `Shell` adds theme, fonts, zoom, nav rail, top bar with search, Ctrl+K palette, signals dock with apply and retry, toasts, result window, confirmations for irreversible actions, persisted `ui.json`, `--screenshot`, `--smoke`, `--demo`, `--view`, `--size`, `--lang`. `main_with` is the whole `main` of a suite window.
- Palette: Browse button for path arguments (rfd), booleans can be prefilled, `form_tool`/`form_value` for tests.
- Layout fixes found in screenshots: kanban columns fit the window (220-380 px) and scroll only below that; `kpi_row` wraps tiles evenly (framed tiles never wrapped); cards always stack vertically; page header subtitles wrap; tables hide low-priority columns (`Col::prio`) instead of squeezing every column below its minimum.
- eframe renders with wgpu (no glow), matching the suite apps.

## 0.1.0 - 2026-11-09

- Initial kernel: `money`, `at`, `deadline`, `ekr`, `bus`, `mcp`, `i18n`.
- 26 tests; clippy `-D warnings`, fmt clean.
