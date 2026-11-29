---
created: 2026-11-29T17:05:00+01:00
agent: opencode
model: muse-spark
status: done
tags: [craft-biz, rust, nav-trio]
pinned_head: 9ad4196
pinned_dirty: 1
---

# View menu is a navigation trio, not a page list

## What's happening right now

The View menu offers exactly three alternatives (Sidebar, Button bar, None)
instead of repeating every page entry that the rail and the quick row already
show. Fresh installs start with the sidebar only.

## Last concrete action

Commit `9ad4196` (`feat(shell): View menu offers Sidebar, Button bar or
None`), 3 files, verified: fmt clean, `clippy -D warnings` clean, workspace
45 + 21 + 1 pass (new `nav_modes_are_mutually_exclusive_and_stick`), devcraft
dependent green (45 + 2 + 14, golden skipped).

## Next step

Fan out on Sandra's word: other suite apps keep the old menu until they opt
into the trio (or the default reaches them on rebuild).

## Blockers

None.

## Open items from earlier handovers

- No `HANDOVER_*.md` files existed in this repo before this one; nothing to
  carry over. Bare `HANDOVER.md`, if one appears, is legacy and read-only.

## Context the next agent needs

- `shell::NavMode::{Sidebar, ButtonBar, None}` with `of`/`apply`; both-on
  legacy settings yield `None` (nothing checked) until the user picks.
- `shell.nav_sidebar` / `nav_quick` / `nav_none` actions set both flags at
  once and persist settings; the old `toggle_nav`/`toggle_quick` Window items
  are untouched for fine control.
- Custom `AppMenus::view` still wins when non-empty; only the default
  generation changed. No public signature changed, only menu content plus
  three additive action ids.
- Fresh-install default is now rail-only (`Layout.quick` false); persisted
  `ui.json` files keep whatever they had.
- Quick-row hover text no longer claims the View menu lists views.
- Kit gates demand a CHANGELOG line: added under `## Unreleased`.
