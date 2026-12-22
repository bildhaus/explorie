//! Headings for List view. They follow the current sort, so grouping never
//! changes the order of the files, only where the headings go.

use std::ops::Range;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Datelike, Days, Local, NaiveDate};
use explorie_core::FileEntry;
use explorie_native_services::local_day_start;

use crate::browser::{SortKey, is_folder_like};
use crate::custom_fields::display_value;
use crate::entry_visuals::SizeUnits;

/// A run of entries under one heading.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EntryGroup {
    pub(crate) label: String,
    /// The entries in this group.
    pub(crate) entries: Range<usize>,
    /// The list row its heading takes, counting the headings above it.
    row: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ListRow {
    Heading(usize),
    Entry(usize),
}

/// What a list row shows. Without groups, rows and entries are the same.
pub(crate) fn list_row(groups: &[EntryGroup], row: usize) -> ListRow {
    match groups.partition_point(|group| group.row <= row) {
        0 => ListRow::Entry(row),
        above if groups[above - 1].row == row => ListRow::Heading(above - 1),
        above => ListRow::Entry(row - above),
    }
}

/// The list row that shows entry `index`.
pub(crate) fn entry_row(groups: &[EntryGroup], index: usize) -> usize {
    index + groups.partition_point(|group| group.entries.start <= index)
}

/// Group entries that are already sorted by `sort_key`.
pub(crate) fn group_entries<'a>(
    entries: impl Iterator<Item = &'a FileEntry>,
    sort_key: &SortKey,
    today: NaiveDate,
) -> Vec<EntryGroup> {
    let mut groups: Vec<EntryGroup> = Vec::new();
    let mut dates = DateLabels {
        today,
        current: None,
    };
    for (index, entry) in entries.enumerate() {
        let label = if is_folder_like(entry) {
            "Folders".to_string()
        } else {
            match sort_key {
                SortKey::Name => "Files".to_string(),
                SortKey::Kind => entry
                    .path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .map_or_else(|| "No extension".to_string(), str::to_uppercase),
                SortKey::Size => size_label(entry.size, SizeUnits::PLATFORM),
                SortKey::Modified => dates.label(Some(entry.modified)),
                SortKey::Created => dates.label(entry.created),
                SortKey::Custom(key) => entry
                    .custom
                    .get(key)
                    .map(display_value)
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| format!("No {key}")),
            }
        };
        match groups.last_mut() {
            Some(group) if group.label == label => group.entries.end = index + 1,
            _ => groups.push(EntryGroup {
                label,
                entries: index..index + 1,
                row: index + groups.len(),
            }),
        }
    }
    groups
}

fn size_label(bytes: u64, units: SizeUnits) -> String {
    let limit = |text| units.parse(text).unwrap_or(u64::MAX);
    match bytes {
        0 => "Empty",
        _ if bytes < limit("1 MB") => "Under 1 MB",
        _ if bytes < limit("100 MB") => "1 MB to 100 MB",
        _ if bytes < limit("1 GB") => "100 MB to 1 GB",
        _ => "1 GB and over",
    }
    .to_string()
}

/// Names the period a date falls in. Entries sorted by date mostly fall in the
/// same period as the one before, so that period is checked first.
struct DateLabels {
    today: NaiveDate,
    current: Option<(Range<SystemTime>, String)>,
}

impl DateLabels {
    fn label(&mut self, time: Option<SystemTime>) -> String {
        const UNKNOWN: &str = "Unknown date";
        let Some(time) = time.filter(|time| *time >= UNIX_EPOCH) else {
            return UNKNOWN.to_string();
        };
        if let Some((period, label)) = &self.current
            && period.contains(&time)
        {
            return label.clone();
        }
        let Some(day) = time
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
            .and_then(|seconds| DateTime::from_timestamp(seconds, 0))
            .map(|time| time.with_timezone(&Local).date_naive())
        else {
            return UNKNOWN.to_string();
        };
        let (label, first, last) = date_period(day, self.today);
        let start = |day: NaiveDate| {
            local_day_start(day)
                .and_then(|millis| UNIX_EPOCH.checked_add(Duration::from_millis(millis)))
        };
        self.current = start(first)
            .zip(last.succ_opt().and_then(start))
            .map(|(first, end)| (first..end, label.clone()));
        label
    }
}

