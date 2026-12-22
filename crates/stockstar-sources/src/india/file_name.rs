use chrono::{NaiveDate, NaiveDateTime, NaiveTime};

/// Finds the upload time that NSE puts in its file names as DDMMYYYYHHMMSS,
/// for example `INDAS_100001_200002_15102024070315_WEB.xml`.
pub(super) fn upload_time(name: &str) -> Option<(NaiveDate, NaiveTime)> {
    let mut found = name
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| part.len() == 14)
        .filter_map(|part| NaiveDateTime::parse_from_str(part, "%d%m%Y%H%M%S").ok())
        // Rules out other long numbers that happen to parse as a date.
        .filter(|at| (2000..2100).contains(&chrono::Datelike::year(at)));
    let first = found.next()?;
    // Two different times would leave it unclear which one is the upload.
    found
        .all(|other| other == first)
        .then(|| (first.date(), first.time()))
}

#[cfg(test)]
mod tests {
    use super::upload_time;

    #[test]
    fn reads_the_upload_time() {
        let (date, time) = upload_time("INDAS_100001_200002_15102024070315_WEB.xml").unwrap();
        assert_eq!(date.to_string(), "2024-10-15");
        assert_eq!(time.to_string(), "07:03:15");
    }

    #[test]
    fn ignores_names_without_one_clear_time() {
        for name in [
            "results.xml",
            "INDAS_100001_99992024070315.xml",
            "a_1510202407031_b.xml",
            "15102024070315_16102024070315.xml",
            "15100024070315.xml",
        ] {
            assert_eq!(upload_time(name), None, "{name}");
        }
    }
}
