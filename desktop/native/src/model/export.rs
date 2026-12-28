use std::{fmt::Write, time::Instant};

use chrono::{DateTime, NaiveDate, Utc};
use llmusage::{
    AppPaths, Dashboard,
    query::{TopSessionsQuery, TopSessionsSort},
};

use super::{Budget, Cancel, LOAD_TIMEOUT, LoadError, Read, Reader};
use crate::scope::{Resolved, Scope};

/// The preview and its exact bytes share one validated read. The desktop
/// retains integer counts until the legacy CSV serialization boundary.
pub(crate) struct CsvReport {
    pub bytes: Vec<u8>,
    pub revision: String,
    pub since: Option<NaiveDate>,
    pub until: Option<NaiveDate>,
    pub timezone: String,
    pub tokens: u64,
    pub priced: u64,
    pub events: u64,
    pub cost: Option<f64>,
}

impl Reader {
    pub(crate) fn export_csv(
        &self,
        paths: &AppPaths,
        scope: &Scope,
        cutoff: DateTime<Utc>,
        sort: TopSessionsSort,
        english: bool,
        cancel: &Cancel,
    ) -> Result<CsvReport, LoadError> {
        let scope = scope.clone();
        let budget = Budget::foreground(LOAD_TIMEOUT);
        self.project(paths, cancel, budget, move |read| {
            let resolved = scope.resolve(cutoff).map_err(|_| LoadError::Failed)?;
            let db = read.dashboard(resolved.window)?;
            let totals = Totals::load(read, &db, &scope, cutoff, &resolved)?;
            let filter = resolved.filter;
            let (since, until) = (filter.since, filter.until);
            let mut csv = totals.csv(english);

            read.task.check()?;
            csv.push_str(if english {
                "\r\n\r\nDaily token usage\r\nDate,Token usage,Estimated cost"
            } else {
                "\r\n\r\n每日 Token 用量\r\n日期,Token 用量,估算成本"
            });
            for day in db.trends_daily(&filter)? {
                row(&mut csv, &day.date, day.total_tokens);
                number(&mut csv, day.cost_with_cache_usd);
            }

            read.task.check()?;
            csv.push_str(if english {
                "\r\n\r\nProjects\r\nProject,Token usage,Estimated cost"
            } else {
                "\r\n\r\n项目\r\n项目,Token 用量,估算成本"
            });
            for project in db.project_breakdown(&filter)? {
                row(&mut csv, &project.project_label, project.total_tokens);
                number(&mut csv, project.total_cost_usd);
            }

            read.task.check()?;
            csv.push_str(if english {
                "\r\n\r\nModels\r\nModel,Token usage,Estimated cost"
            } else {
                "\r\n\r\n模型\r\n模型,Token 用量,估算成本"
            });
            for model in db.model_breakdown(&filter)? {
                row(&mut csv, &model.model, model.total_tokens);
                number(&mut csv, model.cost_with_cache_usd);
            }

            read.task.check()?;
            csv.push_str(if english {
                "\r\n\r\nSources\r\nSource,Token usage"
            } else {
                "\r\n\r\n来源\r\n来源,Token 用量"
            });
            for source in db.source_breakdown(&filter)? {
                row(&mut csv, &source.source, source.total_tokens);
            }

            read.task.check()?;
            csv.push_str(if english {
                "\r\n\r\nHighest-usage sessions\r\nSession,Token usage,Active minutes,Estimated cost"
            } else {
                "\r\n\r\n高用量会话\r\n会话,Token 用量,活跃分钟,估算成本"
            });
            // ranked_sessions is for the screen: it changes both identity and cost coverage.
            for session in db.top_sessions(&TopSessionsQuery {
                filter,
                sort,
                limit: 10,
            })? {
                let label = session
                    .session_label
                    .as_deref()
                    .filter(|label| !label.is_empty())
                    .unwrap_or(&session.session_id);
                row(&mut csv, label, session.total_tokens);
                number(&mut csv, session.active_minutes as f64);
                number(&mut csv, session.cost_usd);
            }
            Ok(CsvReport {
                bytes: csv.into_bytes(),
                revision: read.revision.to_owned(),
                since,
                until,
                timezone: resolved.timezone,
                tokens: totals.tokens,
                priced: totals.priced,
                events: totals.requests,
                cost: totals.cost,
            })
        })
    }
}

struct Totals {
    sessions: f64,
    requests: u64,
    tokens: u64,
    priced: u64,
    cost: Option<f64>,
    days: f64,
    share: Option<f64>,
}

