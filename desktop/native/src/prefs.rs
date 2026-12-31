use std::{borrow::Cow, collections::BTreeMap, fmt, fs, io::ErrorKind, path::Path};

use anyhow::{Context, Result, ensure};
use llmusage::{
    AppPaths,
    integrations::{recover_and_cleanup_residue, write_file_atomic},
    query::StatisticsWindow,
};
use serde::{
    Serialize,
    de::{DeserializeOwned, Deserializer, Error, MapAccess, Visitor},
};
use serde_json::value::{RawValue, to_raw_value};

use crate::scope::Scope;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    #[default]
    Mica,
    MicaAlt,
    Acrylic,
    Solid,
}

impl Backdrop {
    #[allow(dead_code)] // Consumed by the Win11 backdrop picker in #122.
    pub const ALL: [Self; 4] = [Self::Mica, Self::MicaAlt, Self::Acrylic, Self::Solid];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Mica => "mica",
            Self::MicaAlt => "mica_alt",
            Self::Acrylic => "acrylic",
            Self::Solid => "solid",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            // Older profiles persisted "auto" for automatic Mica.
            "auto" | "mica" => Some(Self::Mica),
            "mica_alt" => Some(Self::MicaAlt),
            "acrylic" => Some(Self::Acrylic),
            "solid" => Some(Self::Solid),
            _ => None,
        }
    }
}

pub(crate) const DEFAULT_SURFACE_WASH: u8 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preferences {
    pub english: bool,
    pub light: bool,
    pub follow_system: bool,
    pub oled: bool,
    pub backdrop: Backdrop,
    pub surface_wash: u8,
    pub reduce_transparency: bool,
    pub solid_cleartype: bool,
    pub damaged: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            english: false,
            light: false,
            follow_system: false,
            oled: false,
            backdrop: Backdrop::Mica,
            surface_wash: DEFAULT_SURFACE_WASH,
            reduce_transparency: false,
            solid_cleartype: false,
            damaged: false,
        }
    }
}

impl Preferences {
    pub(crate) fn unit(
        self,
        count: u64,
        zh: &'static str,
        singular: &'static str,
        plural: &'static str,
    ) -> &'static str {
        if !self.english {
            zh
        } else if count == 1 {
            singular
        } else {
            plural
        }
    }

    pub fn system_changed(&mut self, light: bool) {
        if self.follow_system {
            self.oled = false;
            self.light = light;
        }
    }

    pub fn toggle_theme(&mut self) {
        self.follow_system = false;
        if self.oled {
            self.oled = false;
            self.light = true;
        } else {
            self.light = !self.light;
        }
    }

    #[allow(dead_code)] // Consumed by the appearance reset action in #122.
    pub fn appearance_default_edits() -> Vec<Edit> {
        vec![
            Edit::Theme {
                light: false,
                follow: false,
                oled: false,
            },
            Edit::Backdrop(Backdrop::Mica),
            Edit::SurfaceWash(DEFAULT_SURFACE_WASH),
            Edit::ReduceTransparency(false),
            Edit::SolidClearType(false),
        ]
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub prefs: Preferences,
    pub reading: Reading,
    pub scope: Scope,
    pub auto_refresh_ms: u64,
    pub(crate) schedule: Schedule,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Schedule {
    pub(crate) minutes: Option<u16>,
    pub(crate) ssh: bool,
    pub(crate) pricing: bool,
}

impl Schedule {
    pub(crate) const INTERVALS: [Option<u16>; 4] = [None, Some(15), Some(30), Some(60)];

    fn decode(document: &Document<'_>) -> Result<Self> {
        let schedule = Self {
            minutes: field(document, "schedule_minutes")?.filter(|&minutes| minutes != 0),
            ssh: field(document, "schedule_ssh")?.unwrap_or(false),
            pricing: field(document, "schedule_pricing")?.unwrap_or(false),
        };
        schedule.validate()?;
        Ok(schedule)
    }

    fn validate(self) -> Result<()> {
        ensure!(
            Self::INTERVALS.contains(&self.minutes),
            "invalid sync interval"
        );
        // 关闭计划同时撤销联网许可，不能在下次启用时恢复隐含授权。
        ensure!(
            self.minutes.is_some() || !(self.ssh || self.pricing),
            "disabled schedule cannot authorize network access"
        );
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    Compact,
    #[default]
    Standard,
    Relaxed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub family: String,
    pub number_font: Option<String>,
    pub text_size: u8,
    pub ui_scale: u8,
    pub density: Density,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            family: "Segoe UI".into(),
            number_font: None,
            text_size: 14,
            ui_scale: 100,
            density: Density::Standard,
        }
    }
}

impl Density {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Standard, Self::Relaxed];

    fn key(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Standard => "standard",
            Self::Relaxed => "relaxed",
        }
    }
}

impl Reading {
    pub fn edits(&self) -> Vec<Edit> {
        vec![
            Edit::FontFamily(self.family.clone()),
            Edit::NumberFont(self.number_font.clone()),
            Edit::TextSize(self.text_size),
            Edit::UiScale(self.ui_scale),
            Edit::Density(self.density),
        ]
    }

    fn validate_font_name(name: &str) -> Result<()> {
        ensure!(!name.trim().is_empty() && !name.chars().any(char::is_control));
        Ok(())
    }

    fn decode(document: &Document<'_>) -> Result<Self> {
        let defaults = Self::default();
        let family = field(document, "font_family")?.unwrap_or(defaults.family);
        // Availability changes across PCs and is not a file-format error.
        Self::validate_font_name(&family)?;
        let number_font = if document.contains_key("number_font") {
            let name: String = field(document, "number_font")?
                .ok_or_else(|| anyhow::anyhow!("number_font cannot be null"))?;
            Self::validate_font_name(&name)?;
            Some(name)
        } else {
            None
        };
        let text_size = field(document, "text_size")?.unwrap_or(defaults.text_size);
        ensure!((12..=20).contains(&text_size));
        let ui_scale = field(document, "ui_scale")?.unwrap_or(defaults.ui_scale);
        ensure!((80..=150).contains(&ui_scale));
        let density = match field::<String>(document, "density")?.as_deref() {
            Some("compact") => Density::Compact,
            Some("relaxed") => Density::Relaxed,
            None | Some("standard") => Density::Standard,
            _ => anyhow::bail!("invalid reading density"),
        };
        Ok(Self {
            family,
            number_font,
            text_size,
            ui_scale,
            density,
        })
    }
}

