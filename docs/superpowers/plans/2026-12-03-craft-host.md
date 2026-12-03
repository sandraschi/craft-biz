# craft-host Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A new `craft-host` crate in craft-biz that lets several people on several machines share one craft database: one host process owns the SQLite file, clients send the craft's own tool calls over HTTP with per-user tokens and roles.

**Architecture:** A craft implements `HostApp` (tools, read-only flags, `call(actor, tool, args)`, `events_since`, `backup_to`), the same shape its MCP `ToolHost` already has. `craft_host::serve` runs an axum server on a tokio runtime and calls the app under a mutex inside `spawn_blocking`, so crafts stay synchronous. Users and tokens live in a separate SQLite file next to the craft DB, so craft schemas are untouched. Clients use the `CommandSink` trait: `LocalSink` (direct, default) or `RemoteSink` (ureq, blocking).

**Tech Stack:** Rust 2021, axum 0.8, tokio 1 (rt-multi-thread, net, sync, time), ureq 3, rusqlite 0.43 bundled, sha2 0.11, getrandom 0.4, hex 0.4, keyring 4, serde/serde_json, thiserror 2. Versions checked on crates.io 2026-12-03.

**Spec:** `D:\Dev\repos\mcp-central-docs\projects\craft-fleet-expansion\specs\2026-12-03-dealcraft-and-craft-host-design.md` (section 2, "craft-host"). This plan is Tier 0 of that spec; dealcraft and SMBCraft get their own plans.

## Global Constraints

- `unsafe_code = "forbid"`; clippy denies `unwrap_used`, `expect_used`, `panic`, `todo`, `unimplemented` (workspace lints, tests excepted as elsewhere in craft-biz).
- LF line endings only; no em dash character anywhere (code, docs, commit messages).
- Single trunk `main`; no feature branches left behind.
- Binds to localhost by default; any non-loopback bind must be private (RFC 1918, 100.64.0.0/10 CGNAT/Tailscale, IPv6 ULA fc00::/7). Unspecified (0.0.0.0, ::) and public addresses are refused. No TLS in craft-host; TLS is Tailscale's job.
- Tokens: 32 random bytes, hex, prefixed `ch_` (67 chars). Stored on the host only as SHA-256 hex. Raw token shown once at creation, never logged, never in a URL.
- Roles: `owner`, `member`, `viewer`. Viewer may call read-only tools only. Only owners may call `host_*` tools.
- Stale record version is refused with HTTP 409 and the current state plus who changed it. No last-writer-wins.
- Request bodies over 4 MiB refused (413), matching `craft_biz::mcp::MAX_LINE_BYTES`.
- Long-poll wait capped at 30 s.
- Commit trailer on every commit:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and `Claude-Session: https://claude.ai/code/session_018dTunmXmCi9gS213famAfU`.
- README, CHANGELOG updated in the same commit as the feature they describe.

## Review Focus

1. Host killed or restarted while a client long-polls: client must return `SinkError::Offline` within wait + 5 s, never hang. Test in Task 6.
2. Two clients write the same record with the same version: exactly one succeeds, the other gets 409 with `changed_by` of the winner. Test in Task 4.
3. A craft tool that panics: request gets 500, the mutex is recovered (not poisoned for good), the next request works. Test in Task 4.
4. Raw token never appears in the users DB file, in server logs, or in an error body. Tests in Tasks 3 and 4.
5. `--bind 0.0.0.0` or a public IP: refused before the socket opens, with a message naming the allowed ranges. Test in Task 2.

---

## File Structure

```
crates/craft-host/
  Cargo.toml
  src/lib.rs        re-exports, HostError
  src/app.rs        HostApp trait, Conflict + conflict()/parse_conflict()
  src/net.rs        check_bind()
  src/users.rs      UserStore, Role, User (SQLite)
  src/server.rs     serve(), ServerHandle, routes, host_* tools
  src/client.rs     CommandSink, LocalSink, RemoteSink, SinkError
  src/tokens.rs     save_token/load_token/delete_token (keyring)
  src/smoke.rs      smoke()
  tests/support/mod.rs   NotesApp: in-memory toy HostApp
  tests/server.rs
  tests/client.rs
```

---

### Task 1: Crate, `HostApp` trait, conflict convention, toy app

