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
