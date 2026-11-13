//! How far a learning can be trusted, from the grades the hooks gave it (no
//! LLM; the summariser never grades its own output).
//!
//! - L0: its latest grade is `wrong`. One `wrong` is enough.
//! - L1: unproven (no grades yet, or fewer than three good ones in a row, or
//!   a `wrong` in the last [`WRONG_WINDOW_DAYS`]).
//! - L2: at least three `correct` grades in a row, the latest last, and no
//!   `wrong` in the last 14 days.
//! - L3: the same with six in a row.
//!
//! A `partial` grade breaks a run without dropping the level to L0.

use chrono::{DateTime, Utc};

use crate::learnlog::Grade;

pub const WRONG_WINDOW_DAYS: i64 = 14;
const RUN_FOR_L2: usize = 3;
const RUN_FOR_L3: usize = 6;

/// The level for these grades (time, grade), in any order.
pub fn level(grades: &[(&str, Grade)], now: DateTime<Utc>) -> u8 {
    let mut g: Vec<(&str, Grade)> = grades.to_vec();
    g.sort_by(|a, b| a.0.cmp(b.0));
    if g.last().is_some_and(|(_, x)| *x == Grade::Wrong) {
        return 0;
    }
    let recent_wrong = g.iter().any(|(at, x)| {
        *x == Grade::Wrong
            && DateTime::parse_from_rfc3339(at)
                .map(|t| (now - t.with_timezone(&Utc)).num_days() < WRONG_WINDOW_DAYS)
                .unwrap_or(true)
    });
    let run = g.iter().rev().take_while(|(_, x)| *x == Grade::Correct).count();
    match run {
        _ if recent_wrong => 1,
        n if n >= RUN_FOR_L3 => 3,
        n if n >= RUN_FOR_L2 => 2,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Grade::*;

    #[test]
    fn levels_climb_with_good_runs_and_one_wrong_drops_to_zero() {
        let now: DateTime<Utc> = "2026-11-14T00:00:00Z".parse().unwrap();
        let d = |day: u32| format!("2026-11-{day:02}T00:00:00Z");
        let lv = |gs: &[(String, Grade)]| level(&gs.iter().map(|(a, g)| (a.as_str(), *g)).collect::<Vec<_>>(), now);
        assert_eq!(lv(&[]), 1, "unproven");
        assert_eq!(lv(&[(d(1), Correct), (d(2), Correct)]), 1);
        assert_eq!(lv(&[(d(1), Correct), (d(2), Correct), (d(3), Correct)]), 2);
        let six: Vec<(String, Grade)> = (1..=6).map(|i| (d(i), Correct)).collect();
        assert_eq!(lv(&six), 3);
        // One wrong, however good the record: L0.
        let mut w = six.clone();
        w.push((d(7), Wrong));
        assert_eq!(lv(&w), 0);
        // Good grades after it climb back, but not past L1 while it is recent.
        w.extend((8..=11).map(|i| (d(i), Correct)));
        assert_eq!(lv(&w), 1);
        // Once the wrong is over 14 days old, the run counts again.
        let old: Vec<(String, Grade)> =
            std::iter::once(("2026-10-01T00:00:00Z".to_string(), Wrong)).chain((10..=12).map(|i| (d(i), Correct))).collect();
        assert_eq!(lv(&old), 2);
        // A partial breaks the run without dropping to L0.
        assert_eq!(lv(&[(d(1), Correct), (d(2), Correct), (d(3), Partial), (d(4), Correct)]), 1);
        // Order in doesn't matter.
        let mut shuffled = vec![(d(3), Correct), (d(1), Correct), (d(2), Correct)];
        assert_eq!(lv(&shuffled), 2);
        shuffled.push((d(2), Wrong));
        assert_eq!(lv(&shuffled), 1, "an older wrong in the window keeps it at L1");
    }
}
