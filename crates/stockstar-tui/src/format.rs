use rust_decimal::Decimal;
use stockstar_core::{Currency, Figure, Market, Metric, MetricKind, group_indian, group_thousands};

/// Writes a figure for reading: rupee amounts in crore, those in other
/// currencies in millions, and amounts per share and numbers of shares in full.
pub fn amount(figure: &Figure) -> String {
    if figure.metric.kind().is_count() {
        return group_thousands(figure.value, 0);
    }
    let per_share =
        figure.metric.kind() == MetricKind::PerShare || figure.metric == Metric::FaceValue;
    let currency = figure.currency;
    match (currency == Currency::INR, per_share) {
        (true, true) => format!("INR {}", group_indian(figure.value, 2)),
        (true, false) => {
            let crore = figure.value / Decimal::from(10_000_000);
            format!("INR {} cr", group_indian(crore, 2))
        }
        (false, true) => format!("{currency} {}", group_thousands(figure.value, 2)),
        (false, false) => {
            let million = figure.value / Decimal::from(1_000_000);
            format!("{currency} {} mn", group_thousands(million, 2))
        }
    }
}

/// A price with two decimals, or more where the price has them because the
/// share costs very little.
pub fn price(value: Decimal, market: Market) -> String {
    let places = if value.abs() < Decimal::ONE {
        value.normalize().scale().clamp(2, 4)
    } else {
        2
    };
    market.digits().group(value, places)
}

/// What stands in front of an amount: a sign for the usual currencies, and
/// otherwise the code.
pub fn sign(currency: Currency) -> String {
    if currency == Currency::INR {
        "₹".to_owned()
    } else if currency == Currency::USD {
        "$".to_owned()
    } else {
        format!("{currency} ")
    }
}
