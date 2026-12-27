//! craft-biz-ui: the shared egui kit of the back-office craft suite.
//!
//! - [`theme`]: high-contrast light/dark tokens, fonts, type scale (contrast is tested).
//! - [`shell`]: settings, Ctrl+wheel zoom, toasts, top bar, nav rail, status bar, screenshots.
//! - [`kanban`]: board with workflow rules, swimlanes, WIP limits, drag and drop, keyboard.
//! - [`table`]: sortable, filterable, virtual-scrolling data table.
//! - [`palette`]: Ctrl+K command palette with forms generated from MCP tool schemas.
//! - [`form`]: the schema form itself (date, money, multiline, pick lists), usable in any view.
//! - [`resource`]: declare a record type once (columns, tools) and get toolbar, table and detail pane.
//! - [`signals`]: bus dock (waiting, applied, rejected, sent) with drain and retry.
//! - [`coverage`]: test helper proving every MCP tool has a place in the window.
//! - [`a11y`]: stable automation ids so UI Automation and test drivers find controls without their text.
//! - [`menu`]: Craft Menu Bar Standard bar, shortcuts, smoke parity, tofu guard.
//! - [`bookend`]: the same File / Edit / View / Window / Help bar for a window that does not use the shell.
//! - [`help`]: Help suite dialogs (shortcuts, docs, licenses, about, preferences).
//! - [`gantt`]: the `egui_gantt` chart in the suite colours (feature `gantt`, on by default).
//! - [`skins`]: DJCraft-style skins (11 palettes, card decor, backdrops, Daylight light mode).
//! - [`catalog`]: English-keyed German catalogs (craft-i18n format) and the process-wide language switch.
//! - [`i18n`]: 7-locale Craft UI chrome dictionary (`en/de/fr/es/ja/ko/zh`) + selector widget.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod a11y;
pub mod ai_connect;
pub mod app;
pub mod bookend;
pub mod catalog;
pub mod chat;
pub mod coverage;
pub mod form;
#[cfg(feature = "gantt")]
pub mod gantt;
pub mod help;
pub mod i18n;
pub mod kanban;
pub mod markdown;
pub mod menu;
pub mod palette;
pub mod renderer;
pub mod resource;
pub mod shell;
pub mod signals;
pub mod skins;
pub mod table;
pub mod theme;
pub mod widgets;

pub use eframe;
pub use egui;
pub use theme::Tone;

#[cfg(test)]
mod tests;
