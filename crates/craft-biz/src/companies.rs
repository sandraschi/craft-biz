//! Several companies for the back-office crafts.
//!
//! Plan: `mcp-central-docs/projects/craft-fleet-expansion/COMPANY_SWITCHER_PLAN.md`.
//!
//! ```text
//! %LOCALAPPDATA%\craft-biz\          (CRAFT_BIZ_HOME overrides)
//!   companies.json                   registry: id, name, country, legal form, kind, archived
//!   apps\<app>.json                  the company this app serves (each app remembers its own)
//!   companies\<id>\<app>.db          one file per craft, as before
//!   companies\<id>\bus\              this company's event bus
//! ```
//!
//! Which company an app opens ([`resolve`]): `<APP>_DB` (an explicit file) wins; then
//! `CRAFT_BIZ_COMPANY` (pinned, for MCP server configs and scripts); then the company the app
//! remembers; with no companies at all, the app's legacy file; with exactly one, that one;
//! otherwise the app must ask ([`Resolution::Choose`]), never guess.
//!
//! Every craft writes [`STAMP_KEY`] into its own file and calls [`check_stamp`] on open, so a
//! file of one company can never be opened as another company's, even when copied.
//!
//! Companies are archived, never deleted, here.

use crate::bus::Bus;
use crate::{BizError, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const HOME_ENV: &str = "CRAFT_BIZ_HOME";
/// Pins a process to one company id (MCP server configs, scripts, tests).
pub const PIN_ENV: &str = "CRAFT_BIZ_COMPANY";
pub const REGISTRY_FILE: &str = "companies.json";
pub const COMPANIES_DIR: &str = "companies";
pub const APPS_DIR: &str = "apps";
/// Key each craft stores in its own file (for example its `meta` table).
pub const STAMP_KEY: &str = "craft_company_id";
/// Note left next to a legacy file after [`migrate_legacy`] copied it.
pub const MOVED_NOTE: &str = "MOVED_TO_COMPANIES.txt";

const MAX_NAME: usize = 120;
const MAX_LEGAL_FORM: usize = 60;
const MAX_ID: usize = 40;
const MAX_COMPANIES: usize = 500;

/// The back-office crafts that keep one file per company. Used by [`migrate_legacy`]
/// to find today's files; names are the app names used for `<app>.db`.
pub const BACKOFFICE_APPS: [&str; 19] = [
    "assetcraft",
    "billcraft",
    "buchcraft",
    "contractcraft",
    "dealcraft",
    "deskcraft",
    "formcraft",
    "gaincraft",
    "helmcraft",
    "hirecraft",
    "setupcraft",
    "shopcraft",
    "smbcraft",
    "spendcraft",
    "stockcraft",
    "taskcraft",
    "teamcraft",
    "wikicraft",
    "contactcraft",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompanyKind {
    Real,
    /// Demo data only. Demo seeding is allowed here and nowhere else.
    Demo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanyEntry {
    /// Fixed forever, never reused: slug of the first name plus a short suffix.
    pub id: String,
    pub name: String,
    /// ISO 3166 alpha-2, upper case (`AT`, `DE`, `GB`, ...).
    pub country: String,
    #[serde(default)]
    pub legal_form: String,
    pub kind: CompanyKind,
    pub created_at: String,
    #[serde(default)]
    pub archived: bool,
}

impl CompanyEntry {
    pub fn is_demo(&self) -> bool {
        self.kind == CompanyKind::Demo
    }

    /// `Corp1 GmbH (AT)`, with ` DEMO` for a demo company. For window titles and the switcher.
    pub fn label(&self) -> String {
        let form = if self.legal_form.trim().is_empty()
            || self
                .name
                .to_lowercase()
                .ends_with(&self.legal_form.trim().to_lowercase())
        {
            String::new()
        } else {
            format!(" {}", self.legal_form.trim())
        };
        let demo = if self.is_demo() { " DEMO" } else { "" };
        format!("{}{form} ({}){demo}", self.name, self.country)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub companies: Vec<CompanyEntry>,
}

/// `CRAFT_BIZ_HOME`, else `%LOCALAPPDATA%\craft-biz`, else `./craft-biz`.
pub fn home() -> PathBuf {
    if let Ok(p) = std::env::var(HOME_ENV) {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(p) = std::env::var("LOCALAPPDATA") {
        if !p.trim().is_empty() {
            return Path::new(&p).join("craft-biz");
        }
    }
    PathBuf::from("craft-biz")
}

/// A company id: lower-case ASCII letters, digits and `-`, 1 to 40 characters.
pub fn validate_id(id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id.len() <= MAX_ID
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(BizError::Invalid(format!("bad company id {id:?}")))
    }
}

fn validate_app(app: &str) -> Result<()> {
    crate::bus::validate_name(app).map_err(|_| BizError::Invalid(format!("bad app name {app:?}")))
}

fn validate_country(country: &str) -> Result<String> {
    let c = country.trim().to_ascii_uppercase();
    if c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()) {
        Ok(c)
    } else {
        Err(BizError::Invalid(format!(
            "country {country:?} is a two-letter code such as AT, DE or GB"
        )))
    }
}

/// `"Corp 1 GmbH"` -> `"corp-1-gmbh"`, at most 24 characters, never empty.
fn slug(name: &str) -> String {
    let mut s = String::new();
    for ch in name.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
        if s.len() >= 24 {
            break;
        }
    }
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        "company".into()
    } else {
        s
    }
}

impl Registry {
    /// The registry in `home`; an empty one when the file does not exist yet.
    pub fn load(home: &Path) -> Result<Self> {
        let path = home.join(REGISTRY_FILE);
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&path)?;
        let reg: Registry = serde_json::from_str(&text)?;
        for c in &reg.companies {
            validate_id(&c.id)?;
        }
        Ok(reg)
    }

    /// Written to a temporary file first and then renamed, so a crash never leaves half a file.
    pub fn save(&self, home: &Path) -> Result<()> {
        std::fs::create_dir_all(home)?;
        let path = home.join(REGISTRY_FILE);
        let tmp = home.join(format!("{REGISTRY_FILE}.tmp"));
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// Companies that are not archived, in creation order.
    pub fn active(&self) -> Vec<&CompanyEntry> {
        self.companies.iter().filter(|c| !c.archived).collect()
    }

    pub fn get(&self, id: &str) -> Option<&CompanyEntry> {
        self.companies.iter().find(|c| c.id == id)
    }

    /// New company: registry entry, folder and bus folder. Saves the registry.
    pub fn create(
        &mut self,
        home: &Path,
        name: &str,
        country: &str,
        legal_form: &str,
        kind: CompanyKind,
    ) -> Result<CompanyEntry> {
        self.create_with_id(home, None, name, country, legal_form, kind)
    }

    /// As [`Registry::create`], with a chosen id (for example `demo1`). The id must be free.
    pub fn create_with_id(
        &mut self,
        home: &Path,
        id: Option<&str>,
        name: &str,
        country: &str,
        legal_form: &str,
        kind: CompanyKind,
    ) -> Result<CompanyEntry> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME {
            return Err(BizError::Invalid(format!(
                "company name must be 1 to {MAX_NAME} characters"
            )));
        }
        let legal_form = legal_form.trim();
        if legal_form.chars().count() > MAX_LEGAL_FORM {
            return Err(BizError::Invalid("legal form is too long".into()));
        }
        let country = validate_country(country)?;
        if self.companies.len() >= MAX_COMPANIES {
            return Err(BizError::Invalid("too many companies".into()));
        }
        let id = match id {
            Some(id) => {
                validate_id(id)?;
                if self.get(id).is_some() {
                    return Err(BizError::Invalid(format!("company id {id} is taken")));
                }
                id.to_string()
            }
            None => {
                let base = slug(name);
                let mut candidate;
                loop {
                    let uid = uuid::Uuid::now_v7().simple().to_string();
                    let suffix = uid.get(uid.len().saturating_sub(4)..).unwrap_or("0000");
                    candidate = format!("{base}-{suffix}");
                    if self.get(&candidate).is_none() {
                        break;
                    }
                }
                candidate
            }
        };
        let entry = CompanyEntry {
            id: id.clone(),
            name: name.to_string(),
            country,
            legal_form: legal_form.to_string(),
            kind,
            created_at: chrono::Utc::now().to_rfc3339(),
            archived: false,
        };
        std::fs::create_dir_all(bus_root(home, &id)?)?;
        self.companies.push(entry.clone());
        self.save(home)?;
        Ok(entry)
    }

    /// Archive a company: it leaves the switcher, its files stay untouched.
    pub fn archive(&mut self, home: &Path, id: &str) -> Result<()> {
        let c = self
            .companies
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| BizError::Invalid(format!("no company {id}")))?;
        c.archived = true;
        self.save(home)
    }
}

