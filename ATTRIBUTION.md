# Attribution and third-party licences

Last reviewed: 2026-12-12.

craft-biz contains no vendored or copied third-party source code and no bundled asset files.
Its four crates (`craft-biz`, `craft-biz-ui`, `craft-host`, `craft-fonts`) were written in this
repository and are licensed `MIT OR Apache-2.0`.

## Direct dependencies

Read from `cargo metadata` on 2026-12-12 (name, resolved version, licence field of the crate).
Transitive dependencies are not listed here; `Cargo.lock` is the record.

| Dependency | Version | Licence | Used by |
|---|---|---|---|
| `axum` | 0.8.9 | MIT | craft-host |
| `chrono` | 0.4.45 | MIT OR Apache-2.0 | craft-biz, craft-host |
| `craft-i18n` (git, storytold/craft-libs, pinned rev) | 0.1.0 | MIT OR Apache-2.0 | craft-biz-ui |
| `dejavu` | 2.37.0 | MIT OR Apache-2.0 (crate) | craft-biz-ui, craft-fonts |
| `eframe` | 0.37.0 | MIT OR Apache-2.0 | craft-biz-ui |
| `egui` | 0.37.0 | MIT OR Apache-2.0 | craft-biz-ui, craft-fonts |
| `egui_gantt` (git, sandraschi/egui_gantt, pinned rev) | 0.1.0 | MIT OR Apache-2.0 | craft-biz-ui (feature `gantt`) |
| `egui_kittest` | 0.37.0 | MIT OR Apache-2.0 | craft-biz-ui (tests only) |
| `getrandom` | 0.4.3 | MIT OR Apache-2.0 | craft-host |
| `hex` | 0.4.3 | MIT OR Apache-2.0 | craft-host |
| `image` | 0.25.10 | MIT OR Apache-2.0 | craft-biz-ui |
| `keyring-core` | 1.1.0 | MIT OR Apache-2.0 | craft-host |
| `rfd` | 0.17.2 | MIT | craft-biz-ui |
| `rusqlite` | 0.43.0 | MIT | craft-host |
| `serde` | 1.0.229 | MIT OR Apache-2.0 | craft-biz, craft-biz-ui, craft-host |
| `serde_json` | 1.0.154 | MIT OR Apache-2.0 | craft-biz, craft-biz-ui, craft-host |
| `sha2` | 0.11.3 | MIT OR Apache-2.0 | craft-host |
| `tempfile` | 3.27.0 | MIT OR Apache-2.0 | craft-host (tests only) |
| `thiserror` | 2.0.21 | MIT OR Apache-2.0 | craft-biz, craft-host |
| `tokio` | 1.54.1 | MIT | craft-host |
| `ureq` | 3.5.2 | MIT OR Apache-2.0 | craft-host |
| `toml_edit` | 0.25.19+spec-1.1.0 | MIT OR Apache-2.0 | craft-biz |
| `uuid` | 1.29.2 | Apache-2.0 OR MIT | craft-biz |
| `windows-native-keyring-store` | 1.1.0 | MIT OR Apache-2.0 | craft-host (Windows only) |

## Fonts

| Asset | Source | Licence | Notes |
|---|---|---|---|
| DejaVu Sans | the `dejavu` crate, embedded at build time | DejaVu Fonts licence (Bitstream Vera derivative) | Symbol fallback. No font file is stored in this repository |

System UI and CJK faces are read from the operating system at run time and are not distributed.
