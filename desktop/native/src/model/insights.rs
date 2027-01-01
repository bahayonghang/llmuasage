use chrono::{DateTime, FixedOffset, Utc};
use llmusage::{
    AppPaths, ReportTimezone,
    query::{
        StatisticsMetric, StatisticsRank, StatisticsTrend, TrendGranularity, TrendOption, TrendUnit,
    },
};

use super::{Budget, Cancel, LOAD_TIMEOUT, LoadError, Reader, Scope, Summary};

#[derive(Debug)]
pub(crate) struct Insights {
    /// The unit in use. It can differ from the request, and is `None` when an
    /// open range has no matching records.
    pub unit: Option<TrendUnit>,
    pub options: [TrendOption; 4],
    pub bands: Vec<Band>,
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

/// What the height of a bar stands for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Basis {
    #[default]
    Composition,
    InputOutput,
}

impl Reading {
    /// Cache and other. Zero when the parts already exceed the recorded total.
    pub fn other(self) -> u64 {
        self.total.saturating_sub(self.input + self.output)
    }

    /// Input and output beyond the recorded total of this whole period.
    pub fn excess(self) -> u64 {
        (self.input + self.output).saturating_sub(self.total)
    }

    /// The stack from the baseline up. Its sum is the height of the bar.
    pub fn parts(self, basis: Basis) -> [u64; 3] {
        let other = match basis {
            Basis::Composition => self.other(),
            Basis::InputOutput => 0,
        };
        [other, self.input, self.output]
    }
}

impl Reader {
    pub(crate) fn insights(
        &self,
        paths: &AppPaths,
        scope: Scope,
        cutoff: DateTime<Utc>,
        granularity: TrendGranularity,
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
                let data = dashboard.statistics_trend(
                    &resolved.filter,
                    StatisticsMetric::Tokens,
                    granularity,
                )?;
                // Never present missing periods as an empty or zero series.
                if data.distribution.periods.is_empty() && summary.events > 0 {
                    return Err(LoadError::Changed);
                }
                Insights::from_trend(data, resolved.filter.timezone)
            },
        )
    }
}

impl Insights {
    /// The top of the value axis.
    pub fn peak(&self, basis: Basis) -> u64 {
        self.bands
            .iter()
            .filter_map(|band| band.reading)
            .map(|reading| reading.parts(basis).iter().sum())
            .max()
            .unwrap_or(0)
    }

    fn from_trend(trend: StatisticsTrend, zone: ReportTimezone) -> Result<Self, LoadError> {
        let (unit, options, data) = (trend.unit, trend.options, trend.distribution);
        let periods = data.periods;
        let (Some(first), Some(last)) = (periods.first(), periods.last()) else {
            return Ok(Self {
                unit,
                options,
                bands: Vec::new(),
                sources: data.sources,
                models: data.models,
            });
        };
        let (first, last) = (first.start_at, last.end_at);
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
            push(period.start_at, period.end_at, Some(reading));
            cursor = period.end_at;
        }
        Ok(Self {
            unit,
            options,
            bands,
            sources: data.sources,
            models: data.models,
        })
    }
}

#[cfg(test)]
mod tests;
