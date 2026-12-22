use super::*;

#[test]
fn days_and_dates_go_both_ways() {
    assert_eq!(civil(0), (1970, 1, 1));
    assert_eq!(days_of(1970, 1, 1), 0);
    assert_eq!(civil(-1), (1969, 12, 31));
    assert_eq!(civil(20_798), (2026, 12, 11));
    assert_eq!(civil(11_016), (2000, 2, 29));
    assert_eq!(days_of(1969, 12, 31), -1);
    for days in (-800_000..800_000).step_by(997) {
        let (y, m, d) = civil(days);
        assert_eq!(days_of(y, m, d), days, "{y}-{m}-{d}");
    }
}

#[test]
fn times_with_their_offset() {
    let utc = epoch("2026-12-15T10:15:11Z").unwrap();
    assert_eq!(epoch_zoned("2026-12-15T12:15:11.373+0200"), Some(utc), "Jira's");
    assert_eq!(epoch_zoned("2026-12-15T12:15:11+02:00"), Some(utc));
    assert_eq!(epoch_zoned("2026-12-15T05:15:11.5-0500"), Some(utc));
    assert_eq!(epoch_zoned("2026-12-15T10:15:11.000Z"), Some(utc));
    assert_eq!(epoch_zoned("2026-12-15T10:15:11"), None, "no offset");
    assert_eq!(epoch_zoned("2026-12-15T10:15:11+02"), None);
    assert_eq!(epoch_zoned("2026-12-15T10:15:11+0x00"), None);
    assert_eq!(epoch_zoned("1970-01-01T01:00:00+0200"), None, "before 1970");
}

#[test]
fn times_of_transcripts() {
    assert_eq!(epoch("1970-01-01T00:00:00.000Z"), Some(0));
    assert_eq!(epoch("2026-11-15T19:45:55.123Z"), Some(1_794_771_955));
    assert_eq!(epoch("2024-02-29T12:00:00Z"), Some(1_709_208_000), "a leap day");
    assert_eq!(epoch("1969-12-31T23:59:59Z"), None);
    assert_eq!(epoch("yesterday"), None);
    assert_eq!(epoch("2026-11-15T19:4"), None);
    assert_eq!(iso(1_794_771_955), "2026-11-15T19:45:55");
    assert_eq!(iso(-1), "1969-12-31T23:59:59");
    assert_eq!(day(1_709_208_000), "2024-02-29");
    for secs in (0..4_000_000_000i64).step_by(7_654_321) {
        assert_eq!(epoch(&format!("{}.000Z", iso(secs))), Some(secs as u64));
    }
}
