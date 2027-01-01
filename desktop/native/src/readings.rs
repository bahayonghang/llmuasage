pub fn grouped(value: u64) -> String {
    let mut digits = value.to_string();
    if digits.len() > 3 {
        digits.reserve((digits.len() - 1) / 3);
        for index in (1..digits.len() - 2).rev().step_by(3) {
            digits.insert(index, ',');
        }
    }
    digits
}

pub fn cost_parts(
    value: Option<f64>,
    priced: u64,
    events: u64,
    english: bool,
) -> (String, Option<&'static str>) {
    let Some(amount) = value.filter(|_| priced > 0) else {
        return (
            String::new(),
            Some(if english { "Unpriced" } else { "未计价" }),
        );
    };
    let mut label = format!("${amount:.8}");
    // Strip at most six of the eight decimals, retaining cents even for zero.
    let trimmed = label.trim_end_matches('0').len().max(label.len() - 6);
    label.truncate(trimmed);
    if amount > 0.0 && amount < 0.00000001 {
        label = "<$0.00000001".into();
    }
    let suffix = (priced < events).then_some(if english {
        " · Partial"
    } else {
        " · 部分计价"
    });
    (label, suffix)
}

/// Adds thousands separators to an amount such as `$1234.5`.
fn separated(amount: &str) -> Option<String> {
    let (whole, rest) = amount.strip_prefix('$')?.split_once('.')?;
    Some(format!("${}.{rest}", grouped(whole.parse().ok()?)))
}

/// An amount for a headline, in cents, and the whole of it with its status.
/// Show the first and keep the second within reach.
pub struct Headline {
    pub amount: String,
    pub status: Option<&'static str>,
    pub full: String,
}

pub fn headline(value: Option<f64>, priced: u64, events: u64, english: bool) -> Headline {
    let (exact, status) = cost_parts(value, priced, events, english);
    let amount = match value {
        Some(amount) if !exact.is_empty() => {
            if amount > 0.0 && amount < 0.01 {
                "<$0.01".to_owned()
            } else {
                let cents = format!("${amount:.2}");
                separated(&cents).unwrap_or(cents)
            }
        }
        _ => String::new(),
    };
    let full = separated(&exact).unwrap_or(exact) + status.unwrap_or_default();
    Headline {
        amount,
        status,
        full,
    }
}

pub fn cost(value: Option<f64>, priced: u64, events: u64, english: bool) -> String {
    let (mut label, suffix) = cost_parts(value, priced, events, english);
    if let Some(text) = suffix {
        label.push_str(text);
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpriced_usage_is_not_free_and_partial_cost_is_not_a_total() {
        assert_eq!(cost(None, 0, 96, false), "未计价");
        assert_eq!(cost(Some(0.0), 96, 96, false), "$0.00");
        assert_eq!(cost(Some(0.375), 3, 96, false), "$0.375 · 部分计价");
        assert_eq!(cost(Some(0.0), 1, 2, true), "$0.00 · Partial");
        assert_eq!(cost(Some(0.000001), 1, 1, true), "$0.000001");
    }

    #[test]
    fn sub_resolution_prices_are_never_displayed_as_a_full_billing_unit() {
        assert_eq!(cost(Some(0.000000009), 1, 1, true), "<$0.00000001");
        assert_eq!(cost(Some(0.00000001), 1, 1, true), "$0.00000001");
        assert_eq!(cost(Some(0.), 1, 1, true), "$0.00");
        assert_eq!(cost(Some(0.), 0, 1, true), "Unpriced");
    }

    #[test]
    fn overview_costs_read_in_cents_and_keep_the_whole_amount() {
        let check = |value, priced, shown: &str, full: &str| {
            let cost = headline(value, priced, 9, false);
            assert_eq!(cost.amount + cost.status.unwrap_or_default(), shown);
            assert_eq!(cost.full, full);
        };
        check(Some(1_234_567.891), 9, "$1,234,567.89", "$1,234,567.891");
        check(Some(999.999), 9, "$1,000.00", "$999.999");
        check(Some(12.3), 9, "$12.30", "$12.30");
        check(Some(0.), 9, "$0.00", "$0.00");
        // Anything above zero stays apart from a free total, even once rounded.
        check(Some(0.009_999), 9, "<$0.01", "$0.009999");
        check(Some(0.005), 9, "<$0.01", "$0.005");
        check(Some(0.000_000_001), 9, "<$0.01", "<$0.00000001");
        check(Some(0.01), 9, "$0.01", "$0.01");
        check(Some(0.004), 1, "<$0.01 · 部分计价", "$0.004 · 部分计价");
        check(Some(0.), 1, "$0.00 · 部分计价", "$0.00 · 部分计价");
        check(
            Some(1_500.062_5),
            3,
            "$1,500.06 · 部分计价",
            "$1,500.0625 · 部分计价",
        );
        check(None, 0, "未计价", "未计价");
        check(Some(0.), 0, "未计价", "未计价");
        assert_eq!(headline(Some(2.5), 1, 2, true).full, "$2.50 · Partial");
        assert_eq!(headline(None, 0, 2, true).full, "Unpriced");
    }

    #[test]
    fn totals_remain_exact_above_the_floating_point_integer_limit() {
        assert_eq!(grouped(3_028), "3,028");
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(u64::MAX), "18,446,744,073,709,551,615");
    }

    #[test]
    fn cost_parts_separates_numeric_amount_from_status_prose() {
        assert_eq!(
            cost_parts(None, 0, 10, true),
            (String::new(), Some("Unpriced"))
        );
        assert_eq!(
            cost_parts(Some(0.375), 3, 96, false),
            ("$0.375".to_owned(), Some(" · 部分计价"))
        );
        assert_eq!(
            cost_parts(Some(0.25), 5, 5, true),
            ("$0.25".to_owned(), None)
        );
    }
}