// Keep unowned values verbatim, including nested filters and large numeric IDs.
// A normal map deserializer would silently discard duplicate keys on save.
type Document<'a> = BTreeMap<String, Cow<'a, RawValue>>;

struct UniqueFields;

impl<'de> Visitor<'de> for UniqueFields {
    type Value = Document<'de>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a preferences object")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut fields = BTreeMap::new();
        while let Some((name, value)) = map.next_entry::<String, &RawValue>()? {
            if fields.insert(name, Cow::Borrowed(value)).is_some() {
                return Err(M::Error::custom("duplicate preference"));
            }
        }
        Ok(fields)
    }
}

fn object(bytes: &[u8]) -> Result<Document<'_>> {
    let mut parser = serde_json::Deserializer::from_slice(bytes);
    let fields = parser.deserialize_map(UniqueFields)?;
    parser.end()?;
    Ok(fields)
}

fn field<T: DeserializeOwned>(document: &Document<'_>, key: &str) -> Result<Option<T>> {
    document
        .get(key)
        .map(|raw| serde_json::from_str(raw.get()))
        .transpose()
        .map_err(Into::into)
}

fn set(document: &mut Document<'_>, key: &str, value: impl Serialize) -> Result<()> {
    document.insert(key.into(), Cow::Owned(to_raw_value(&value)?));
    Ok(())
}

fn read(path: &Path, locked: bool) -> Result<Option<Vec<u8>>> {
    // Recover before merging keys, not after the new document has been built.
    if path
        .with_file_name(".desktop.json.llmusage-pending")
        .try_exists()?
    {
        // A reader must not recover an in-progress write as if it had crashed.
        let _guard = if locked { None } else { Some(acquire(path)?) };
        recover_and_cleanup_residue(path)?;
    }
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(crate) const REFRESH_INTERVALS_MS: [u64; 3] = [0, 30_000, 60_000];

fn validate_refresh(ms: u64) -> Result<()> {
    ensure!(
        REFRESH_INTERVALS_MS.contains(&ms),
        "invalid refresh interval"
    );
    Ok(())
}

fn strict_bool(document: &Document<'_>, key: &str) -> Result<Option<bool>> {
    if !document.contains_key(key) {
        return Ok(None);
    }
    let value: bool =
        field(document, key)?.ok_or_else(|| anyhow::anyhow!("{key} cannot be null"))?;
    Ok(Some(value))
}

fn decode<'a>(document: &'a Document<'_>) -> Result<(Profile, Document<'a>)> {
    let locale = field::<String>(document, "locale")?;
    let theme = field::<String>(document, "theme")?;
    // Old versions merge unknown fields. A change to the legacy theme alone
    // is a manual override, whereas a language-only save keeps following.
    let anchor = field::<String>(document, "follow_system_theme")?;
    ensure!(matches!(anchor.as_deref(), None | Some("dark" | "light")));
    let oled_black = strict_bool(document, "oled_black")?;
    let backdrop = match field::<String>(document, "backdrop")? {
        None => Backdrop::Mica,
        Some(raw) => {
            Backdrop::from_wire(&raw).ok_or_else(|| anyhow::anyhow!("invalid backdrop"))?
        }
    };
    let surface_wash = if document.contains_key("surface_wash") {
        let value: u8 = field(document, "surface_wash")?
            .ok_or_else(|| anyhow::anyhow!("surface_wash cannot be null"))?;
        ensure!(value <= 100, "invalid surface_wash");
        value
    } else {
        DEFAULT_SURFACE_WASH
    };
    let reduce_transparency = strict_bool(document, "reduce_transparency")?.unwrap_or(false);
    let solid_cleartype = strict_bool(document, "solid_cleartype")?.unwrap_or(false);
    ensure!(matches!(locale.as_deref(), None | Some("zh" | "en")));
    ensure!(matches!(theme.as_deref(), None | Some("dark" | "light")));
    let auto_refresh_ms = field(document, "auto_refresh_ms")?.unwrap_or(0);
    validate_refresh(auto_refresh_ms)?;
    if let Some(window) = field::<String>(document, "window")? {
        ensure!(matches!(window.trim(), "day" | "week" | "month" | "all"));
    }
    let filter = match document.get("filter") {
        Some(raw) => object(raw.get().as_bytes())?,
        None => Document::new(),
    };
    let text = |key| field::<Option<String>>(&filter, key).map(Option::flatten);
    // Old FilterDto may contain transient query fields. Check their wire types,
    // but never restore the previous drill, selected session or cutoff.
    for key in ["start_at", "end_at", "canonical_session"] {
        text(key)?;
    }
    let range = text("range")?;
    let as_of = text("as_of")?;
    if range.is_some() {
        StatisticsWindow::parse(range.as_deref(), as_of.as_deref()).map_err(anyhow::Error::msg)?;
    }
    let value = |key| -> Result<String> {
        let value = text(key)?.unwrap_or_default();
        let trimmed = value.trim();
        Ok(if trimmed.len() == value.len() {
            value
        } else {
            trimmed.to_owned()
        })
    };
    let mut scope = Scope {
        preset: field(document, "range_preset")?.unwrap_or_else(|| "all".into()),
        since: value("since")?,
        until: value("until")?,
        source: value("source")?,
        model: value("model")?,
        host_id: value("host_id")?,
        project_hash: value("project_hash")?,
        timezone: value("timezone")?,
    };
    if scope.timezone.is_empty() {
        scope.timezone = "local".into();
    }
    scope.validate()?;
    if scope.preset != "custom" {
        scope.since.clear();
        scope.until.clear();
    }
    let follow_system = anchor.is_some() && anchor == theme;
    let light = theme.as_deref() == Some("light");
    let oled = oled_black == Some(true) && !follow_system && !light;
    let profile = Profile {
        reading: Reading::decode(document)?,
        schedule: Schedule::decode(document)?,
        prefs: Preferences {
            english: locale.as_deref() == Some("en"),
            follow_system,
            light,
            oled,
            backdrop,
            surface_wash,
            reduce_transparency,
            solid_cleartype,
            damaged: false,
        },
        scope,
        auto_refresh_ms,
    };
    Ok((profile, filter))
}