/// `home\companies\<id>`.
pub fn company_dir(home: &Path, id: &str) -> Result<PathBuf> {
    validate_id(id)?;
    Ok(home.join(COMPANIES_DIR).join(id))
}

/// `home\companies\<id>\<app>.db`.
pub fn db_path(home: &Path, id: &str, app: &str) -> Result<PathBuf> {
    validate_app(app)?;
    Ok(company_dir(home, id)?.join(format!("{app}.db")))
}

/// `home\companies\<id>\bus`.
pub fn bus_root(home: &Path, id: &str) -> Result<PathBuf> {
    Ok(company_dir(home, id)?.join("bus"))
}

/// The bus of one company.
pub fn bus(home: &Path, id: &str) -> Result<Bus> {
    Ok(Bus::new(bus_root(home, id)?))
}

/// Today's file of an app: `%LOCALAPPDATA%\<app>\<app>.db`.
pub fn legacy_db_path(app: &str) -> Result<PathBuf> {
    validate_app(app)?;
    let base = std::env::var("LOCALAPPDATA")
        .ok()
        .filter(|p| !p.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    Ok(base.join(app).join(format!("{app}.db")))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AppMemory {
    company: String,
}

/// The company `app` served last, if it remembers one.
pub fn remembered(home: &Path, app: &str) -> Result<Option<String>> {
    validate_app(app)?;
    let path = home.join(APPS_DIR).join(format!("{app}.json"));
    if !path.exists() {
        return Ok(None);
    }
    let mem: AppMemory = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    validate_id(&mem.company)?;
    Ok(Some(mem.company))
}

/// Remember that `app` serves company `id` (only this app; other apps keep theirs).
pub fn remember(home: &Path, app: &str, id: &str) -> Result<()> {
    validate_app(app)?;
    validate_id(id)?;
    let dir = home.join(APPS_DIR);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{app}.json.tmp"));
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(&AppMemory {
            company: id.to_string(),
        })?,
    )?;
    std::fs::rename(tmp, dir.join(format!("{app}.json")))?;
    Ok(())
}

/// Why a company was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// `<APP>_DB` named a file; no company applies.
    ExplicitDb,
    /// `CRAFT_BIZ_COMPANY`; the app must not switch away.
    Pinned,
    /// The company this app served last.
    Remembered,
    /// The only active company.
    Only,
    /// No companies exist yet: the app's file from before companies.
    Legacy,
    /// Chosen in the switcher.
    Chosen,
}