**Files:**
- Modify: `Cargo.toml` (workspace members + deps)
- Create: `crates/craft-host/Cargo.toml`, `src/lib.rs`, `src/app.rs`, `tests/support/mod.rs`

**Interfaces:**
- Produces:
  ```rust
  pub trait HostApp: Send + 'static {
      fn name(&self) -> &str;
      fn version(&self) -> &str;
      fn tools(&self) -> Vec<serde_json::Value>;          // same descriptors as craft_biz::mcp::ToolHost::tools
      fn is_read_only(&self, tool: &str) -> bool;
      fn call(&mut self, actor: &str, tool: &str, args: &Value) -> Result<Value, String>;
      fn events_since(&mut self, since: i64, limit: usize) -> Result<Vec<Value>, String>; // each has i64 "id", ascending
      fn backup_to(&mut self, dest: &std::path::Path) -> Result<(), String>;
  }
  pub struct Conflict { pub current: Value, pub changed_by: String }
  pub fn conflict(current: Value, changed_by: &str) -> String;   // JSON {"conflict":{"current":..,"changed_by":..}}
  pub fn parse_conflict(err: &str) -> Option<Conflict>;
  pub enum HostError { Bind(String), Io(String), Db(String), Auth, Forbidden, Invalid(String) }  // thiserror
  ```
  Toy `NotesApp` (tests only): tools `notes_list` (read-only), `notes_put {id, text, version?}` (version 0 creates; mismatch returns `conflict(current_note, last_actor)`), `notes_boom` (panics); events vec with ids from 1.

- [ ] **Step 1:** Add `crates/craft-host` to workspace members; add workspace deps `axum = "0.8"`, `tokio = { version = "1", features = ["rt-multi-thread","net","sync","time"] }`, `ureq = { version = "3", features = ["json"] }`, `rusqlite = { version = "0.43", features = ["bundled"] }`, `sha2 = "0.11"`, `getrandom = "0.4"`, `hex = "0.4"`, `keyring = "4"`. Crate `[lints] workspace = true`.
- [ ] **Step 2: Failing test** `app::tests::conflict_roundtrips`: `parse_conflict(&conflict(json!({"id":1,"version":3}), "user:joe")) == Some(Conflict{ current: json!({"id":1,"version":3}), changed_by: "user:joe".into() })`; `parse_conflict("plain error") == None`; `parse_conflict("{\"x\":1}") == None`.
- [ ] **Step 3:** Run `cargo test -p craft-host conflict_roundtrips` in `D:\Dev\repos\craft-biz`. Expected: FAIL (not defined).
- [ ] **Step 4:** Implement trait, `Conflict`, `conflict`, `parse_conflict`, `HostError`, and `tests/support/mod.rs` NotesApp.
- [ ] **Step 5:** Run test. Expected: PASS. `cargo clippy -p craft-host --all-targets -- -D warnings` clean.
- [ ] **Step 6:** Commit `feat(craft-host): crate, HostApp trait and conflict convention`.

### Task 2: Bind policy

**Files:** Create `src/net.rs`

**Interfaces:**
- Produces: `pub fn check_bind(addr: std::net::SocketAddr) -> Result<(), HostError>`

- [ ] **Step 1: Failing test** `net::tests::bind_policy`: Ok for `127.0.0.1:1`, `[::1]:1`, `192.168.1.5:1`, `10.0.0.2:1`, `172.16.4.4:1`, `100.101.102.103:1`, `[fd7a:115c:a1e0::1]:1`; Err(`HostError::Bind`) for `0.0.0.0:1`, `[::]:1`, `8.8.8.8:1`, `172.32.0.1:1`, `100.128.0.1:1`, `[2001:db8::1]:1`. The Err message contains `"localhost, LAN (10/8, 172.16/12, 192.168/16) or Tailscale (100.64/10, fd7a:115c:a1e0::/48)"`.
- [ ] **Step 2:** Run, expect FAIL.
- [ ] **Step 3:** Implement with std `IpAddr` methods plus explicit range checks for 100.64.0.0/10 and fc00::/7.
- [ ] **Step 4:** Run, expect PASS.
- [ ] **Step 5:** Commit `feat(craft-host): refuse public and wildcard binds`.

