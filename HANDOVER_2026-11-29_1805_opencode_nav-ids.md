---
created: 2026-11-29T18:05:00+01:00
agent: opencode
model: muse-spark
status: done
tags: [craft-biz, rust, nav-ids]
pinned_head: d01d2f9
pinned_dirty: 1
---

# Rail navigates by explicit view id, not list position

## What's happening right now

Rail, quick row, and embedded list jump to each entry's explicit view id.
Reordering entries can no longer shift pages; devcraft's Week button opens
Week instead of Graphs.

## Last concrete action

Commit `d01d2f9` (`fix(nav): explicit view ids per rail entry, Week lands
on Week`), 2 files, verified: fmt clean, clippy `-D warnings` clean,
workspace 45 + 23 + 1 pass (new `explicit_nav_ids_win_over_list_position`
plus the earlier nav-mode test).

## Next step

Nothing open in this repo from this thread. Consumer apps opt in by setting
`.view(...)` on their entries; devcraft already did.

## Blockers

None.

## Open items from earlier handovers

- `HANDOVER_2026-11-29_1705_opencode_nav-trio.md`: the View menu trio this
  fix builds on. Untouched.

## Context the next agent needs

- New `NavEntry::view(id)` builder plus `nav_target(entry, position)` helper;
  `None` (the default) preserves the old position behavior, so no other app
  changes behavior until it opts in.
- CHANGELOG has the entry (gate requirement). Cargo.lock untouched (no new
  dependencies).