/// Where an app reads and writes for the company it serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// `None` for [`Source::ExplicitDb`] and [`Source::Legacy`].
    pub company: Option<CompanyEntry>,
    pub db: PathBuf,
    pub bus_root: PathBuf,
    pub source: Source,
}

impl Resolved {
    pub fn pinned(&self) -> bool {
        self.source == Source::Pinned
    }

    /// For window titles: the company label, or a note that no company is set.
    pub fn title_suffix(&self) -> String {
        match &self.company {
            Some(c) => c.label(),
            None => match self.source {
                Source::ExplicitDb => format!("file {}", self.db.display()),
                _ => "no company yet".into(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Ready(Resolved),
    /// Several companies and none remembered: show the switcher, do not guess.
    Choose(Vec<CompanyEntry>),
}

fn ready(home: &Path, app: &str, c: &CompanyEntry, source: Source) -> Result<Resolution> {
    Ok(Resolution::Ready(Resolved {
        company: Some(c.clone()),
        db: db_path(home, &c.id, app)?,
        bus_root: bus_root(home, &c.id)?,
        source,
    }))
}

/// Which company `app` serves, reading `CRAFT_BIZ_COMPANY` from the environment.
/// `explicit_db` is the app's own `<APP>_DB` override, `legacy_db` its file from before.
pub fn resolve(
    home: &Path,
    app: &str,
    explicit_db: Option<PathBuf>,
    legacy_db: PathBuf,
) -> Result<Resolution> {
    let pin = std::env::var(PIN_ENV)
        .ok()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty());
    resolve_with(home, app, explicit_db, pin.as_deref(), legacy_db)
}

/// [`resolve`] with the pin passed in (testable without touching the environment).
pub fn resolve_with(
    home: &Path,
    app: &str,
    explicit_db: Option<PathBuf>,
    pin: Option<&str>,
    legacy_db: PathBuf,
) -> Result<Resolution> {
    validate_app(app)?;
    if let Some(db) = explicit_db {
        return Ok(Resolution::Ready(Resolved {
            company: None,
            db,
            bus_root: Bus::default_root(),
            source: Source::ExplicitDb,
        }));
    }
    let reg = Registry::load(home)?;
    if let Some(id) = pin {
        let c = reg
            .get(id)
            .filter(|c| !c.archived)
            .ok_or_else(|| BizError::Invalid(format!("{PIN_ENV}={id}: no such active company")))?;
        return ready(home, app, c, Source::Pinned);
    }
    if let Some(id) = remembered(home, app)? {
        if let Some(c) = reg.get(&id).filter(|c| !c.archived) {
            return ready(home, app, c, Source::Remembered);
        }
    }
    let active = reg.active();
    match active.as_slice() {
        [] => Ok(Resolution::Ready(Resolved {
            company: None,
            db: legacy_db,
            bus_root: Bus::default_root(),
            source: Source::Legacy,
        })),
        [only] => ready(home, app, only, Source::Only),
        many => Ok(Resolution::Choose(
            many.iter().map(|c| (*c).clone()).collect(),
        )),
    }
}

/// Switch `app` to company `id` (the switcher): checks the company, remembers it for this app
/// only, and returns where to read and write.
pub fn switch_app(home: &Path, app: &str, id: &str) -> Result<Resolved> {
    let reg = Registry::load(home)?;
    let c = reg
        .get(id)
        .filter(|c| !c.archived)
        .ok_or_else(|| BizError::Invalid(format!("no active company {id}")))?;
    remember(home, app, id)?;
    std::fs::create_dir_all(bus_root(home, id)?)?;
    Ok(Resolved {
        company: Some(c.clone()),
        db: db_path(home, id, app)?,
        bus_root: bus_root(home, id)?,
        source: Source::Chosen,
    })
}

/// Check the stamp found in an app's file against the company it is opened for.
/// No stamp yet: fine, the caller writes `company.id` under [`STAMP_KEY`]. A different stamp:
/// refused, the file belongs to another company.
pub fn check_stamp(found: Option<&str>, company: &CompanyEntry) -> Result<()> {
    match found.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(()),
        Some(s) if s == company.id => Ok(()),
        Some(other) => Err(BizError::Invalid(format!(
            "this file belongs to company {other}, not to {} ({}); it is not opened",
            company.label(),
            company.id
        ))),
    }
}

/// The company [`migrate_legacy`] creates for today's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCompany {
    pub id: String,
    pub name: String,
    pub country: String,
    pub legal_form: String,
    pub kind: CompanyKind,
}

/// What [`migrate_legacy`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub company: CompanyEntry,
    /// `(app, from, to)` for every file copied.
    pub copied: Vec<(String, PathBuf, PathBuf)>,
    pub bus_copied: bool,
}