### Task 3: Users, roles, tokens

**Files:** Create `src/users.rs`

**Interfaces:**
- Produces:
  ```rust
  pub enum Role { Owner, Member, Viewer }                 // serde lowercase, FromStr
  pub struct User { pub id: i64, pub name: String, pub role: Role, pub disabled: bool, pub is_agent: bool }
  pub struct UserStore { /* rusqlite Connection */ }
  impl UserStore {
      pub fn open(path: &Path) -> Result<Self, HostError>;          // creates table users(id, name UNIQUE, role, token_sha256 UNIQUE, disabled, is_agent, created_at)
      pub fn is_empty(&self) -> Result<bool, HostError>;
      pub fn create(&mut self, name: &str, role: Role, is_agent: bool) -> Result<(User, String), HostError>; // returns raw token
      pub fn authenticate(&self, raw_token: &str) -> Result<Option<User>, HostError>;                    // disabled -> None
      pub fn rotate(&mut self, name: &str) -> Result<String, HostError>;
      pub fn set_disabled(&mut self, name: &str, disabled: bool) -> Result<(), HostError>;
      pub fn set_role(&mut self, name: &str, role: Role) -> Result<(), HostError>;
      pub fn list(&self) -> Result<Vec<User>, HostError>;
  }
  ```
  Actor string for the craft: `user:<name>` or `agent:<name>`.

- [ ] **Step 1: Failing tests** in `users::tests`:
  - `create_and_authenticate`: token starts with `ch_`, len 67; `authenticate(&tok)` returns the user; `authenticate("ch_" + 64 zeros)` returns None.
  - `raw_token_not_on_disk`: after `create`, the DB file bytes do not contain the raw token's 64 hex chars.
  - `rotate_invalidates_old`: old token -> None, new token -> user.
  - `disabled_cannot_authenticate`.
  - `last_owner_protected`: with one owner, `set_disabled(owner,true)` and `set_role(owner, Member)` return `HostError::Invalid` containing `"last owner"`.
  - `names_validated`: `create("", ..)` and `create("a b", ..)` are `Invalid`; allowed `[a-z0-9._-]{1,32}`.
- [ ] **Step 2:** Run, expect FAIL.
- [ ] **Step 3:** Implement. Random bytes from `getrandom::fill`; compare by looking up `token_sha256`.
- [ ] **Step 4:** Run, expect PASS.
- [ ] **Step 5:** Commit `feat(craft-host): users, roles and hashed tokens`.

### Task 4: Server: health, commands, auth, roles, conflicts

**Files:** Create `src/server.rs`; Test `tests/server.rs`

**Interfaces:**
- Consumes: `HostApp`, `check_bind`, `UserStore`, `parse_conflict`.
- Produces:
  ```rust
  pub struct HostConfig { pub bind: SocketAddr, pub users_db: PathBuf, pub data_dir: PathBuf } // data_dir holds backups and audit exports
  pub struct ServerHandle { pub local_addr: SocketAddr, /* shutdown sender + thread */ }
  impl ServerHandle { pub fn shutdown(self) -> Result<(), HostError>; }
  pub fn serve<A: HostApp>(app: A, cfg: HostConfig) -> Result<ServerHandle, HostError>; // returns once listening; runtime on its own thread
  pub fn bootstrap_owner(users_db: &Path, name: &str) -> Result<Option<String>, HostError>; // raw token if store was empty, else None
  ```
  HTTP:
  - `GET /health` (no auth) -> 200 `{"app","version","ok":true}`.
  - `GET /tools` (any role) -> 200 `{"tools":[...]}` including `host_*` descriptors.
  - `POST /cmd` body `{"tool": str, "args": object}`, header `Authorization: Bearer <token>`.
    200 `{"ok":true,"result":...}`; tool error 422 `{"ok":false,"error":str}`; conflict 409 `{"ok":false,"conflict":{"current":..,"changed_by":..}}`; 401 missing/unknown token; 403 viewer on non-read-only or non-owner on `host_*`; 404 unknown tool; 413 body > 4 MiB; 500 tool panic `{"ok":false,"error":"internal error"}`.
  - Dotted tool names accepted (`notes.put` -> `notes_put`) via `craft_biz::mcp::normalize_tool_name`.
  - Mutex poisoning recovered with `PoisonError::into_inner`.

