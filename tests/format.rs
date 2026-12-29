use spiscraft::format::modified;

/// 2026-12-29 16:00:00 UTC.
const NOW: i64 = 1_798_560_000;

#[test]
fn a_recent_time_shows_the_day_and_minute() {
    // 2026-12-29 13:32:00 UTC.
    assert_eq!(modified(1_798_551_120, NOW, 0), "Dec 29 13:32");
}

#[test]
fn a_time_over_a_year_old_shows_the_year() {
    // 2025-10-11 08:00:00 UTC.
    assert_eq!(modified(1_760_169_600, NOW, 0), "Oct 11  2025");
}

#[test]
fn an_unknown_time_is_blank() {
    assert_eq!(modified(0, NOW, 0), "");
}

#[test]
fn the_offset_moves_the_time_into_the_next_day() {
    // 2026-12-29 13:32:00 UTC is 2026-12-30 00:02 at UTC+10:30.
    assert_eq!(modified(1_798_551_120, NOW, 37_800), "Dec 30 00:02");
}