/// Copy today's files into a new company (for example `demo1`). Copies, never moves or
/// deletes: each legacy file stays where it is and gets a [`MOVED_NOTE`] beside it.
/// SQLite `-wal` / `-shm` companions are copied with their file. Refuses when the company id
/// exists. Run it with the craft apps closed.
pub fn migrate_legacy(
    home: &Path,
    new: &NewCompany,
    sources: &[(String, PathBuf)],
    legacy_bus: Option<&Path>,
) -> Result<MigrationReport> {
    let mut reg = Registry::load(home)?;
    let id = new.id.as_str();
    let company = reg.create_with_id(
        home,
        Some(id),
        &new.name,
        &new.country,
        &new.legal_form,
        new.kind,
    )?;
    let mut copied = Vec::new();
    for (app, from) in sources {
        if !from.is_file() {
            continue;
        }
        let to = db_path(home, id, app)?;
        if to.exists() {
            return Err(BizError::Invalid(format!(
                "{} exists already",
                to.display()
            )));
        }
        std::fs::copy(from, &to)?;
        for ext in ["-wal", "-shm"] {
            let side = PathBuf::from(format!("{}{ext}", from.display()));
            if side.is_file() {
                std::fs::copy(&side, PathBuf::from(format!("{}{ext}", to.display())))?;
            }
        }
        if let Some(dir) = from.parent() {
            std::fs::write(
                dir.join(MOVED_NOTE),
                format!(
                    "{} was copied to {} (company {} \"{}\") on {}.\n\
                     This file is no longer opened once the app knows about companies.\n\
                     It was not deleted.\n",
                    from.display(),
                    to.display(),
                    company.id,
                    company.name,
                    chrono::Utc::now().to_rfc3339()
                ),
            )?;
        }
        copied.push((app.clone(), from.clone(), to));
    }
    let mut bus_copied = false;
    if let Some(src) = legacy_bus.filter(|p| p.is_dir()) {
        copy_dir(src, &bus_root(home, id)?, 0)?;
        bus_copied = true;
    }
    Ok(MigrationReport {
        company,
        copied,
        bus_copied,
    })
}

