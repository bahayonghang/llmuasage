use super::{AppPaths, Cancel, DateTime, LoadError, Reader, Scope, Utc};
use llmusage::query::{
    ActivityPayload, ModelComparePayload, OptimizePayload, StatisticsSummary, ToolsPayload,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    Activity,
    Tools,
    Suggestions,
    Compare,
    Coverage,
}

#[derive(Debug)]
pub(crate) enum Report {
    Activity(ActivityPayload),
    Tools(ToolsPayload),
    Suggestions(OptimizePayload),
    Compare(Box<ModelComparePayload>, [bool; 2]),
    Coverage(StatisticsSummary),
}

#[derive(Debug)]
pub(crate) struct Snapshot {
    pub revision: String,
    pub timezone: String,
    // A failed query can still prove that previously displayed peers expired.
    // Failures before or outside the revision fence are returned separately.
    pub report: Result<Report, LoadError>,
}

impl Reader {
    pub(crate) fn behavior(
        &self,
        paths: &AppPaths,
        scope: &Scope,
        cutoff: DateTime<Utc>,
        section: Section,
        cancel: &Cancel,
    ) -> Result<Snapshot, LoadError> {
        let scope = scope.clone();
        self.read_projection(paths, cancel, move |read| {
            let resolved = scope.resolve(cutoff).map_err(|_| LoadError::Failed)?;
            let dashboard = read.dashboard(resolved.window)?;
            let filter = &resolved.filter;
            let report = section.query(&dashboard, filter, read.task);
            Ok(Snapshot {
                revision: read.revision.to_owned(),
                timezone: resolved.timezone,
                report,
            })
        })
    }
}

impl Section {
    fn query(
        self,
        dashboard: &llmusage::Dashboard,
        filter: &llmusage::QueryFilter,
        task: &super::Task,
    ) -> Result<Report, LoadError> {
        Ok(match self {
            Section::Activity => Report::Activity(dashboard.activity_breakdown(filter)?),
            Section::Tools => Report::Tools(dashboard.tool_breakdown(filter)?),
            Section::Suggestions => Report::Suggestions(dashboard.optimize(filter)?),
            Section::Compare => {
                let pair = dashboard.model_compare(filter, None, None)?;
                // Zero cache efficiency is also the query's sentinel for no input.
                // Only ask for the missing denominators when a value is ambiguous.
                let mut has_input = [true; 2];
                if let (Some(a), Some(b)) = (&pair.model_a, &pair.model_b)
                    && (a.cache_efficiency == 0.0 || b.cache_efficiency == 0.0)
                {
                    task.check()?;
                    let models = dashboard.model_breakdown(filter)?;
                    has_input = [a, b].map(|side| {
                        models.iter().any(|m| {
                            m.model == side.model
                                && (m.input_tokens > 0
                                    || m.cache_read_tokens > 0
                                    || m.cache_creation_tokens > 0)
                        })
                    });
                }
                Report::Compare(Box::new(pair), has_input)
            }
            Section::Coverage => Report::Coverage(dashboard.statistics_summary(filter)?),
        })
    }
}

#[cfg(test)]
mod tests;