/// The heading for `day`, and the first and last day it covers.
fn date_period(day: NaiveDate, today: NaiveDate) -> (String, NaiveDate, NaiveDate) {
    let ago = |days| today.checked_sub_days(Days::new(days)).unwrap_or(day);
    match (today - day).num_days() {
        ..0 => ("Future".to_string(), day, day),
        0 => ("Today".to_string(), day, day),
        1 => ("Yesterday".to_string(), day, day),
        2..=7 => ("Previous 7 days".to_string(), ago(7), ago(2)),
        8..=30 => ("Previous 30 days".to_string(), ago(30), ago(8)),
        _ if day.year() == today.year() => {
            let first = day.with_day(1).unwrap_or(day);
            let last = first
                .checked_add_months(chrono::Months::new(1))
                .and_then(|next| next.pred_opt())
                .unwrap_or(day);
            (day.format("%B").to_string(), first, last.min(ago(31)))
        }
        _ => {
            let first = NaiveDate::from_ymd_opt(day.year(), 1, 1).unwrap_or(day);
            let last = NaiveDate::from_ymd_opt(day.year(), 12, 31).unwrap_or(day);
            (day.year().to_string(), first, last.min(ago(31)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(label: &str, entries: Range<usize>, row: usize) -> EntryGroup {
        EntryGroup {
            label: label.to_string(),
            entries,
            row,
        }
    }

    #[test]
    fn rows_and_entries_map_both_ways() {
        let groups = [group("Folders", 0..2, 0), group("Files", 2..5, 3)];
        let rows: Vec<_> = (0..7).map(|row| list_row(&groups, row)).collect();
        assert_eq!(
            rows,
            [
                ListRow::Heading(0),
                ListRow::Entry(0),
                ListRow::Entry(1),
                ListRow::Heading(1),
                ListRow::Entry(2),
                ListRow::Entry(3),
                ListRow::Entry(4),
            ]
        );
        for index in 0..5 {
            assert_eq!(
                list_row(&groups, entry_row(&groups, index)),
                ListRow::Entry(index)
            );
        }
        assert_eq!(list_row(&[], 3), ListRow::Entry(3));
        assert_eq!(entry_row(&[], 3), 3);
    }

    #[test]
    fn dates_fall_into_periods_that_never_overlap() {
        let today = NaiveDate::from_ymd_opt(2026, 3, 20).unwrap();
        let label = |month, day| {
            let day = NaiveDate::from_ymd_opt(2026, month, day).unwrap();
            date_period(day, today).0
        };
        assert_eq!(label(3, 21), "Future");
        assert_eq!(label(3, 20), "Today");
        assert_eq!(label(3, 19), "Yesterday");
        assert_eq!(label(3, 13), "Previous 7 days");
        assert_eq!(label(3, 12), "Previous 30 days");
        assert_eq!(label(2, 18), "Previous 30 days");
        assert_eq!(label(2, 17), "February");
        assert_eq!(label(1, 1), "January");
        let old = NaiveDate::from_ymd_opt(2024, 6, 1).unwrap();
        assert_eq!(date_period(old, today).0, "2024");

        // Every day a period claims to cover gets that period's label.
        let mut day = today + Days::new(2);
        for _ in 0..800 {
            let (label, first, last) = date_period(day, today);
            assert!(first <= day && day <= last, "{label} misses {day}");
            assert_eq!(date_period(first, today).0, label);
            assert_eq!(date_period(last, today).0, label);
            day = day.pred_opt().unwrap();
        }
    }

    #[test]
    fn sizes_use_the_units_the_list_shows() {
        for (units, megabyte) in [
            (SizeUnits::Decimal, 1_000_000),
            (SizeUnits::Binary, 1 << 20),
        ] {
            assert_eq!(size_label(0, units), "Empty");
            assert_eq!(size_label(megabyte - 1, units), "Under 1 MB");
            assert_eq!(size_label(megabyte, units), "1 MB to 100 MB");
            assert_eq!(size_label(u64::MAX, units), "1 GB and over");
        }
    }
}
