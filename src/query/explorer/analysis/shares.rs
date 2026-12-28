//! Tool filtering happens in the existing attribution CTE. Only integer
//! numerators and the original sibling counts cross this boundary.
use super::*;
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{ToPrimitive, Zero};
use std::fmt;

/// Exact count for a label or scale. Ordering uses the complete ratio.
#[derive(Clone, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct ExplorerCount(BigRational);

impl From<i64> for ExplorerCount {
    fn from(n: i64) -> Self {
        Self(BigRational::from_integer(n.into()))
    }
}

impl ExplorerCount {
    /// Integer part before the decimal point.
    pub fn whole(&self) -> Option<u64> {
        self.0.to_integer().to_u64()
    }

    /// Keep bounded labels for repeating decimals without rounding up
    /// to a whole token. All aggregation and ordering stay exact.
    pub fn suffix(&self) -> String {
        let denom = self.0.denom();
        let mut rem = self.0.numer() % denom;
        if rem.is_zero() {
            return String::new();
        }
        let mut digits = String::from(".");
        for _ in 0..12 {
            rem *= 10;
            digits.push_str(&(&rem / denom).to_string());
            rem %= denom;
            if rem.is_zero() {
                return digits;
            }
        }
        digits.push('…');
        digits
    }
}

impl fmt::Display for ExplorerCount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.0.to_integer(), self.suffix())
    }
}

#[derive(Default)]
struct Group {
    key: String,
    label: String,
    total: BigRational,
    points: BTreeMap<String, BigRational>,
}

fn length(amount: &BigRational) -> f64 {
    // All input counts and the number of observations are bounded by i64.
    amount.to_f64().expect("finite token amount")
}

pub(super) fn report(
    conn: &Connection,
    query: &WindowExplorerQuery,
    scope: CapabilityScope,
    facts: String,
    params: Vec<Value>,
) -> Result<ExplorerAnalysis> {
    // SQL reduces by denominator before the Rust fold. Summing the original
    // count once per sibling could overflow even for a single valid event.
    let sql = format!(
        "WITH facts AS ({facts})
         SELECT group_key, MIN(label), bucket, divisor,
                SUM(amount / divisor), SUM(amount % divisor), COUNT(*)
         FROM facts GROUP BY group_key, bucket, divisor ORDER BY group_key"
    );
    let mut total = BigRational::zero();
    let mut samples = 0;
    let mut leaders = Vec::<Group>::new();
    let mut other = None::<Group>;
    // Rows arrive grouped by key. Keep only the current group, the top N
    // and one combined tail, even when grouping by many session IDs.
    let mut finish = |group: Group| {
        total += &group.total;
        let index = leaders.partition_point(|g| {
            g.total > group.total
                || (g.total == group.total && (&g.label, &g.key) < (&group.label, &group.key))
        });
        leaders.insert(index, group);
        if leaders.len() > query.limit {
            let tail = leaders.pop().expect("over limit");
            if query.include_other {
                let combined = other.get_or_insert_with(|| Group {
                    key: OTHER_KEY.into(),
                    label: OTHER_LABEL.into(),
                    ..Group::default()
                });
                combined.total += tail.total;
                for (bucket, amount) in tail.points {
                    *combined.points.entry(bucket).or_default() += amount;
                }
            }
        }
    };
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(params))?;
    let mut current = None::<Group>;
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        let label: String = row.get(1)?;
        if current.as_ref().is_some_and(|g| g.key != key) {
            finish(current.take().unwrap());
        }
        let group = current.get_or_insert_with(|| Group {
            key,
            label: label.clone(),
            ..Group::default()
        });
        if label < group.label {
            group.label = label;
        }
        let divisor: i64 = row.get(3)?;
        let whole: i64 = row.get(4)?;
        let rem: i64 = row.get(5)?;
        samples += row.get::<_, i64>(6)?;
        let value = BigRational::new(BigInt::from(whole) * divisor + rem, divisor.into());
        group.total += &value;
        if query.granularity != ExplorerGranularity::Total {
            *group.points.entry(row.get(2)?).or_default() += value;
        }
    }
    if let Some(g) = current {
        finish(g);
    }
    if all_components(query) {
        samples /= 5;
    }
    let mut payload = empty_payload(query, scope.support.clone(), scope.support.reason);
    payload.totals.value = length(&total);
    let mut counts = ExplorerCounts::default();
    let mut series = BTreeMap::new();
    for (g, is_other) in leaders
        .into_iter()
        .map(|g| (g, false))
        .chain(other.map(|g| (g, true)))
    {
        for (bucket, amount) in g.points {
            let key = (!is_other).then_some(g.key.clone());
            series.insert((bucket, key), (g.label.clone(), amount));
        }
        let value = length(&g.total);
        payload.rows.push(ExplorerRow {
            key: g.key,
            label: g.label,
            value,
            is_other,
            share: if total.is_zero() {
                0.
            } else {
                length(&(&g.total / &total))
            },
        });
        counts.rows.push(ExplorerCount(g.total));
    }
    for ((bucket, key), (label, amount)) in series {
        payload.series.push(ExplorerSeriesPoint {
            bucket,
            is_other: key.is_none(),
            key: key.unwrap_or_else(|| OTHER_KEY.into()),
            label,
            value: length(&amount),
        });
        counts.series.push(ExplorerCount(amount));
    }
    counts.total = ExplorerCount(total);
    Ok(ExplorerAnalysis {
        report: ExplorerReport {
            payload,
            samples,
            pricing: None,
            omitted_sources: scope.omitted_sources,
        },
        counts: Some(counts),
    })
}
