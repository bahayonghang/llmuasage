use chrono::{DateTime, FixedOffset, Utc};
use llmusage::{
    AppPaths, ReportTimezone,
    query::{StatisticsDistribution, StatisticsMetric, StatisticsRank},
};

use super::{Budget, Cancel, LOAD_TIMEOUT, LoadError, Reader, Scope, Summary};

#[derive(Debug)]
pub(crate) struct Insights {
    pub bands: Vec<Band>,
    pub peak: u64,
    pub sources: Vec<StatisticsRank>,
    pub models: Vec<StatisticsRank>,
}

#[derive(Debug)]
pub(crate) struct Band {
    pub start: DateTime<FixedOffset>,
    pub end: DateTime<FixedOffset>,
    pub width: f32,
    // A measured zero is a real reading; an interval with no records is not.
    pub reading: Option<Reading>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Reading {
    pub total: u64,
    pub input: u64,
    pub output: u64,
}

impl Reader {
    pub(crate) fn insights(
        &self,
        paths: &AppPaths,
        scope: Scope,
        cutoff: DateTime<Utc>,
        summary: Summary,
        cancel: &Cancel,
    ) -> Result<Insights, LoadError> {
        // Equal sums do not prove equal scopes, even within a single revision.
        let revision = summary.revision.ok_or(LoadError::Changed)?;
        if scope != summary.scope || cutoff != summary.cutoff {
            return Err(LoadError::Changed);
        }
        self.read_at(
            paths,
            cancel,
            Budget::section(LOAD_TIMEOUT),
            Some(revision),
            move |read| {
                let resolved = scope.resolve(cutoff).map_err(|_| LoadError::Failed)?;
                if summary.timezone != resolved.timezone {
                    return Err(LoadError::Changed);
                }
                let dashboard = read.dashboard(resolved.window)?;
                let data = dashboard
                    .statistics_distribution(&resolved.filter, StatisticsMetric::Tokens)?;
                Insights::from_distribution(data, resolved.filter.timezone)
            },
        )
    }
}

impl Insights {
    fn from_distribution(
        data: StatisticsDistribution,
        zone: ReportTimezone,
    ) -> Result<Self, LoadError> {
        let periods = data.periods;
        // The summary was nonempty. Never represent a missing distribution as
        // a zero series, including when the database changes between reads.
        let first = periods.first().ok_or(LoadError::Changed)?.start_at;
        let last = periods.last().unwrap().end_at;
        let span = (last - first).as_seconds_f64();
        let local = |time: DateTime<Utc>| match zone {
            ReportTimezone::Iana(zone) => time.with_timezone(&zone).fixed_offset(),
            ReportTimezone::Fixed(offset) => time.with_timezone(&offset),
            ReportTimezone::Utc => time.fixed_offset(),
            ReportTimezone::Local => unreachable!("Scope resolves the local time zone"),
        };
        let mut bands = Vec::with_capacity(periods.len());
        let mut push = |start: DateTime<Utc>, end: DateTime<Utc>, reading| {
            bands.push(Band {
                start: local(start),
                end: local(end),
                width: ((end - start).as_seconds_f64() / span) as f32,
                reading,
            });
        };
        let mut peak = 0;
        let count = |n| u64::try_from(n).map_err(|_| LoadError::Failed);
        let mut cursor = first;
        for period in periods {
            if cursor < period.start_at {
                push(cursor, period.start_at, None);
            }
            let reading = Reading {
                total: count(period.metrics.total_tokens)?,
                input: count(period.input_tokens)?,
                output: count(period.output_tokens)?,
            };
            peak = peak
                .max(reading.total)
                .max(reading.input)
                .max(reading.output);
            push(period.start_at, period.end_at, Some(reading));
            cursor = period.end_at;
        }
        Ok(Self {
            bands,
            peak,
            sources: data.sources,
            models: data.models,
        })
    }
}

#[cfg(test)]
mod tests;
