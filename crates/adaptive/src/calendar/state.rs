use chrono::{Datelike, Duration, Local, NaiveDate, Weekday};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CalendarState {
    pub year: i32,
    pub month: u32,
}

pub struct DayCell {
    pub day: u32,
    pub in_month: bool,
    pub is_today: bool,
    pub is_weekend: bool,
}

impl CalendarState {
    pub fn today() -> Self {
        let today = Local::now().date_naive();
        Self {
            year: today.year(),
            month: today.month(),
        }
    }

    pub fn prev_month(&mut self) {
        if self.month == 1 {
            self.month = 12;
            self.year -= 1;
        } else {
            self.month -= 1;
        }
    }

    pub fn next_month(&mut self) {
        if self.month == 12 {
            self.month = 1;
            self.year += 1;
        } else {
            self.month += 1;
        }
    }

    pub fn days(&self) -> Vec<DayCell> {
        let first = NaiveDate::from_ymd_opt(self.year, self.month, 1).unwrap();
        let first_weekday = first.weekday().num_days_from_monday(); // 0 = Monday

        // Start from the Monday of the first week.
        let start = first - Duration::days(first_weekday as i64);
        let today = Local::now().date_naive();

        (0..42)
            .map(|i| {
                let date = start + Duration::days(i);
                let in_month = date.month() == self.month && date.year() == self.year;
                let weekday = date.weekday();
                DayCell {
                    day: date.day(),
                    in_month,
                    is_today: date == today,
                    is_weekend: matches!(weekday, Weekday::Sat | Weekday::Sun),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leap_year_starts_on_correct_column() {
        let days = CalendarState {
            year: 2024,
            month: 2,
        }
        .days();
        assert_eq!(days.len(), 42);
        assert_eq!(days.iter().filter(|d| d.in_month).count(), 29);
        assert_eq!(days[3].day, 1);
        assert!(days[3].in_month);
        for (i, d) in days.iter().enumerate() {
            assert_eq!(d.is_weekend, i % 7 >= 5);
        }
    }

    #[test]
    fn year_rollover_and_six_week_month() {
        let mut cal = CalendarState {
            year: 2026,
            month: 12,
        };
        cal.next_month();
        assert_eq!((cal.year, cal.month), (2027, 1));
        cal.prev_month();
        assert_eq!((cal.year, cal.month), (2026, 12));
        let days = CalendarState {
            year: 2026,
            month: 3,
        }
        .days();
        assert_eq!(days[6].day, 1);
        assert_eq!(days[36].day, 31);
        assert!(days[36].in_month);
    }
}
