use std::{collections::BTreeMap, fmt, fs, io::ErrorKind, path::Path};

use anyhow::{Result, ensure};
use chrono::NaiveDate;
use llmusage::{
    AppPaths, ReportTimezone, SourceKind, integrations::write_file_atomic, query::StatisticsWindow,
};
use serde::de::{Deserialize, Deserializer, Error, MapAccess, Visitor};
use serde_json::value::RawValue;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub english: bool,
    pub light: bool,
    pub damaged: bool,
}

// Keep unowned values verbatim, including nested filters and large numeric IDs.
// A normal map deserializer would silently discard duplicate keys on save.
type Document<'a> = BTreeMap<String, &'a RawValue>;

struct UniqueFields;

impl<'de> Visitor<'de> for UniqueFields {
    type Value = Document<'de>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a preferences object")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut fields = BTreeMap::new();
        while let Some((name, value)) = map.next_entry()? {
            if fields.insert(name, value).is_some() {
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

fn field<'a, T: Deserialize<'a>>(document: &Document<'a>, key: &str) -> Result<Option<T>> {
    document
        .get(key)
        .map(|&raw| serde_json::from_str(raw.get()))
        .transpose()
        .map_err(Into::into)
}

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

// Match the legacy DTO's accepted filters without rewriting or applying them.
fn validate_filter(filter: &Document<'_>) -> Result<()> {
    let text = |key| field::<Option<String>>(filter, key).map(Option::flatten);
    for key in [
        "start_at",
        "end_at",
        "canonical_session",
        "model",
        "project_hash",
        "host_id",
    ] {
        text(key)?;
    }
    let nonempty =
        |key| -> Result<Option<String>> { Ok(text(key)?.filter(|value| !value.trim().is_empty())) };
    if let Some(source) = nonempty("source")? {
        ensure!(
            SourceKind::parse_id(source.trim()).is_some(),
            "invalid source"
        );
    }
    if let Some(zone) = nonempty("timezone")? {
        let zone = zone.trim();
        ensure!(
            zone.eq_ignore_ascii_case("utc")
                || zone.eq_ignore_ascii_case("local")
                || zone == "Z"
                || zone.parse().map(ReportTimezone::Iana).is_ok(),
            "invalid timezone"
        );
    }
    let date = |key| -> Result<Option<NaiveDate>> {
        Ok(nonempty(key)?
            .map(|value| NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d"))
            .transpose()?)
    };
    if let (Some(since), Some(until)) = (date("since")?, date("until")?) {
        ensure!(since <= until, "invalid date range");
    }
    let range = text("range")?;
    let as_of = text("as_of")?;
    if range.is_some() {
        StatisticsWindow::parse(range.as_deref(), as_of.as_deref()).map_err(anyhow::Error::msg)?;
    }
    Ok(())
}

fn decode(document: &Document<'_>) -> Result<Preferences> {
    let locale = field::<String>(document, "locale")?;
    let theme = field::<String>(document, "theme")?;
    ensure!(matches!(locale.as_deref(), None | Some("zh" | "en")));
    ensure!(matches!(theme.as_deref(), None | Some("dark" | "light")));
    ensure!(matches!(
        field::<u64>(document, "auto_refresh_ms")?,
        None | Some(0 | 30_000 | 60_000)
    ));
    if let Some(window) = field::<String>(document, "window")? {
        ensure!(matches!(window.trim(), "day" | "week" | "month" | "all"));
    }
    if let Some(range) = field::<String>(document, "range_preset")? {
        ensure!(matches!(
            range.as_str(),
            "today" | "rolling24h" | "1d" | "7d" | "30d" | "all" | "custom"
        ));
    }
    if let Some(raw) = document.get("filter") {
        validate_filter(&object(raw.get().as_bytes())?)?;
    }
    Ok(Preferences {
        english: locale.as_deref() == Some("en"),
        light: theme.as_deref() == Some("light"),
        damaged: false,
    })
}

pub fn load(paths: &AppPaths) -> Preferences {
    read(&paths.root_dir.join("desktop.json"))
        .and_then(|bytes| decode(&object(bytes.as_deref().unwrap_or(b"{}"))?))
        .unwrap_or(Preferences {
            damaged: true,
            ..Preferences::default()
        })
}

pub fn save(paths: &AppPaths, prefs: Preferences) -> Result<()> {
    ensure!(!prefs.damaged, "cannot save damaged desktop preferences");
    let path = paths.root_dir.join("desktop.json");
    let bytes = read(&path)?;
    let mut document = object(bytes.as_deref().unwrap_or(b"{}"))?;
    decode(&document)?;
    let locale = if prefs.english { r#""en""# } else { r#""zh""# };
    let theme = if prefs.light {
        r#""light""#
    } else {
        r#""dark""#
    };
    document.insert("locale".into(), serde_json::from_str(locale)?);
    document.insert("theme".into(), serde_json::from_str(theme)?);
    // Older profiles may omit keys that the Tauri PrefsDto requires on rollback.
    for (key, default) in [
        ("auto_refresh_ms", "0"),
        ("filter", "{}"),
        ("window", r#""all""#),
        ("range_preset", r#""all""#),
    ] {
        if !document.contains_key(key) {
            document.insert(key.into(), serde_json::from_str(default)?);
        }
    }
    write_file_atomic(&path, serde_json::to_vec_pretty(&document)?)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use llmusage::AppPaths;
    use serde_json::{Value, json};
    use tempfile::tempdir;

    use super::{Preferences, load, save};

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
            br#"{"locale":"zh","locale":"en"}"#,
            br#"{"theme":"dark","locale":"fr"}"#,
            br#"{"auto_refresh_ms":1}"#,
            br#"{"window":"year"}"#,
            br#"{"range_preset":"7years"}"#,
            br#"{"filter":null}"#,
            br#"{"filter":{"project_hash":3}}"#,
            br#"{"filter":{"since":"2026-02-30"}}"#,
            br#"{"filter":{"since":"2026-03-02","until":"2026-03-01"}}"#,
            br#"{"filter":{"source":"unrecognized"}}"#,
            br#"{"filter":{"timezone":"not/a/zone"}}"#,
            br#"{"filter":{"range":"rolling24h"}}"#,
        ];
        for &bytes in invalid {
            fs::write(&file, bytes)?;
            let prefs = load(&paths);
            assert!(prefs.damaged && !prefs.english && !prefs.light, "{bytes:?}");
            assert!(save(&paths, clean).is_err());
            assert_eq!(fs::read(&file)?, bytes);
        }
        Ok(())
    }

    #[test]
    fn first_save_and_older_profiles_produce_complete_tauri_preferences() -> anyhow::Result<()> {
        let home = tempdir()?;
        let paths = AppPaths::with_root(home.path().join("profile"))?;
        let file = paths.root_dir.join("desktop.json");
        let prefs = load(&paths);
        assert!(!prefs.english && !prefs.light && !prefs.damaged);
        assert!(!paths.root_dir.exists());
        save(&paths, prefs)?;
        let fresh = json!({
            "theme": "dark", "locale": "zh", "filter": {}, "auto_refresh_ms": 0,
            "window": "all", "range_preset": "all"
        });
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(&file)?)?, fresh);

        fs::write(&file, br#"{"locale":"en","filter":{"host_id":"desk"}}"#)?;
        let mut prefs = load(&paths);
        assert!(prefs.english && !prefs.light && !prefs.damaged);
        prefs.light = true;
        save(&paths, prefs)?;
        let upgraded = json!({
            "theme": "light", "locale": "en", "filter": {"host_id": "desk"},
            "auto_refresh_ms": 0, "window": "all", "range_preset": "all"
        });
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(file)?)?, upgraded);
        assert_eq!(load(&paths), prefs);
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
        let mut prefs = load(&paths);
        assert!(prefs.light && !prefs.english && !prefs.damaged);
        prefs.light = false;
        save(&paths, prefs)?;
        let mut previous = String::new();
        reader.read_to_string(&mut previous)?;
        assert_eq!(previous, original);
        assert!(fs::read_to_string(&file)?.contains("123456789012345678901234567890"));
        assert_eq!(load(&paths), prefs);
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
            "layout": {"sidebar": 240}
        });
        fs::write(&file, serde_json::to_vec(&document)?)?;
        let prefs = load(&paths);
        assert!(prefs.english && prefs.light && !prefs.damaged);

        document["filter"]["model"] = json!("updated");
        fs::write(&file, serde_json::to_vec(&document)?)?;
        save(
            &paths,
            Preferences {
                english: false,
                light: false,
                ..prefs
            },
        )?;
        document["locale"] = json!("zh");
        document["theme"] = json!("dark");
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(file)?)?, document);
        Ok(())
    }
}
