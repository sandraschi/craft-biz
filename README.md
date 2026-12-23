# craft-biz

![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)
![Rust 1.90+](https://img.shields.io/badge/rust-1.90%2B-orange?logo=rust)
![MCP stdio](https://img.shields.io/badge/MCP-stdio-purple)
![ArtCraft harness](https://img.shields.io/badge/ArtCraft-harness-green)

Shared kernel for the fleet's back-office craft apps (buchcraft, taskcraft,
teamcraft, assetcraft, contractcraft, deskcraft, gaincraft, formcraft,
wikicraft). Two library crates, no binary, no ports: `craft-biz` (the kernel
below) and `craft-biz-ui` (the shared egui window every suite app runs in).

Plan and rationale: `mcp-central-docs/projects/craft-fleet-expansion/BACKOFFICE_CRAFT_SUITE.md`.

| Module | What it gives the apps |
|---|---|
| `money` | `Money` as i64 cents, ONORM A 1080 format/parse ("1.250,50"), commercial rounding, net/gross/tax split, exact allocation |
| `at` | Austrian UID (ATU) check-digit validation, IBAN mod-97, DD.MM.YYYY dates |
| `company` | Dossier for a small Austrian GmbH or FlexKapG, plus the Gruendung guide |
| `deadline` | Kuendigungsfrist math: last notice date, earliest termination by month/quarter/year end, auto-renewing terms |
| `ekr` | EKR seed chart (editable starting point), tax keys U20/U10/U13/V20/V10/V13/IGE20 with U30 Kennzahlen |
| `bus` | File outbox/inbox/ack event bus between apps, atomic writes, path-traversal fence, junk quarantine |
| `mcp` | The single MCP 2026-07-28 stdio loop (`ToolHost` trait), pure `handle_line` for tests |
| `i18n` | `Locale` En/De, date and money formatting |

`craft-biz-ui` (egui 0.37, wgpu):

| Module | What it gives the apps |
|---|---|
| `app` | `Shell` + `SuiteApp`: the whole window frame (nav rail, quick view row, top bar, status bar, palette, signals dock, confirmations, `ui.json`, `--smoke`, `--screenshot`); `main_with` is an app's entire `main` |
| `menu` | Craft Menu Bar Standard bar: File / Edit / View / app menus / Window / Help, switch-on-hover, shortcuts, smoke parity, tofu guard against the loaded fonts |
| `help` | Help suite dialogs: keyboard shortcuts, project docs, licenses, about, preferences |
| `catalog` | Interface text in en, de, fr, es, ja, ko, zh (craft-i18n TSV catalogs, English as key; fr/es/ja/ko/zh machine translations, unreviewed). `set_locale` per UI thread, `offered()` hides CJK without a CJK font |
| `theme`, `shell`, `widgets` | High-contrast light/dark tokens (contrast tested), Ctrl+wheel zoom, toasts, pills, meters, cards |
| `gantt` | The standalone [`egui_gantt`](https://github.com/sandraschi/egui_gantt) chart in the suite colours (`gantt::style(dark)` / `gantt::current(ctx)`), contrast tested. Needs `../egui_gantt` checked out next to this repo |
| `kanban`, `table`, `palette`, `signals`, `coverage` | Board with rules and drag and drop, virtual table, Ctrl+K forms from MCP schemas, bus dock, "every tool has a place" test helper |
| `form`, `resource` | Schema form usable in any view (date, money in cents, multiline, pick lists), and `Resource`: declare a record type once (columns, tools) and get toolbar, sortable table, CSV and detail pane (added 2026-12-22, not in a tag yet) |

Secrets are not here: apps depend on `craft-secrets` from the splatcraft repo
(env var first, then Windows Credential Manager).

## Use from an app

```toml
[dependencies]
craft-biz = { path = "../craft-biz/crates/craft-biz" }
```

```rust
use craft_biz::{Money, ekr::TaxKey};
let net = Money::parse_de("1.000,00")?;
let tax = Money::tax_from_net(net, TaxKey::V20.rate_pct())?; // 200,00
```

## craft-host: sharing a craft with a team

`crates/craft-host` lets a small team on several machines work on one craft
database at the same time. One host process owns the SQLite file and is its
only writer; everyone else calls the craft's own tools over HTTP. First user:
dealcraft. taskcraft's Tier 10 is meant to plug into the same crate.
Design: `mcp-central-docs/projects/craft-fleet-expansion/specs/2026-12-03-dealcraft-and-craft-host-design.md`.

**Two ways to sign in**

- `serve`: every user has a token (dealcraft).
- `serve_people`: people sign in with a password on an approved device, agents have
  tokens. The craft names its roles in `HostApp::app_roles` and gets the caller's
  role in `HostApp::call_as`. The host listens on this PC or a Tailscale address
  only. No craft uses this yet; SMBCraft is the first planned one (plan:
  `mcp-central-docs/projects/smbcraft/2026-12-23-sign-in-and-server-plan.md`).
  A first owner joins with the code from `people::bootstrap_person`; an owner who
  lost device or password gets back in with `people::recover_owner`, on the host PC
  only. Limit: 100.64/10 is taken for Tailscale. Some internet providers use the
  same range, so do not bind to an address that is not this PC's Tailscale one.

**Adopting it in a craft**

1. Implement `craft_host::HostApp` (name, version, tools, `is_read_only`,
   `call(actor, tool, args)`, `events_since`, `backup_to`). It is the MCP
   `ToolHost` shape plus the actor, the change feed and backups.
2. Report a stale record version with `craft_host::conflict(current, changed_by)`.
3. Add `<craft> serve --port P --bind ADDR` (calls `craft_host::serve`, prints
   the owner token once via `bootstrap_owner`) and `serve --smoke`
   (`craft_host::smoke`).
4. Give the app, CLI and MCP a `--server <url>` that swaps `LocalSink` for
   `RemoteSink`; screens are written once against `CommandSink`.
5. Register the port in `mcp-central-docs/operations/WEBAPP_PORTS.md` before
   the first commit that uses it.

**Endpoints**: `GET /health` (no token), `GET /tools`, `POST /cmd`
(`{"tool", "args"}`, same shapes as MCP `tools/call`), `GET /events?since=&wait=`
(long-poll, at most 30 s). Answers: 200, 401 token missing or unknown,
403 role, 404 unknown tool, 409 conflict with `current` and `changed_by`,
413 body over 4 MiB, 422 tool error, 500 tool panicked (the host recovers).

**Rules it enforces**

- Binds to localhost by default. LAN (10/8, 172.16/12, 192.168/16) and
  Tailscale (100.64/10, fd7a:115c:a1e0::/48) only on explicit request;
  `0.0.0.0`, `::` and public addresses are refused. No TLS here: use Tailscale.
- Roles: owner, member, viewer. Viewers call read-only tools only; only owners
  call the `host_*` tools (users, roles, token rotation, backup, audit export).
- Tokens (`ch_` + 64 hex) are shown once at creation and stored on the host as
  SHA-256 only. Clients keep them in Windows Credential Manager
  (`craft_host::tokens`). Never logged, never in a URL.
- The craft records the real actor (`user:<name>` or `agent:<name>`).
- A call that was sent but not answered is `SinkError::Unknown`: read the state,
  do not send it again unasked.
- A client that loses the host gets `SinkError::Offline`; the craft UI goes
  read-only. There is no offline edit queue.

## Status

v0.1.0, 51 tests (33 kernel, 18 UI incl. headless drag and drop and menu parity), clippy `-D warnings` clean with unwrap/expect/panic denied and `unsafe_code` forbidden.
Real logic throughout; nothing here is a demo or stub. The EKR seed chart is
data to be checked against your Steuerberater's chart, not an authority.

craft-host (added 2026-12-03): 77 tests (12 unit, 19 token server,
18 sign-in rules, 19 sign-in over HTTP, 8 client, 1 smoke) plus 1 ignored test against the real Windows Credential Manager.
Used by dealcraft (tokens). Sign-in for people is not used by a craft yet.

## Planned: skills and in-app chat (2026-11-14, not built)

Spec: `mcp-central-docs/standards/rust-artcraft/CRAFT_SKILLS_AND_CHAT_STANDARD.md`.

- `mcp`: `ToolHost::skills()` (default empty). When an app bundles skills, the loop also advertises `resources`, answers `resources/list` / `resources/read` with `skill://<name>/SKILL.md`, and adds the tool `<app>_skill_read`. Tool tables gain a `read_only` flag (missing = not read-only), which the chat uses to decide what needs confirmation.
- `craft-biz-ui`: Window > Chat (`Ctrl+J`) through `craft-ai-ui::ChatPanel` when the app implements `ChatHost`, and a Skills tab in Help > Project Files & Docs.
- New path dependencies: `craft-skills` and `craft-ai-ui` from the craft-ai repo.
- Pilot app: taskcraft.

## Planned: `gvk` rule pack for shareholder current accounts (2026-12-14, not built)

Design: `mcp-central-docs/projects/craft-fleet-expansion/specs/2026-12-14-gesellschafter-verrechnungskonto-design.md`.

- `gvk`: pure rule pack for Austrian § 8 Abs. 2a KStG (from fiscal years ending in 2027, a GmbH's receivable against a natural-person shareholder or nahestehende Person above EUR 50,000 at the Bilanzstichtag counts as distributed; 27.5 % KESt). `GvkRule` holds every parameter with its source and date (threshold, rate, Zufluss cap of five months, one-week KESt deadline, and the defaults for the open legal questions: accrued interest included, no netting, one threshold per shareholder group). `assess()`, `kest_due()`, `warning_dates()` (T-90/T-30/T-7), `first_stichtag()`. No I/O, no clock reads, cents and basis points only.
- `company`: additive dossier fields `Person.natural_person`, `Person.holding` (direct / indirect via, percent) and `Person.related_to` (relations confirmed by a named person before they affect any figure); `Company::fiscal_year_end()`.
- `JurisdictionProfile::shareholder_account_rule()` (see setupcraft `docs/JURISDICTION_PLAN.md`): AT returns the rule, every other country `None`.
- Users: buchcraft (status, forecast, worksheet, loan register), setupcraft (wizard fields), smbcraft (cockpit, FlowCraft workflow).

## Gates

```powershell
just check; just test; just fmt-check
```

## Depend on a tagged version

From another repo, pin the tag instead of a `../craft-biz` path, so the repo builds from a
fresh clone:

```toml
craft-biz    = { git = "https://github.com/sandraschi/craft-biz", tag = "v0.3.0" }
craft-biz-ui = { git = "https://github.com/sandraschi/craft-biz", tag = "v0.3.0" }
```

To try a local craft-biz change in an app before it is tagged, keep the pinned lines in the app
and add a temporary patch in the app's own `.cargo/config.toml` (untracked). Paths there are
relative to the folder that contains `.cargo`, so with the two repos side by side:

```toml
[patch."https://github.com/sandraschi/craft-biz"]
craft-biz    = { path = "../craft-biz/crates/craft-biz" }
craft-biz-ui = { path = "../craft-biz/crates/craft-biz-ui" }
```

Checked on 2026-12-12 with a scratch crate. Two things to know:

- While the patch is active Cargo rewrites the app's `Cargo.lock` to the local path. Do not
  commit a lock file produced that way; remove the patch and let Cargo lock the tag again.
- List only the crates the app uses. A patched crate that is not in the app's graph gives a
  "patch was not used" warning, which is why one shared patch file for all repos is a bad idea.

Verified at v0.2.0 (2026-12-12): `cargo test --workspace` 119 passed, 3 ignored; clippy
`-D warnings` clean; `cargo fmt --check` clean. The test counts in the Status section above are
from earlier dates.

## Licence

Dual-licensed under `MIT OR Apache-2.0`. See [LICENSE-MIT](./LICENSE-MIT),
[LICENSE-APACHE](./LICENSE-APACHE), [NOTICE](./NOTICE) and [ATTRIBUTION.md](./ATTRIBUTION.md).