fn read_profile(path: &Path, locked: bool) -> Result<Profile> {
    let bytes = read(path, locked)?;
    let document = object(bytes.as_deref().unwrap_or(b"{}")).context(InvalidDocument)?;
    Ok(decode(&document).context(InvalidDocument)?.0)
}

/// 定时触发不能等待写入完成。先取锁再检查 pending，避免读到尚未提交的授权。
/// 仅锁争用返回 None；恢复或校验失败仍需暂停计划。
pub(crate) fn try_load_schedule(paths: &AppPaths) -> Result<Option<Schedule>> {
    let path = paths.root_dir.join("desktop.json");
    let lock = lock_file(&path)?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(read_profile(&path, true)?.schedule)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub fn load(paths: &AppPaths) -> Profile {
    read_profile(&paths.root_dir.join("desktop.json"), false).unwrap_or_else(|_| Profile {
        prefs: Preferences {
            damaged: true,
            ..Preferences::default()
        },
        ..Profile::default()
    })
}

#[allow(dead_code)] // Variants SurfaceWash/ReduceTransparency/SolidClearType are wired in #122.
#[derive(Clone, Debug)]
pub enum Edit {
    Locale(bool),
    Theme {
        light: bool,
        follow: bool,
        oled: bool,
    },
    Backdrop(Backdrop),
    SurfaceWash(u8),
    ReduceTransparency(bool),
    SolidClearType(bool),
    Refresh(u64),
    Schedule {
        expected: Schedule,
        value: Schedule,
    },
    FontFamily(String),
    NumberFont(Option<String>),
    TextSize(u8),
    UiScale(u8),
    Density(Density),
    Filters(Scope),
}

fn strip_transient(document: &mut Document<'_>) {
    for key in [
        "page",
        "cursor",
        "session",
        "session_id",
        "canonical_session",
        "start_at",
        "end_at",
        "as_of",
        "hide_email",
        "show_email",
        "email_visible",
    ] {
        document.remove(key);
    }
}

// Serialize the entire read/merge/replace operation. The target is atomically
// replaced so a lock on the target itself would protect only the old file.
fn lock_file(path: &Path) -> std::io::Result<fs::File> {
    fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_file_name(".desktop.json.lock"))
}

fn acquire(path: &Path) -> Result<fs::File> {
    let lock = lock_file(path)?;
    // Keep shutdown bounded even if a competing writer is suspended.
    for _ in 0..50 {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            Err(error) => return Err(error.into()),
        }
    }
    anyhow::bail!("preferences busy")
}

// A sharing violation can prevent both replacement and immediate recovery.
// Only malformed input invalidates the pending edits and enters read-only mode.
#[derive(Debug)]
pub struct InvalidDocument;

impl fmt::Display for InvalidDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid desktop preferences")
    }
}

#[derive(Debug)]
pub(crate) struct ScheduleConflict;

impl fmt::Display for ScheduleConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("schedule changed in another client")
    }
}

pub fn update(paths: &AppPaths, current: Preferences, changes: &[Edit]) -> Result<()> {
    ensure!(!current.damaged, "cannot save damaged desktop preferences");
    fs::create_dir_all(&paths.root_dir)?;
    let path = paths.root_dir.join("desktop.json");
    let _guard = acquire(&path)?;
    let bytes = read(&path, true)?;
    let mut document = object(bytes.as_deref().unwrap_or(b"{}")).context(InvalidDocument)?;
    let (mut previous, mut filter) = decode(&document).context(InvalidDocument)?;
    let mut backdrop = None;
    let mut surface_wash = None;
    let mut reduce_transparency = None;
    let mut solid_cleartype = None;
    let mut theme_edited = false;
    let mut schedule = None;
    let mut update_scope = false;
    let mut reading_edits = Document::new();
    let mut clear_number_font = false;
    for change in changes {
        match change {
            Edit::Locale(value) => previous.prefs.english = *value,
            Edit::Theme {
                light,
                follow,
                oled,
            } => {
                previous.prefs.oled = *oled && !*follow;
                previous.prefs.light = if previous.prefs.oled { false } else { *light };
                previous.prefs.follow_system = *follow && !previous.prefs.oled;
                theme_edited = true;
            }
            Edit::Backdrop(value) => backdrop = Some(*value),
            Edit::SurfaceWash(value) => {
                ensure!(*value <= 100, "invalid surface_wash");
                surface_wash = Some(*value);
            }
            Edit::ReduceTransparency(value) => reduce_transparency = Some(*value),
            Edit::SolidClearType(value) => solid_cleartype = Some(*value),
            Edit::Refresh(ms) => previous.auto_refresh_ms = *ms,
            Edit::Schedule { expected, value } => {
                // 间隔与两项授权共同决定下一次运行，必须按同一份已读计划核对。
                ensure!(previous.schedule == *expected, ScheduleConflict);
                schedule = Some(*value);
            }
            Edit::FontFamily(family) => set(&mut reading_edits, "font_family", family)?,
            Edit::NumberFont(Some(family)) => {
                clear_number_font = false;
                set(&mut reading_edits, "number_font", family)?;
            }
            Edit::NumberFont(None) => {
                clear_number_font = true;
                reading_edits.remove("number_font");
            }
            Edit::TextSize(size) => set(&mut reading_edits, "text_size", size)?,
            Edit::UiScale(scale) => set(&mut reading_edits, "ui_scale", scale)?,
            Edit::Density(density) => set(&mut reading_edits, "density", density.key())?,
            Edit::Filters(scope) => {
                previous.scope = scope.clone();
                update_scope = true;
            }
        }
    }
    let Profile {
        prefs,
        scope,
        auto_refresh_ms: refresh,
        ..
    } = previous;
    validate_refresh(refresh)?;
    strip_transient(&mut filter);
    filter.remove("range");
    if update_scope {
        for (key, value) in [
            ("source", &scope.source),
            ("model", &scope.model),
            ("host_id", &scope.host_id),
            ("project_hash", &scope.project_hash),
            ("timezone", &scope.timezone),
            ("since", &scope.since),
            ("until", &scope.until),
        ] {
            let value = value.trim();
            if value.is_empty() || (key == "timezone" && value == "local") {
                filter.remove(key);
            } else {
                set(&mut filter, key, value)?;
            }
        }
    }
    if scope.preset != "custom" {
        filter.remove("since");
        filter.remove("until");
    }
    let encoded = to_raw_value(&filter)?;
    if let Some(value) = backdrop {
        set(&mut document, "backdrop", value.key())?;
    }
    if let Some(value) = surface_wash {
        set(&mut document, "surface_wash", value)?;
    }
    if let Some(value) = reduce_transparency {
        set(&mut document, "reduce_transparency", value)?;
    }
    if let Some(value) = solid_cleartype {
        set(&mut document, "solid_cleartype", value)?;
    }
    if let Some(value) = schedule {
        value.validate()?;
        set(
            &mut document,
            "schedule_minutes",
            value.minutes.unwrap_or(0),
        )?;
        set(&mut document, "schedule_ssh", value.ssh)?;
        set(&mut document, "schedule_pricing", value.pricing)?;
    }
    if clear_number_font || !reading_edits.is_empty() {
        if clear_number_font {
            document.remove("number_font");
        }
        document.append(&mut reading_edits);
        Reading::decode(&document)?;
    }
    strip_transient(&mut document);
    document.insert("filter".into(), Cow::Owned(encoded));
    if update_scope || !document.contains_key("window") {
        set(&mut document, "window", scope.validate()?.trend_window)?;
    }
    let locale = if prefs.english { "en" } else { "zh" };
    let theme = if prefs.light && !prefs.oled {
        "light"
    } else {
        "dark"
    };
    set(&mut document, "locale", locale)?;
    set(&mut document, "theme", theme)?;
    if prefs.oled {
        document.remove("follow_system_theme");
        set(&mut document, "oled_black", true)?;
    } else {
        if prefs.follow_system {
            set(&mut document, "follow_system_theme", theme)?;
        } else {
            document.remove("follow_system_theme");
        }
        if theme_edited {
            document.remove("oled_black");
        }
    }
    set(&mut document, "auto_refresh_ms", refresh)?;
    set(&mut document, "range_preset", &scope.preset)?;
    let encoded = serde_json::to_vec_pretty(&document)?;
    // An older client or external editor may not participate in the lock.
    ensure!(
        read(&path, true)? == bytes,
        "preferences changed during save"
    );
    write_file_atomic(&path, encoded)
}