- [ ] **Step 1: Failing tests** in `tests/server.rs` (start with `bind 127.0.0.1:0`, temp dirs, ureq client):
  - `health_needs_no_token`.
  - `cmd_requires_token`: no header -> 401; wrong token -> 401; body never contains the token sent.
  - `viewer_read_only`: viewer `notes_list` -> 200, `notes_put` -> 403.
  - `member_cannot_admin`: member `host_user_list` -> 403; owner -> 200.
  - `actor_is_user`: member `alice` puts a note; `notes_list` shows `last_actor == "user:alice"`.
  - `stale_version_conflicts`: alice and bob both read version 1; alice put version 1 -> 200; bob put version 1 -> 409 with `changed_by == "user:alice"` and `current.version == 2`.
  - `panic_is_500_and_recovers`: `notes_boom` -> 500; next `notes_list` -> 200.
  - `oversized_body_413`: 4 MiB + 1 byte body -> 413.
  - `unknown_tool_404`; `dotted_name_accepted`.
- [ ] **Step 2:** Run `cargo test -p craft-host --test server`. Expect FAIL.
- [ ] **Step 3:** Implement routes with axum `State<Arc<Shared>>`, `DefaultBodyLimit::max(4 * 1024 * 1024)`, `tokio::task::spawn_blocking` around the locked app call. Log one stderr line per request: method, path, user name, status, ms. Never the token.
- [ ] **Step 4:** Run, expect PASS; clippy clean.
- [ ] **Step 5:** Commit `feat(craft-host): HTTP command endpoint with roles and conflicts`.

### Task 5: Change feed, admin tools, backup, audit export

**Files:** Modify `src/server.rs`; Test `tests/server.rs`

**Interfaces:**
- Produces:
  - `GET /events?since=<i64>&wait=<secs 0..=30>` (any role) -> 200 `{"events":[...],"last_id":i64}`. If none newer than `since`, waits until a successful non-read-only call or `wait` elapses, then answers (possibly empty). `limit` fixed at 500.
  - `host_*` tools (owner only, through `/cmd`):
    - `host_status` -> `{"app","version","users":n,"bind":str,"uptime_s":n}`
    - `host_user_create {name, role, agent?: bool}` -> `{"user":{...},"token":"ch_..."}` (only place a token is returned)
    - `host_user_list` -> `{"users":[...]}` (no tokens)
    - `host_user_role {name, role}`, `host_user_disable {name, disabled}`, `host_token_rotate {name}` -> new token
    - `host_backup` -> `{"path"}`: calls `app.backup_to(data_dir/backups/<app>-<YYYYMMDD-HHMMSS>.db)`
    - `host_audit_export {since?: i64}` -> `{"path","count"}`: JSON lines of all events since `since` to `data_dir/audit/<app>-<timestamp>.jsonl`
  - `is_read_only` for host tools: `host_status`, `host_user_list` true.

- [ ] **Step 1: Failing tests**:
  - `events_since_returns_newer`: two puts, `GET /events?since=0&wait=0` -> 2 events, `last_id == 2`.
  - `long_poll_wakes_on_write`: client A long-polls `since=last&wait=10` on a thread; after 300 ms client B puts; A returns within 2 s with 1 event.
  - `long_poll_times_out_empty`: `wait=1` with no writes returns `events == []` in 1-2 s.
  - `wait_capped_at_30`: `wait=999` is treated as 30 (assert via a debug field `"wait_s":30` in the response).
  - `admin_flow`: owner creates `bob` member -> token works; rotate -> old 401, new 200; disable -> 401.
  - `backup_writes_file`: `host_backup` path exists under `data_dir/backups`.
  - `audit_export_jsonl`: line count equals event count.
- [ ] **Step 2:** Run, expect FAIL.
- [ ] **Step 3:** Implement with a `tokio::sync::Notify` signalled after successful non-read-only calls.
- [ ] **Step 4:** Run, expect PASS.
- [ ] **Step 5:** Commit `feat(craft-host): change feed, admin tools, backup and audit export`.

### Task 6: Client sinks and token storage