impl Totals {
    fn load(
        read: &Read<'_>,
        db: &Dashboard,
        scope: &Scope,
        cutoff: DateTime<Utc>,
        resolved: &Resolved,
    ) -> Result<Self, LoadError> {
        let mut cache = read.state.summaries.lock().map_err(|_| LoadError::Failed)?;
        if let (Some(s), _) = cache.lookup(
            read.revision,
            scope,
            cutoff,
            &resolved.timezone,
            Instant::now(),
        ) {
            return Ok(Self {
                sessions: s.sessions as f64,
                requests: s.events,
                tokens: s.tokens,
                priced: s.priced,
                cost: s.cost,
                days: s.active_days as f64,
                share: s.cache_read_share,
            });
        }
        drop(cache);
        let s = db.statistics_summary(&resolved.filter)?;
        Ok(Self {
            sessions: s.session_count as f64,
            requests: s.event_count as u64,
            tokens: s.total_tokens as u64,
            priced: s.priced_records as u64,
            cost: s.cost_usd,
            days: s.active_days as f64,
            share: s.cache_read_share,
        })
    }

    fn csv(&self, english: bool) -> String {
        let mut csv = String::from(if english {
            "\u{feff}Summary\r\nMetric,Value"
        } else {
            "\u{feff}汇总\r\n指标,值"
        });
        for (en, zh, value) in [
            ("Sessions", "会话数", self.sessions),
            ("Requests", "请求数", self.requests as f64),
            ("Token usage", "Token 用量", self.tokens as f64),
            (
                "Estimated cost",
                "估算成本",
                self.cost
                    .filter(|cost| cost.is_finite())
                    .unwrap_or_default(),
            ),
            ("Active days", "活跃天数", self.days),
        ] {
            csv.push_str("\r\n");
            csv.push_str(if english { en } else { zh });
            number(&mut csv, value);
        }
        csv.push_str(if english {
            "\r\nCache-read share,"
        } else {
            "\r\n缓存读取占比,"
        });
        let mut percent = self.share.unwrap_or_default() * 100.;
        if percent < 0. {
            csv.push('\'');
        }
        // Of the binary-exact halfway cases (.25 and .75), only .25 rounds
        // down with ties-to-even. JavaScript toFixed(1) rounds both away from zero.
        if percent.fract().abs() == 0.25 {
            percent = percent.abs().next_up().copysign(percent);
        }
        write!(csv, "{percent:.1}%").unwrap();
        csv
    }
}

fn row(csv: &mut String, label: &str, tokens: i64) {
    csv.push_str("\r\n");
    let quote = label.contains([',', '"', '\r', '\n']);
    if quote {
        csv.push('"');
    }
    if label.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']) {
        csv.push('\'');
    }
    if quote {
        for part in label.split_inclusive('"') {
            csv.push_str(part);
            if part.ends_with('"') {
                csv.push('"');
            }
        }
        csv.push('"');
    } else {
        csv.push_str(label);
    }
    number(csv, tokens as f64);
}

fn number(csv: &mut String, value: f64) {
    csv.push(',');
    if value == 0. {
        csv.push('0');
        return;
    }
    // Match the shortest, ties-to-even digits used by the browser's JSON export.
    // A nonfinite amount would have crossed IPC as null (an empty cell).
    let Some(number) = serde_json::Number::from_f64(value.abs()) else {
        return;
    };
    if value < 0. {
        csv.push_str("'-");
    }
    let start = csv.len();
    write!(csv, "{number}").unwrap();
    let Some((mantissa, exponent)) = csv[start..].split_once('e') else {
        if csv.ends_with(".0") {
            csv.truncate(csv.len() - 2);
        }
        return;
    };

    // String(Number) switches to exponent notation below 1e-6 and at 1e21.
    let power: i32 = exponent.parse().unwrap();
    let end = start + mantissa.len();
    if !(-6..21).contains(&power) {
        if power > 0 && !exponent.starts_with('+') {
            csv.insert(end + 1, '+');
        }
        return;
    }
    csv.truncate(end);
    if csv.as_bytes().get(start + 1) == Some(&b'.') {
        csv.remove(start + 1);
    }
    if power < 0 {
        csv.insert_str(start, &"0.00000"[..(1 - power) as usize]);
    } else {
        let point = start + power as usize + 1;
        if point < csv.len() {
            csv.insert(point, '.');
        } else {
            csv.extend(std::iter::repeat_n('0', point - csv.len()));
        }
    }
}

#[cfg(test)]
mod tests;