#[cfg(test)]
mod schedule_read {
    use super::*;

    #[test]
    fn scheduled_read_skips_writer_even_before_pending_and_validates_the_profile() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        fs::write(&file, br#"{"schedule_minutes":15}"#)?;
        let writer = acquire(&file)?;
        assert_eq!(try_load_schedule(&paths)?, None);
        drop(writer);
        assert_eq!(try_load_schedule(&paths)?.unwrap().minutes, Some(15));

        let damaged = br#"{"schedule_minutes":15,"text_size":0}"#;
        fs::write(&file, damaged)?;
        assert!(try_load_schedule(&paths).is_err());
        assert_eq!(fs::read(&file)?, damaged);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use llmusage::AppPaths;
    use serde_json::{Value, json};
    use tempfile::tempdir;

    use super::{Edit, Preferences, Profile, Schedule, load, update};
    use crate::scope::Scope;
    use anyhow::Result;

    fn save(paths: &AppPaths, profile: Profile) -> Result<()> {
        update(
            paths,
            profile.prefs,
            &[
                Edit::Locale(profile.prefs.english),
                Edit::Theme {
                    light: profile.prefs.light,
                    follow: profile.prefs.follow_system,
                    oled: profile.prefs.oled,
                },
                Edit::Refresh(profile.auto_refresh_ms),
                Edit::Filters(profile.scope),
            ],
        )
    }

    fn save_appearance(paths: &AppPaths, prefs: Preferences) -> Result<()> {
        update(
            paths,
            prefs,
            &[
                Edit::Locale(prefs.english),
                Edit::Theme {
                    light: prefs.light,
                    follow: prefs.follow_system,
                    oled: prefs.oled,
                },
            ],
        )
    }

    #[test]
    fn schedule_damage_blocks_runs_and_preserves_the_original_until_repaired() -> Result<()> {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        for broken in [
            r#"{"schedule_minutes":1,"schedule_ssh":true}"#,
            r#"{"schedule_minutes":0,"schedule_ssh":true}"#,
            r#"{"schedule_minutes":-15}"#,
            r#"{"schedule_minutes":null}"#,
            r#"{"schedule_minutes":"30"}"#,
            r#"{"schedule_minutes":60,"schedule_ssh":1}"#,
            r#"{"schedule_minutes":15,"schedule_pricing":"true"}"#,
            r#"{"schedule_minutes":15,"schedule_ssh":true,"schedule_ssh":false}"#,
        ] {
            fs::write(&file, broken)?;
            let profile = load(&paths);
            assert!(profile.prefs.damaged, "{broken}");
            assert_eq!(profile.schedule, Schedule::default());
            let result = update(&paths, Preferences::default(), &[Edit::Locale(true)]);
            assert!(result.unwrap_err().is::<super::InvalidDocument>());
            assert_eq!(fs::read_to_string(&file)?, broken);
        }
        fs::write(&file, r#"{"schedule_minutes":30}"#)?;
        let repaired = load(&paths);
        assert!(!repaired.prefs.damaged);
        assert_eq!(repaired.schedule.minutes, Some(30));
        assert!(!repaired.schedule.ssh && !repaired.schedule.pricing);
        Ok(())
    }

    #[test]
    fn stale_schedule_cannot_restore_revoked_grants_before_reread() -> Result<()> {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        fs::write(
            &file,
            r#"{"schedule_minutes":15,"schedule_ssh":true,"schedule_pricing":true,"future":42}"#,
        )?;
        let window = load(&paths);
        let other = load(&paths);
        let revoked = Schedule {
            ssh: false,
            ..other.schedule
        };
        update(
            &paths,
            other.prefs,
            &[
                Edit::Schedule {
                    expected: other.schedule,
                    value: revoked,
                },
                Edit::Locale(true),
            ],
        )?;
        let stale = Edit::Schedule {
            expected: window.schedule,
            value: Schedule {
                minutes: Some(30),
                ..window.schedule
            },
        };
        let saved = fs::read(&file)?;
        let result = update(&paths, window.prefs, std::slice::from_ref(&stale));
        assert_eq!(load(&paths).schedule, revoked);
        assert!(result.unwrap_err().is::<super::ScheduleConflict>());
        assert_eq!(fs::read(&file)?, saved);

        update(&paths, window.prefs, &[Edit::Refresh(30_000)])?;
        assert!(update(&paths, window.prefs, &[stale]).is_err());
        let fresh = load(&paths);
        let retry = Schedule {
            minutes: Some(30),
            ..fresh.schedule
        };
        update(
            &paths,
            fresh.prefs,
            &[Edit::Schedule {
                expected: fresh.schedule,
                value: retry,
            }],
        )?;
        let reopened = load(&paths);
        assert_eq!(reopened.schedule.minutes, Some(30));
        assert!(!reopened.schedule.ssh && reopened.schedule.pricing);
        assert!(reopened.prefs.english && !reopened.prefs.damaged);
        assert_eq!(reopened.auto_refresh_ms, 30_000);
        let saved: Value = serde_json::from_slice(&fs::read(file)?)?;
        assert_eq!(saved["future"], 42);
        Ok(())
    }

    #[test]
    fn schedule_reopens_with_only_granted_permissions_and_keeps_refresh_separate() -> Result<()> {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        fs::write(&file, r#"{"auto_refresh_ms":30000,"future":42}"#)?;
        let initial = load(&paths);
        assert_eq!(initial.schedule.minutes, None);
        assert!(!initial.schedule.ssh && !initial.schedule.pricing);
        let mut expected = initial.schedule;
        for (minutes, ssh, pricing) in [
            (Some(15), false, false),
            (Some(30), true, false),
            (Some(60), false, true),
            (Some(15), true, true),
            (None, false, false),
        ] {
            let schedule = Schedule {
                minutes,
                ssh,
                pricing,
            };
            update(
                &paths,
                initial.prefs,
                &[Edit::Schedule {
                    expected,
                    value: schedule,
                }],
            )?;
            expected = schedule;
            assert_eq!(load(&paths).auto_refresh_ms, 30_000);
            update(&paths, initial.prefs, &[Edit::Locale(true)])?;
            let reopened = load(&paths);
            assert!(reopened.prefs.english && !reopened.prefs.damaged);
            assert_eq!(reopened.schedule, schedule);
            let saved: Value = serde_json::from_slice(&fs::read(&file)?)?;
            assert_eq!(saved["schedule_minutes"], minutes.unwrap_or(0));
            assert_eq!(saved["schedule_ssh"], ssh);
            assert_eq!(saved["schedule_pricing"], pricing);
            assert_eq!(saved["future"], 42);
        }
        let original = fs::read(&file)?;
        let invalid = Schedule {
            minutes: Some(0),
            ..Schedule::default()
        };
        let edit = Edit::Schedule {
            expected,
            value: invalid,
        };
        assert!(update(&paths, initial.prefs, &[edit]).is_err());
        assert_eq!(fs::read(file)?, original);
        Ok(())
    }

    #[test]
    fn legacy_language_writes_keep_follow_but_a_changed_theme_takes_precedence()
    -> anyhow::Result<()> {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        let mut selected = load(&paths).prefs;
        selected.follow_system = true;
        selected.system_changed(true);
        save_appearance(&paths, selected)?;
        let mut legacy: Value = serde_json::from_slice(&fs::read(&file)?)?;
        assert_eq!(legacy["theme"], "light");
        legacy["locale"] = json!("en");
        fs::write(&file, serde_json::to_vec(&legacy)?)?;
        let mut reopened = load(&paths).prefs;
        assert!(reopened.english && reopened.follow_system);
        reopened.system_changed(false);
        assert!(!reopened.light);
        reopened.toggle_theme();
        reopened.system_changed(false);
        assert!(reopened.light && !reopened.follow_system);
        legacy["theme"] = json!("dark");
        fs::write(&file, serde_json::to_vec(&legacy)?)?;
        let mut manual = load(&paths).prefs;
        manual.system_changed(true);
        assert!(!manual.light && !manual.follow_system && !manual.damaged);
        manual.follow_system = true;
        manual.system_changed(true);
        assert!(manual.light);
        Ok(())
    }

    #[test]
    fn simultaneous_changes_merge_fields_and_filters_never_reset_the_timer() -> anyhow::Result<()> {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        fs::write(
            &file,
            r#"{"theme":"light","future":12345678901234567890123456789}"#,
        )?;
        let barrier = &std::sync::Barrier::new(3);
        let shared = &paths;
        std::thread::scope(|s| {
            let workers = [
                Edit::Locale(true),
                Edit::Backdrop(super::Backdrop::Solid),
                Edit::Refresh(60_000),
            ]
            .map(|change| {
                s.spawn(move || {
                    barrier.wait();
                    update(shared, Preferences::default(), &[change])
                })
            });
            for worker in workers {
                worker.join().unwrap().unwrap();
            }
        });
        update(
            &paths,
            Preferences::default(),
            &[Edit::Filters(Scope::default())],
        )?;
        let profile = load(&paths);
        assert!(
            profile.prefs.light
                && profile.prefs.english
                && profile.prefs.backdrop == super::Backdrop::Solid
        );
        assert_eq!(profile.auto_refresh_ms, 60_000);
        assert!(fs::read_to_string(file)?.contains("12345678901234567890123456789"));
        Ok(())
    }

    #[test]
    fn reading_edits_merge_one_at_a_time_even_when_the_family_is_missing() -> Result<()> {
        use super::{Density, Reading};
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        fs::write(&file, br#"{"future":42,"locale":"en"}"#)?;
        let initial = load(&paths);
        let mut expected = initial.reading.clone();
        assert_eq!(
            expected,
            Reading {
                family: "Segoe UI".into(),
                number_font: None,
                text_size: 14,
                ui_scale: 100,
                density: Density::Standard,
            }
        );
        let stale = initial.prefs;
        for (edit, next) in [
            (
                Edit::FontFamily("Unavailable Fixture".into()),
                ("Unavailable Fixture", 14, 100, Density::Standard),
            ),
            (
                Edit::TextSize(18),
                ("Unavailable Fixture", 18, 100, Density::Standard),
            ),
            (
                Edit::Density(Density::Relaxed),
                ("Unavailable Fixture", 18, 100, Density::Relaxed),
            ),
            (
                Edit::UiScale(150),
                ("Unavailable Fixture", 18, 150, Density::Relaxed),
            ),
            (
                Edit::UiScale(80),
                ("Unavailable Fixture", 18, 80, Density::Relaxed),
            ),
            (
                Edit::TextSize(12),
                ("Unavailable Fixture", 12, 80, Density::Relaxed),
            ),
            (
                Edit::Density(Density::Compact),
                ("Unavailable Fixture", 12, 80, Density::Compact),
            ),
        ] {
            update(&paths, stale, &[edit])?;
            let current = load(&paths);
            assert!(current.prefs.english && !current.prefs.damaged);
            expected.family = next.0.into();
            expected.text_size = next.1;
            expected.ui_scale = next.2;
            expected.density = next.3;
            assert_eq!(current.reading, expected);
        }
        let before = fs::read(&file)?;
        for invalid in [
            Edit::UiScale(200),
            Edit::TextSize(0),
            Edit::FontFamily(String::new()),
        ] {
            assert!(update(&paths, stale, &[invalid]).is_err());
            assert_eq!(fs::read(&file)?, before);
        }
        update(&paths, stale, &Reading::default().edits())?;
        let restored = load(&paths);
        assert_eq!(restored, initial);
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(file)?)?["future"],
            42
        );
        Ok(())
    }

    #[test]
    fn damaged_profiles_are_read_only_even_after_a_clean_start() -> anyhow::Result<()> {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        let clean = load(&paths);
        let invalid: &[&[u8]] = &[
            b"",
            b"\xff",
            b"{",
            b"[]",
            b"null",
            br#"{"theme":null}"#,
            br#"{"follow_system_theme":"auto"}"#,
            br#"{"locale":"zh","locale":"en"}"#,
            br#"{"theme":"dark","locale":"fr"}"#,
            br#"{"auto_refresh_ms":1}"#,
            br#"{"text_size":11}"#,
            br#"{"text_size":21}"#,
            br#"{"text_size":"14"}"#,
            br#"{"surface_wash":-1}"#,
            br#"{"surface_wash":101}"#,
            br#"{"surface_wash":null}"#,
            br#"{"surface_wash":"50"}"#,
            br#"{"reduce_transparency":"true"}"#,
            br#"{"reduce_transparency":null}"#,
            br#"{"solid_cleartype":1}"#,
            br#"{"solid_cleartype":null}"#,
            br#"{"oled_black":"yes"}"#,
            br#"{"oled_black":null}"#,
            br#"{"number_font":null}"#,
            br#"{"number_font":""}"#,
            br#"{"number_font":"   "}"#,
            br#"{"number_font":"bad\nfont"}"#,
            br#"{"number_font":42}"#,
            br#"{"ui_scale":79}"#,
            br#"{"ui_scale":151}"#,
            br#"{"ui_scale":null}"#,
            br#"{"density":"tight"}"#,
            br#"{"density":1}"#,
            br#"{"font_family":true}"#,
            br#"{"font_family":"   "}"#,
            br#"{"font_family":"test\nfont"}"#,
            br#"{"window":"year"}"#,
            br#"{"range_preset":"7years"}"#,
            br#"{"filter":null}"#,
            br#"{"filter":{"project_hash":3}}"#,
            br#"{"filter":{"model":"one","model":"two"}}"#,
            br#"{"filter":{"as_of":12}}"#,
            br#"{"filter":{"since":"2026-02-30"}}"#,
            br#"{"filter":{"since":"2026-03-02","until":"2026-03-01"}}"#,
            br#"{"filter":{"source":"unrecognized"}}"#,
            br#"{"filter":{"timezone":"not/a/zone"}}"#,
            br#"{"filter":{"range":"rolling24h"}}"#,
        ];
        for &bytes in invalid {
            fs::write(&file, bytes)?;
            let prefs = load(&paths).prefs;
            assert!(prefs.damaged && !prefs.english && !prefs.light, "{bytes:?}");
            assert!(
                save(&paths, clean.clone())
                    .unwrap_err()
                    .is::<super::InvalidDocument>()
            );
            assert!(save_appearance(&paths, clean.prefs).is_err());
            assert_eq!(fs::read(&file)?, bytes);
        }
        Ok(())
    }

    #[test]
    fn a_solid_window_survives_language_changes_and_older_profiles_allow_mica() -> anyhow::Result<()>
    {
        use super::Backdrop;
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = paths.root_dir.join("desktop.json");
        for variant in Backdrop::ALL {
            assert_eq!(Backdrop::from_wire(variant.key()), Some(variant));
        }
        for (value, expected) in [
            (r#"{}"#, Backdrop::Mica),
            (r#"{"backdrop":"auto"}"#, Backdrop::Mica),
            (r#"{"backdrop":"mica"}"#, Backdrop::Mica),
            (r#"{"backdrop":"mica_alt"}"#, Backdrop::MicaAlt),
            (r#"{"backdrop":"acrylic"}"#, Backdrop::Acrylic),
            (r#"{"backdrop":"solid"}"#, Backdrop::Solid),
        ] {
            fs::write(&file, value)?;
            let mut prefs = load(&paths).prefs;
            assert_eq!(prefs.backdrop, expected);
            prefs.english = true;
            save_appearance(&paths, prefs)?;
            assert_eq!(load(&paths).prefs, prefs);
        }
        Ok(())
    }

    #[test]
    fn extended_appearance_oled_and_typography_round_trip_without_losing_anchors()
    -> anyhow::Result<()> {
        use super::{Backdrop, DEFAULT_SURFACE_WASH, Reading};
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        fs::write(&file, r#"{"backdrop":"auto","future":99}"#)?;
        let initial = load(&paths);
        assert_eq!(initial.prefs.backdrop, Backdrop::Mica);
        assert_eq!(initial.prefs.surface_wash, DEFAULT_SURFACE_WASH);

        update(
            &paths,
            initial.prefs,
            &[
                Edit::Backdrop(Backdrop::Acrylic),
                Edit::SurfaceWash(0),
                Edit::ReduceTransparency(true),
                Edit::SolidClearType(true),
                Edit::Theme {
                    light: false,
                    follow: false,
                    oled: true,
                },
                Edit::TextSize(19),
                Edit::NumberFont(Some("Consolas".into())),
            ],
        )?;
        let saved: Value = serde_json::from_slice(&fs::read(&file)?)?;
        assert_eq!(saved["theme"], "dark");
        assert!(saved.get("follow_system_theme").is_none());
        assert_eq!(saved["oled_black"], true);
        assert_eq!(saved["backdrop"], "acrylic");
        assert_eq!(saved["surface_wash"], 0);
        assert_eq!(saved["reduce_transparency"], true);
        assert_eq!(saved["solid_cleartype"], true);
        assert_eq!(saved["text_size"], 19);
        assert_eq!(saved["number_font"], "Consolas");
        assert_eq!(saved["future"], 99);

        let mut loaded = load(&paths);
        assert!(loaded.prefs.oled && !loaded.prefs.light && !loaded.prefs.follow_system);
        assert_eq!(loaded.prefs.backdrop, Backdrop::Acrylic);
        assert_eq!(loaded.prefs.surface_wash, 0);
        assert!(loaded.prefs.reduce_transparency && loaded.prefs.solid_cleartype);
        assert_eq!(loaded.reading.text_size, 19);
        assert_eq!(loaded.reading.number_font.as_deref(), Some("Consolas"));

        // Ctrl+T from OLED Pure Black switches to Light, clearing OLED.
        loaded.prefs.toggle_theme();
        assert!(loaded.prefs.light && !loaded.prefs.oled && !loaded.prefs.follow_system);
        loaded.prefs.toggle_theme();
        assert!(!loaded.prefs.light && !loaded.prefs.oled && !loaded.prefs.follow_system);

        // Older client switching theme to light overrides oled_black on reopen.
        let mut legacy = saved.clone();
        legacy["theme"] = json!("light");
        fs::write(&file, serde_json::to_vec(&legacy)?)?;
        let reopened = load(&paths);
        assert!(reopened.prefs.light && !reopened.prefs.oled && !reopened.prefs.damaged);

        // 20 px and wash 100 are valid; resetting clears oled_black and number_font.
        update(
            &paths,
            reopened.prefs,
            &[
                Edit::SurfaceWash(100),
                Edit::TextSize(20),
                Edit::NumberFont(None),
            ],
        )?;
        let max = load(&paths);
        assert_eq!(max.prefs.surface_wash, 100);
        assert_eq!(max.reading.text_size, 20);
        assert_eq!(max.reading.number_font, None);
        assert!(
            serde_json::from_slice::<Value>(&fs::read(&file)?)?
                .get("number_font")
                .is_none()
        );

        let before = fs::read(&file)?;
        assert!(update(&paths, max.prefs, &[Edit::SurfaceWash(101)]).is_err());
        assert!(update(&paths, max.prefs, &[Edit::TextSize(21)]).is_err());
        assert_eq!(fs::read(&file)?, before);

        update(&paths, max.prefs, &Preferences::appearance_default_edits())?;
        let reset = load(&paths);
        assert_eq!(reset.prefs, Preferences::default());
        assert_eq!(reset.reading.text_size, 20);
        let doc: Value = serde_json::from_slice(&fs::read(&file)?)?;
        assert!(doc.get("oled_black").is_none());

        update(&paths, reset.prefs, &Reading::default().edits())?;
        assert_eq!(load(&paths).reading, Reading::default());
        Ok(())
    }

    #[test]
    fn changing_language_keeps_a_newer_backdrop_and_unrecognized_fields() -> anyhow::Result<()> {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = paths.root_dir.join("desktop.json");
        let mut language = load(&paths).prefs;
        language.english = true;
        fs::write(
            &file,
            r#"{"backdrop":"solid","future":1234567890123456789012345}"#,
        )?;
        save_appearance(&paths, language)?;
        let current = load(&paths).prefs;
        assert!(current.backdrop == super::Backdrop::Solid && current.english && !current.damaged);
        assert!(fs::read_to_string(&file)?.contains("1234567890123456789012345"));
        let unknown = r#"{"backdrop":"other","future":1}"#;
        fs::write(&file, unknown)?;
        assert!(load(&paths).prefs.damaged);
        assert!(save_appearance(&paths, language).is_err());
        assert_eq!(fs::read_to_string(file)?, unknown);
        Ok(())
    }

    #[test]
    fn first_save_and_older_profiles_keep_the_shared_format() -> anyhow::Result<()> {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().join("profile"))?;
        let file = paths.root_dir.join("desktop.json");
        let profile = load(&paths);
        assert_eq!(profile, Profile::default());
        assert!(!paths.root_dir.exists());
        save(&paths, profile)?;
        let fresh = json!({
            "theme": "dark", "locale": "zh", "filter": {}, "auto_refresh_ms": 0,
            "window": "all", "range_preset": "all"
        });
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(&file)?)?, fresh);

        fs::write(&file, br#"{"locale":"en","filter":{"host_id":"desk"}}"#)?;
        let mut profile = load(&paths);
        let prefs = profile.prefs;
        assert!(prefs.english && !prefs.light && !prefs.damaged);
        assert_eq!(profile.scope.host_id, "desk");
        profile.prefs.light = true;
        save(&paths, profile.clone())?;
        let upgraded = json!({
            "theme": "light", "locale": "en", "filter": {"host_id": "desk"},
            "auto_refresh_ms": 0, "window": "all", "range_preset": "all"
        });
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(file)?)?, upgraded);
        assert_eq!(load(&paths), profile);
        Ok(())
    }

    #[test]
    fn replacement_keeps_the_previous_reader_and_large_unknown_ids_intact() -> anyhow::Result<()> {
        use std::io::Read;

        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        let original = r#"{"theme":"light","future_id":123456789012345678901234567890}"#;
        fs::write(&file, original)?;
        let mut reader = fs::File::open(&file)?;
        let mut profile = load(&paths);
        let prefs = profile.prefs;
        assert!(prefs.light && !prefs.english && !prefs.damaged);
        profile.prefs.light = false;
        save(&paths, profile.clone())?;
        let mut previous = String::new();
        reader.read_to_string(&mut previous)?;
        assert_eq!(previous, original);
        assert!(fs::read_to_string(&file)?.contains("123456789012345678901234567890"));
        assert_eq!(load(&paths), profile);
        Ok(())
    }

    #[test]
    fn legacy_range_reopens_with_fresh_clock_and_persists_only_applied_fields() -> anyhow::Result<()>
    {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        fs::write(
            &file,
            r#"{
                "locale":"en","theme":"light","window":"day","auto_refresh_ms":30000,
                "range_preset":"1d","filter":{
                    "source":"codex","model":" A ","host_id":"desk","project_hash":"abc",
                    "timezone":"America/New_York","since":"2024-01-01","until":"2024-01-02",
                    "range":"rolling24h","as_of":"2024-01-03T02:00:00Z",
                    "start_at":"2024-01-01T00:00:00Z","end_at":"2024-01-02T00:00:00Z",
                    "canonical_session":"codex:old","future":{"id":123456789012345678901234567890}
                }
            }"#,
        )?;
        let mut profile = load(&paths);
        assert!(!profile.prefs.damaged && profile.prefs.english && profile.prefs.light);
        assert_eq!(profile.auto_refresh_ms, 30_000);
        assert_eq!(profile.scope.preset, "1d");
        assert!(profile.scope.since.is_empty() && profile.scope.until.is_empty());
        let cutoff = "2026-03-09T03:30:00Z".parse()?;
        let selected = profile.scope.resolve(cutoff)?;
        assert_eq!(selected.window.as_of(), Some(cutoff));
        assert_eq!(selected.window.rolling_bounds(), None);
        assert_eq!(selected.filter.since, Some("2026-03-07".parse()?));
        assert_eq!(selected.filter.until, Some("2026-03-08".parse()?));
        assert_eq!(selected.filter.source, Some(llmusage::SourceKind::Codex));
        assert_eq!(selected.filter.model.as_deref(), Some("A"));
        assert_eq!(selected.filter.host_id.as_deref(), Some("desk"));
        assert_eq!(selected.filter.project_hash.as_deref(), Some("abc"));

        profile.scope.preset = "custom".into();
        profile.scope.since = "2026-02-20".into();
        profile.scope.until = "2026-03-02".into();
        profile.auto_refresh_ms = 60_000;
        save(&paths, profile.clone())?;
        let saved = fs::read_to_string(&file)?;
        assert!(saved.contains("123456789012345678901234567890"));
        let dto: Value = serde_json::from_str(&saved)?;
        assert_eq!(dto["window"], "week");
        assert_eq!(dto["range_preset"], "custom");
        assert_eq!(dto["filter"]["until"], "2026-03-02");
        for key in ["range", "as_of", "canonical_session", "start_at", "end_at"] {
            assert!(dto["filter"].get(key).is_none(), "{key}");
        }
        assert_eq!(load(&paths), profile);

        profile.scope = Scope {
            preset: "rolling24h".into(),
            ..Scope::default()
        };
        profile.auto_refresh_ms = 0;
        save(&paths, profile.clone())?;
        let saved = fs::read_to_string(&file)?;
        assert!(saved.contains("123456789012345678901234567890"));
        let dto: Value = serde_json::from_str(&saved)?;
        assert_eq!(dto["window"], "day");
        assert_eq!(dto["range_preset"], "rolling24h");
        assert_eq!(dto["filter"].as_object().unwrap().len(), 1);
        assert!(dto["filter"]["future"]["id"].is_number());
        assert_eq!(load(&paths), profile);
        Ok(())
    }

    #[test]
    fn invalid_updates_and_damaged_sessions_cannot_replace_a_good_profile() -> anyhow::Result<()> {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        fs::write(&file, b"invalid")?;
        let damaged = load(&paths);
        let original = br#"{"locale":"en","theme":"light"}"#;
        fs::write(&file, original)?;
        assert!(save_appearance(&paths, damaged.prefs).is_err());
        assert!(save(&paths, damaged).is_err());
        let mut profile = load(&paths);
        profile.auto_refresh_ms = 10;
        assert!(save(&paths, profile.clone()).is_err());
        profile.auto_refresh_ms = 0;
        profile.scope.preset = "custom".into();
        profile.scope.since = "2026-02-29".into();
        assert!(save(&paths, profile).is_err());
        assert_eq!(fs::read(file)?, original);
        Ok(())
    }

    #[test]
    fn interrupted_save_recovers_before_merging_an_appearance_change() -> anyhow::Result<()> {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        // A replacement landed but the writer never committed it.
        fs::write(&file, br#"{"range_preset":"today"}"#)?;
        fs::write(
            home.path().join(".desktop.json.llmusage-recovery"),
            br#"{"range_preset":"30d","view":{"future":7}}"#,
        )?;
        fs::write(
            home.path().join(".desktop.json.llmusage-pending"),
            b"present\n",
        )?;
        let profile = load(&paths);
        assert_eq!(profile.scope.preset, "30d");
        save_appearance(
            &paths,
            Preferences {
                light: true,
                ..profile.prefs
            },
        )?;
        let dto: Value = serde_json::from_slice(&fs::read(file)?)?;
        assert_eq!(dto["theme"], "light");
        assert_eq!(dto["range_preset"], "30d");
        assert_eq!(dto["window"], "month");
        assert_eq!(dto["view"], json!({"future": 7}));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn blocked_windows_replacement_leaves_the_original_readable() -> anyhow::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;

        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        let original = br#"{"locale":"en","range_preset":"today"}"#;
        fs::write(&file, original)?;
        // An ordinary reader that does not share delete prevents ReplaceFileW.
        let reader = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)?;
        assert!(
            !save(&paths, Profile::default())
                .unwrap_err()
                .is::<super::InvalidDocument>()
        );
        assert_eq!(fs::read(&file)?, original);
        drop(reader);
        assert_eq!(load(&paths).scope.preset, "today");
        save(&paths, Profile::default())?;
        assert_eq!(load(&paths), Profile::default());
        Ok(())
    }

    #[test]
    fn switching_language_and_theme_preserves_the_latest_desktop_filters() -> anyhow::Result<()> {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        let mut document = json!({
            "locale": "en", "theme": "light", "auto_refresh_ms": 30000,
            "window": "week", "range_preset": "7d",
            "filter": {"source": "codex", "timezone": "Asia/Shanghai", "model": null,
                       "future": [true, "custom"]},
            "layout": {"sidebar": 240},
            "page": 4, "cursor": "next", "hide_email": false,
            "session_id": "temporary"
        });
        fs::write(&file, serde_json::to_vec(&document)?)?;
        let prefs = load(&paths).prefs;
        assert!(prefs.english && prefs.light && !prefs.damaged);

        document["filter"]["model"] = json!("updated");
        fs::write(&file, serde_json::to_vec(&document)?)?;
        save_appearance(
            &paths,
            Preferences {
                english: false,
                light: false,
                ..prefs
            },
        )?;
        document["locale"] = json!("zh");
        document["theme"] = json!("dark");
        for key in ["page", "cursor", "hide_email", "session_id"] {
            document.as_object_mut().unwrap().remove(key);
        }
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(file)?)?, document);
        Ok(())
    }
}