**Files:** Create `src/client.rs`, `src/tokens.rs`; Test `tests/client.rs`

**Interfaces:**
- Produces:
  ```rust
  pub enum SinkError { Unauthorized, Forbidden, Conflict(Conflict), Offline(String), Tool(String), Protocol(String) }
  pub trait CommandSink {
      fn call(&mut self, tool: &str, args: &Value) -> Result<Value, SinkError>;
      fn events_since(&mut self, since: i64, wait_s: u64) -> Result<(Vec<Value>, i64), SinkError>;
      fn is_remote(&self) -> bool;
      fn label(&self) -> String;          // "local" or the server URL
  }
  pub struct LocalSink<A: HostApp> { pub app: A, pub actor: String }   // Err strings mapped via parse_conflict -> Conflict, else Tool
  pub struct RemoteSink { /* base_url, token, ureq Agent */ }
  impl RemoteSink { pub fn new(base_url: &str, token: &str) -> Result<Self, SinkError>; } // rejects non-http(s) URL
  // tokens.rs (keyring service "craft-host")
  pub fn save_token(app: &str, server_url: &str, token: &str) -> Result<(), HostError>;
  pub fn load_token(app: &str, server_url: &str) -> Result<Option<String>, HostError>;
  pub fn delete_token(app: &str, server_url: &str) -> Result<(), HostError>;
  ```
  RemoteSink timeouts: connect 3 s; per request `wait_s + 5` s for events, 30 s for `call`. Connection refused, timeout or reset -> `Offline`.

- [ ] **Step 1: Failing tests** in `tests/client.rs`:
  - `local_and_remote_agree`: same sequence of `notes_put`/`notes_list` through `LocalSink` and through `RemoteSink` against a server gives equal results (except actor prefix).
  - `remote_maps_errors`: 401 -> `Unauthorized`, 403 -> `Forbidden`, 409 -> `Conflict` with `changed_by`, 422 -> `Tool`.
  - `host_gone_is_offline`: long-poll with `wait_s=10`, shut the server down after 300 ms, call returns `Offline` within 15 s; a following `call` returns `Offline` quickly (< 4 s).
  - `tokens_roundtrip` (`#[ignore]`, real Windows Credential Manager): save, load equals, delete, load None.
- [ ] **Step 2:** Run `cargo test -p craft-host --test client`. Expect FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run, expect PASS. Then run `cargo test -p craft-host -- --ignored tokens_roundtrip` once on Goliath. Expected: PASS.
- [ ] **Step 5:** Commit `feat(craft-host): local and remote command sinks, keyring token storage`.

### Task 7: Smoke helper, docs, release-readiness

**Files:** Create `src/smoke.rs`; Modify `README.md` (craft-biz root), create or modify `CHANGELOG.md`; Test in `src/smoke.rs`

**Interfaces:**
- Produces: `pub fn smoke<A: HostApp>(app: A) -> Result<Value, HostError>`: temp dir, bind 127.0.0.1:0, bootstrap owner, `/health`, `/tools`, one read-only tool from `app.tools()` filtered by `is_read_only` (skipped if none), `host_status`, shutdown. Returns `{"ok":true,"checks":[...]}`. Crafts call it from `<craft> serve --smoke`.

- [ ] **Step 1: Failing test** `smoke::tests::smoke_passes_on_notes_app`: `smoke(NotesApp::default())?["ok"] == true` and `checks` has 5 entries.
- [ ] **Step 2:** Run, expect FAIL. **Step 3:** Implement. **Step 4:** Run, expect PASS.
- [ ] **Step 5:** README section "craft-host: sharing a craft with a team": what it is, how a craft adopts it (implement `HostApp`, add `serve` and `--server`), the bind policy, roles, tokens (shown once, stored in Credential Manager), conflicts, offline behaviour, ports are registered per craft in `mcp-central-docs/operations/WEBAPP_PORTS.md`. CHANGELOG entry. Existing README content kept as is; only add.
- [ ] **Step 6:** Full gate: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`. All pass. Check no em dash: `Select-String -Path crates\craft-host -Recurse -Pattern ([char]0x2014)` returns nothing. Check LF.
- [ ] **Step 7:** Commit `feat(craft-host): smoke helper and docs`, then push `main` and confirm CI green.
