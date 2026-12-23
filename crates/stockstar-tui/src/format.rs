use rust_decimal::Decimal;
use stockstar_core::{Currency, Figure, Metric, MetricKind};

/// Writes a figure for reading: rupee amounts in crore, everything else in full.
pub fn amount(figure: &Figure) -> String {
    let per_share =
        figure.metric.kind() == MetricKind::PerShare || figure.metric == Metric::FaceValue;
    match (figure.currency == Currency::INR, per_share) {
        (true, true) => format!("INR {}", group_indian(figure.value)),
        (true, false) => {
            let crore = figure.value / Decimal::from(10_000_000);
            format!("INR {} cr", group_indian(crore))
        }
        (false, _) => format!("{} {}", figure.currency, figure.value),
    }
}

/// Two decimals with Indian digit groups, for example 3,32,861.00.
pub fn group_indian(value: Decimal) -> String {
    stockstar_core::group_indian(value, 2)
}
