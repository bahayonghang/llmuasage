use crate::{
    model::{LoadError, Summary},
    scope::Scope,
};
use chrono::{DateTime, Utc};

#[derive(Debug, PartialEq, Eq)]
pub(in crate::workbench) enum Update {
    Discard,
    Stale(LoadError),
    Replace,
    Reuse,
}

impl Update {
    /// A later selection of the same dates is still a different request.
    /// Only an unchanged, committed snapshot can retain a completed chart.
    pub(in crate::workbench) fn plan(
        active: u64,
        received: u64,
        scope: &Scope,
        cutoff: DateTime<Utc>,
        visible: Option<&Summary>,
        result: &Result<Summary, LoadError>,
    ) -> Self {
        if active != received {
            return Self::Discard;
        }
        let next = match result {
            Err(error) => return Self::Stale(*error),
            Ok(next) if next.scope != *scope || next.cutoff != cutoff => {
                return Self::Stale(LoadError::Changed);
            }
            Ok(next) => next,
        };
        if let Some(old) = visible
            && old.revision.is_some()
            && old.revision == next.revision
            && old.timezone == next.timezone
            && old.cutoff == next.cutoff
            && old.scope == next.scope
        {
            Self::Reuse
        } else {
            Self::Replace
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Update;
    use crate::{
        model::{Cancel, LoadError, Reader},
        scope::Scope,
    };
    use llmusage::{Fixture, SeedEvent};

    #[test]
    fn overview_delayed_a_does_not_replace_a_new_a_or_its_chart() -> anyhow::Result<()> {
        let db = Fixture::new()?;
        db.seed_event(SeedEvent {
            model: "A",
            event_at: "2026-11-01T00:30:00Z",
            ..Default::default()
        })?;
        let reader = Reader::default();
        let at = "2026-11-01T01:00:00Z".parse()?;
        let scope = |name: &str| Scope {
            preset: "rolling24h".into(),
            timezone: "UTC".into(),
            model: name.to_owned(),
            ..Default::default()
        };
        let load = |name: &str| reader.summary(db.paths(), &scope(name), at, &Cancel::default());
        let first = load("A");
        let second = load("B");
        db.seed_event(SeedEvent {
            event_key: "new",
            model: "A",
            event_at: "2026-11-01T00:45:00Z",
            ..Default::default()
        })?;
        let current = load("A");
        assert_eq!(first.as_ref().unwrap().tokens, 1);
        assert_eq!(second.as_ref().unwrap().events, 0);
        assert_eq!(current.as_ref().unwrap().tokens, 2);

        // Deliver A3 before B2 and A1, then revalidate without moving the clock.
        let selected = scope("A");
        let plan = |id, old, incoming| Update::plan(3, id, &selected, at, old, incoming);
        assert_eq!(plan(3, first.as_ref().ok(), &current), Update::Replace);
        let visible = current.as_ref().ok();
        assert_eq!(plan(2, visible, &second), Update::Discard);
        assert_eq!(plan(1, visible, &first), Update::Discard);
        assert_eq!(plan(1, visible, &current), Update::Discard);
        let unchanged = load("A");
        assert_eq!(plan(3, visible, &unchanged), Update::Reuse);
        assert_eq!(
            plan(3, visible, &Err(LoadError::Timeout)),
            Update::Stale(LoadError::Timeout)
        );

        // A terminal refresh cannot inherit the unversioned, in-flight snapshot.
        let partial = reader
            .import_summary(db.paths(), selected.clone(), at, &Cancel::default())
            .unwrap();
        assert_eq!(plan(3, Some(&partial), &current), Update::Replace);
        let next = reader.summary(
            db.paths(),
            &selected,
            at + chrono::Duration::hours(1),
            &Cancel::default(),
        );
        assert_eq!(plan(3, visible, &next), Update::Stale(LoadError::Changed));
        Ok(())
    }
}