fn copy_dir(from: &Path, to: &Path, depth: usize) -> Result<()> {
    if depth > 8 {
        return Err(BizError::Invalid("bus folder nests too deep".into()));
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &target, depth + 1)?;
        } else if kind.is_file() && !target.exists() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "craft-biz-companies-{tag}-{}",
            uuid::Uuid::now_v7().simple()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn ready_of(r: Resolution) -> Result<Resolved> {
        match r {
            Resolution::Ready(r) => Ok(r),
            Resolution::Choose(_) => Err(BizError::Invalid("expected Ready".into())),
        }
    }

    #[test]
    fn three_companies_each_app_remembers_its_own() -> Result<()> {
        let home = temp_home("three");
        let legacy = home.join("legacy").join("billcraft.db");
        // No companies yet: the legacy file.
        let r = ready_of(resolve_with(
            &home,
            "billcraft",
            None,
            None,
            legacy.clone(),
        )?)?;
        assert_eq!(r.source, Source::Legacy);
        assert_eq!(r.db, legacy);

        let mut reg = Registry::load(&home)?;
        let c1 = reg.create(&home, "Corp1 GmbH", "at", "GmbH", CompanyKind::Real)?;
        // Exactly one company: that one.
        let r = ready_of(resolve_with(
            &home,
            "billcraft",
            None,
            None,
            legacy.clone(),
        )?)?;
        assert_eq!(r.source, Source::Only);
        assert_eq!(r.db, db_path(&home, &c1.id, "billcraft")?);
        assert!(
            r.bus_root.is_dir(),
            "bus folder is created with the company"
        );

        let c2 = reg.create(&home, "Corp2 Ltd", "GB", "Ltd", CompanyKind::Real)?;
        let c3 = reg.create(&home, "Corp3", "DE", "UG", CompanyKind::Real)?;
        assert_ne!(c1.id, c2.id);
        assert!(c1.id.starts_with("corp1-gmbh-"), "{}", c1.id);
        assert_eq!(c2.country, "GB");
        // Several companies, nothing remembered: ask, never guess.
        match resolve_with(&home, "billcraft", None, None, legacy.clone())? {
            Resolution::Choose(list) => assert_eq!(list.len(), 3),
            other => return Err(BizError::Invalid(format!("{other:?}"))),
        }
        // BillCraft serves Corp2, BuchCraft Corp3: independent.
        switch_app(&home, "billcraft", &c2.id)?;
        switch_app(&home, "buchcraft", &c3.id)?;
        let bill = ready_of(resolve_with(
            &home,
            "billcraft",
            None,
            None,
            legacy.clone(),
        )?)?;
        let buch = ready_of(resolve_with(
            &home,
            "buchcraft",
            None,
            None,
            legacy.clone(),
        )?)?;
        assert_eq!(
            bill.company.as_ref().map(|c| c.id.as_str()),
            Some(c2.id.as_str())
        );
        assert_eq!(bill.source, Source::Remembered);
        assert_eq!(
            buch.company.as_ref().map(|c| c.id.as_str()),
            Some(c3.id.as_str())
        );
        assert_ne!(bill.bus_root, buch.bus_root, "each company has its own bus");

        // A pin wins over memory; a pin to an unknown company is an error.
        let pinned = ready_of(resolve_with(
            &home,
            "billcraft",
            None,
            Some(&c1.id),
            legacy.clone(),
        )?)?;
        assert!(pinned.pinned());
        assert!(resolve_with(&home, "billcraft", None, Some("nope"), legacy.clone()).is_err());
        // An explicit file wins over everything.
        let explicit = home.join("x.db");
        let r = ready_of(resolve_with(
            &home,
            "billcraft",
            Some(explicit.clone()),
            Some(&c1.id),
            legacy.clone(),
        )?)?;
        assert_eq!((r.db, r.source), (explicit, Source::ExplicitDb));

        // Archived: gone from the switcher and from memory, files untouched.
        reg.archive(&home, &c2.id)?;
        assert!(switch_app(&home, "billcraft", &c2.id).is_err());
        match resolve_with(&home, "billcraft", None, None, legacy)? {
            Resolution::Choose(list) => assert_eq!(list.len(), 2),
            other => return Err(BizError::Invalid(format!("{other:?}"))),
        }
        assert!(company_dir(&home, &c2.id)?.is_dir());
        let _ = std::fs::remove_dir_all(&home);
        Ok(())
    }

    #[test]
    fn stamp_refuses_another_companys_file() -> Result<()> {
        let home = temp_home("stamp");
        let mut reg = Registry::load(&home)?;
        let a = reg.create(&home, "Alpha", "AT", "GmbH", CompanyKind::Real)?;
        let demo = reg.create_with_id(
            &home,
            Some("demo1"),
            "Demo1",
            "AT",
            "GmbH",
            CompanyKind::Demo,
        )?;
        assert!(check_stamp(None, &a).is_ok());
        assert!(check_stamp(Some(&a.id), &a).is_ok());
        let err = check_stamp(Some("demo1"), &a);
        assert!(matches!(err, Err(BizError::Invalid(m)) if m.contains("belongs to company demo1")));
        assert_eq!(demo.label(), "Demo1 GmbH (AT) DEMO");
        assert!(demo.is_demo());
        assert!(reg
            .create_with_id(&home, Some("demo1"), "again", "AT", "", CompanyKind::Demo)
            .is_err());
        let _ = std::fs::remove_dir_all(&home);
        Ok(())
    }

    #[test]
    fn input_is_validated() -> Result<()> {
        let home = temp_home("valid");
        let mut reg = Registry::load(&home)?;
        assert!(reg
            .create(&home, "  ", "AT", "", CompanyKind::Real)
            .is_err());
        assert!(reg
            .create(&home, "X", "Austria", "", CompanyKind::Real)
            .is_err());
        assert!(reg
            .create_with_id(&home, Some("../evil"), "X", "AT", "", CompanyKind::Real)
            .is_err());
        assert!(db_path(&home, "ok-1", "..\\x").is_err());
        assert!(switch_app(&home, "billcraft", "missing").is_err());
        assert_eq!(slug("  Über & Co. KG  "), "ber-co-kg");
        assert_eq!(slug("!!!"), "company");
        let _ = std::fs::remove_dir_all(&home);
        Ok(())
    }

    #[test]
    fn migration_copies_and_never_deletes() -> Result<()> {
        let home = temp_home("migrate");
        let old = home.join("old");
        std::fs::create_dir_all(old.join("billcraft"))?;
        std::fs::create_dir_all(old.join("bus").join("billcraft").join("inbox"))?;
        let bill = old.join("billcraft").join("billcraft.db");
        std::fs::write(&bill, b"sqlite bytes")?;
        std::fs::write(old.join("billcraft").join("billcraft.db-wal"), b"wal")?;
        std::fs::write(
            old.join("bus")
                .join("billcraft")
                .join("inbox")
                .join("e1.json"),
            b"{}",
        )?;
        let missing = old.join("buchcraft").join("buchcraft.db");
        let demo1 = NewCompany {
            id: "demo1".into(),
            name: "Demo1".into(),
            country: "AT".into(),
            legal_form: "GmbH".into(),
            kind: CompanyKind::Demo,
        };
        let rep = migrate_legacy(
            &home,
            &demo1,
            &[
                ("billcraft".into(), bill.clone()),
                ("buchcraft".into(), missing),
            ],
            Some(&old.join("bus")),
        )?;
        assert_eq!(rep.copied.len(), 1, "only existing files are copied");
        let to = db_path(&home, "demo1", "billcraft")?;
        assert_eq!(std::fs::read(&to)?, b"sqlite bytes");
        assert!(PathBuf::from(format!("{}-wal", to.display())).is_file());
        assert!(bill.is_file(), "the legacy file stays");
        assert!(old.join("billcraft").join(MOVED_NOTE).is_file());
        assert!(rep.bus_copied);
        assert!(bus_root(&home, "demo1")?
            .join("billcraft")
            .join("inbox")
            .join("e1.json")
            .is_file());
        assert!(Registry::load(&home)?
            .get("demo1")
            .is_some_and(|c| c.is_demo()));
        // Running it twice is refused (the id exists).
        assert!(migrate_legacy(&home, &demo1, &[], None).is_err());
        let _ = std::fs::remove_dir_all(&home);
        Ok(())
    }
}
