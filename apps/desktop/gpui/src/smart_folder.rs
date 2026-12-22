use std::path::PathBuf;

use chrono::{DateTime, Local, NaiveDate};
use explorie_native_services::{
    CombineMode, SearchCriteria, SearchType, local_day_end, local_day_start,
};
use regex::RegexBuilder;

use crate::entry_visuals::SizeUnits;

/// About 100 years, which keeps every relative date after 1970 reachable.
const MAX_DAYS_AGO: u32 = 36_500;
const DAY_MILLIS: u64 = 86_400_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SmartFolderField {
    Name,
    SearchPaths,
    NamePattern,
    ExcludePattern,
    Extensions,
    ContentSearch,
    Tag,
    CustomField,
    SizeMin,
    SizeMax,
    ModifiedAfter,
    ModifiedBefore,
}

impl SmartFolderField {
    pub(crate) const ALL: [Self; 12] = [
        Self::Name,
        Self::SearchPaths,
        Self::NamePattern,
        Self::ExcludePattern,
        Self::Extensions,
        Self::ContentSearch,
        Self::Tag,
        Self::CustomField,
        Self::SizeMin,
        Self::SizeMax,
        Self::ModifiedAfter,
        Self::ModifiedBefore,
    ];

    pub(crate) const FILTERS: [Self; 8] = [
        Self::ContentSearch,
        Self::Extensions,
        Self::Tag,
        Self::CustomField,
        Self::SizeMin,
        Self::SizeMax,
        Self::ModifiedAfter,
        Self::ModifiedBefore,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::SearchPaths => "Search roots",
            Self::NamePattern => "Name pattern",
            Self::ExcludePattern => "Exclude pattern",
            Self::Extensions => "Extensions",
            Self::ContentSearch => "Contains text",
            Self::Tag => "Tag",
            Self::CustomField => "Custom field",
            Self::SizeMin => "Minimum size",
            Self::SizeMax => "Maximum size",
            Self::ModifiedAfter => "Modified after",
            Self::ModifiedBefore => "Modified before",
        }
    }

    pub(crate) fn hint(self) -> &'static str {
        match self {
            Self::Name => "Required, 1–64 characters",
            Self::SearchPaths => "One folder per line; Shift+Enter adds another root",
            Self::NamePattern => "Case-insensitive text or regex",
            Self::ExcludePattern => "Names matching this are omitted",
            Self::Extensions => "Comma-separated, for example: rs, md, txt",
            Self::ContentSearch => "Local text files up to 5 MB",
            Self::Tag if cfg!(target_os = "macos") => "Finder tag, e.g. Work",
            Self::Tag => "A tag from .explorie.json, e.g. Work",
            Self::CustomField => "Field=value, e.g. status=review",
            Self::SizeMin | Self::SizeMax => "For example 500 KB, 10 MB or 1.5 GB",
            Self::ModifiedAfter | Self::ModifiedBefore => "7 days, 2 weeks, today or 2026-01-31",
        }
    }

    pub(crate) fn debug_id(self) -> &'static str {
        match self {
            Self::Name => "smart-folder-field-name",
            Self::SearchPaths => "smart-folder-field-paths",
            Self::NamePattern => "smart-folder-field-name-pattern",
            Self::ExcludePattern => "smart-folder-field-exclude",
            Self::Extensions => "smart-folder-field-extensions",
            Self::ContentSearch => "smart-folder-field-content",
            Self::Tag => "smart-folder-field-tag",
            Self::CustomField => "smart-folder-field-custom",
            Self::SizeMin => "smart-folder-field-size-min",
            Self::SizeMax => "smart-folder-field-size-max",
            Self::ModifiedAfter => "smart-folder-field-modified-after",
            Self::ModifiedBefore => "smart-folder-field-modified-before",
        }
    }

    pub(crate) fn offset(self, delta: isize, fields: &[Self]) -> Self {
        let index = fields
            .iter()
            .position(|field| *field == self)
            .expect("smart-folder field belongs to ALL");
        let next = index.saturating_add_signed(delta).min(fields.len() - 1);
        fields[next]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SmartFolderDraft {
    pub(crate) id: Option<u64>,
    pub(crate) field: SmartFolderField,
    pub(crate) name: String,
    pub(crate) search_paths: String,
    pub(crate) name_pattern: String,
    pub(crate) exclude_pattern: String,
    pub(crate) extensions: String,
    pub(crate) content_search: String,
    pub(crate) tag: String,
    pub(crate) custom_field: String,
    pub(crate) filters_only: bool,
    pub(crate) size_min: String,
    pub(crate) size_max: String,
    pub(crate) modified_after: String,
    pub(crate) modified_before: String,
    pub(crate) name_regex: bool,
    pub(crate) type_filter: SearchType,
    pub(crate) recursive: bool,
    pub(crate) combine_mode: CombineMode,
}

impl SmartFolderDraft {
    pub(crate) fn new(id: Option<u64>, name: String, criteria: SearchCriteria) -> Self {
        Self {
            id,
            field: SmartFolderField::Name,
            name,
            search_paths: criteria
                .search_paths
                .iter()
                .map(|path| path.to_string_lossy())
                .collect::<Vec<_>>()
                .join("\n"),
            name_pattern: criteria.name_pattern.unwrap_or_default(),
            exclude_pattern: criteria.exclude_pattern.unwrap_or_default(),
            extensions: criteria.extensions.join(", "),
            content_search: criteria.content_search.unwrap_or_default(),
            tag: criteria.tag.unwrap_or_default(),
            custom_field: criteria
                .custom_field
                .map(|(key, value)| format!("{key}={value}"))
                .unwrap_or_default(),
            filters_only: false,
            size_min: optional_size(criteria.size_min),
            size_max: optional_size(criteria.size_max),
            modified_after: date_text(criteria.modified_after, criteria.modified_after_days_ago),
            modified_before: date_text(criteria.modified_before, criteria.modified_before_days_ago),
            name_regex: criteria.name_regex,
            type_filter: criteria.type_filter,
            recursive: criteria.recursive,
            combine_mode: criteria.combine_mode,
        }
    }

    /// Whether both drafts describe the same smart folder, whichever field
    /// each is editing.
    pub(crate) fn same_content(&self, other: &Self) -> bool {
        *self
            == Self {
                field: self.field,
                ..other.clone()
            }
    }

    pub(crate) fn fields(&self) -> &'static [SmartFolderField] {
        if self.filters_only {
            &SmartFolderField::FILTERS
        } else {
            &SmartFolderField::ALL
        }
    }

    pub(crate) fn value(&self, field: SmartFolderField) -> &str {
        match field {
            SmartFolderField::Name => &self.name,
            SmartFolderField::SearchPaths => &self.search_paths,
            SmartFolderField::NamePattern => &self.name_pattern,
            SmartFolderField::ExcludePattern => &self.exclude_pattern,
            SmartFolderField::Extensions => &self.extensions,
            SmartFolderField::ContentSearch => &self.content_search,
            SmartFolderField::Tag => &self.tag,
            SmartFolderField::CustomField => &self.custom_field,
            SmartFolderField::SizeMin => &self.size_min,
            SmartFolderField::SizeMax => &self.size_max,
            SmartFolderField::ModifiedAfter => &self.modified_after,
            SmartFolderField::ModifiedBefore => &self.modified_before,
        }
    }

    pub(crate) fn set_value(&mut self, field: SmartFolderField, value: String) {
        match field {
            SmartFolderField::Name => self.name = value,
            SmartFolderField::SearchPaths => self.search_paths = value,
            SmartFolderField::NamePattern => self.name_pattern = value,
            SmartFolderField::ExcludePattern => self.exclude_pattern = value,
            SmartFolderField::Extensions => self.extensions = value,
            SmartFolderField::ContentSearch => self.content_search = value,
            SmartFolderField::Tag => self.tag = value,
            SmartFolderField::CustomField => self.custom_field = value,
            SmartFolderField::SizeMin => self.size_min = value,
            SmartFolderField::SizeMax => self.size_max = value,
            SmartFolderField::ModifiedAfter => self.modified_after = value,
            SmartFolderField::ModifiedBefore => self.modified_before = value,
        }
    }

    pub(crate) fn validate(&self) -> Result<(String, SearchCriteria), String> {
        let name = self.name.trim().to_string();
        if name.is_empty() || name.chars().count() > 64 {
            return Err("Smart folder name must be 1–64 characters".to_string());
        }

        let search_paths = self
            .search_paths
            .lines()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        if search_paths.is_empty() {
            return Err("Choose at least one search root".to_string());
        }
        if let Some(path) = search_paths.iter().find(|path| !path.is_dir()) {
            return Err(format!(
                "Search root is not an available folder: {}",
                path.display()
            ));
        }

        let mut criteria = self.validate_filters()?;
        criteria.search_paths = search_paths;
        Ok((name, criteria))
    }

    pub(crate) fn filter_summary(&self) -> String {
        let mut summary = Vec::new();
        match self.type_filter {
            SearchType::Files => summary.push("Files".to_string()),
            SearchType::Folders => summary.push("Folders".to_string()),
            SearchType::All => {}
        }
        for field in SmartFolderField::FILTERS {
            let value = self.value(field);
            if !value.is_empty() {
                summary.push(format!("{}: {value}", field.label()));
            }
        }
        summary.join(" · ")
    }

    pub(crate) fn validate_filters(&self) -> Result<SearchCriteria, String> {
        let name_pattern = optional_text(&self.name_pattern);
        let exclude_pattern = optional_text(&self.exclude_pattern);
        if self.name_regex {
            for (label, pattern) in [
                ("Name pattern", name_pattern.as_deref()),
                ("Exclude pattern", exclude_pattern.as_deref()),
            ] {
                if let Some(pattern) = pattern {
                    RegexBuilder::new(pattern)
                        .case_insensitive(true)
                        .build()
                        .map_err(|error| format!("{label} is not valid regex: {error}"))?;
                }
            }
        }

        let extensions = self
            .extensions
            .split(',')
            .map(str::trim)
            .map(|extension| extension.trim_start_matches('.').to_ascii_lowercase())
            .filter(|extension| !extension.is_empty())
            .collect::<Vec<_>>();
        if let Some(extension) = extensions
            .iter()
            .find(|extension| extension.contains(['/', '\\', ';']))
        {
            return Err(format!("Invalid extension: {extension}"));
        }

        let tag = optional_text(&self.tag);
        if tag
            .as_deref()
            .is_some_and(|tag| tag.chars().any(char::is_control))
        {
            return Err("Tag names cannot contain line breaks or control characters".to_string());
        }

        let custom_field = if self.custom_field.trim().is_empty() {
            None
        } else {
            let (key, value) = self
                .custom_field
                .split_once('=')
                .map(|(key, value)| (key.trim(), value.trim()))
                .filter(|(key, value)| !key.is_empty() && !value.is_empty())
                .ok_or("Enter a field and value, e.g. status=review")?;
            Some((key.to_string(), value.to_string()))
        };

        let size_min = parse_size(&self.size_min, "Minimum size")?;
        let size_max = parse_size(&self.size_max, "Maximum size")?;
        if matches!((size_min, size_max), (Some(minimum), Some(maximum)) if minimum > maximum) {
            return Err("Minimum size cannot exceed maximum size".to_string());
        }

        let modified_after = parse_date(&self.modified_after)?;
        let modified_before = parse_date(&self.modified_before)?;
        let today = Local::now().date_naive();
        if let (Some(after), Some(before)) = (modified_after, modified_before)
            && after.day(today) > before.day(today)
        {
            return Err("Modified-after date cannot follow modified-before date".to_string());
        }

        Ok(SearchCriteria {
            name_pattern,
            name_regex: self.name_regex,
            extensions,
            type_filter: self.type_filter,
            size_min,
            size_max,
            modified_after: day_bound(modified_after, local_day_start)?,
            modified_before: day_bound(modified_before, local_day_end)?,
            modified_after_days_ago: modified_after.and_then(DateInput::days_ago),
            modified_before_days_ago: modified_before.and_then(DateInput::days_ago),
            content_search: optional_text(&self.content_search),
            search_paths: Vec::new(),
            recursive: self.recursive,
            combine_mode: self.combine_mode,
            exclude_pattern,
            tag,
            custom_field,
        })
    }
}

fn optional_text(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn optional_size(value: Option<u64>) -> String {
    value.map_or_else(String::new, |bytes| SizeUnits::PLATFORM.format_exact(bytes))
}

fn parse_size(value: &str, label: &str) -> Result<Option<u64>, String> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    SizeUnits::PLATFORM
        .parse(value)
        .map(Some)
        .ok_or_else(|| format!("{label} must be a size such as 500 KB or 1.5 GB"))
}

/// A date typed into a filter: a fixed day, or one counted back from today
/// that a saved search works out again each time it runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DateInput {
    Day(NaiveDate),
    DaysAgo(u32),
}

impl DateInput {
    fn day(self, today: NaiveDate) -> NaiveDate {
        match self {
            Self::Day(day) => day,
            Self::DaysAgo(days) => today
                .checked_sub_days(chrono::Days::new(days.into()))
                .unwrap_or(NaiveDate::MIN),
        }
    }

    fn days_ago(self) -> Option<u32> {
        match self {
            Self::Day(_) => None,
            Self::DaysAgo(days) => Some(days),
        }
    }
}

fn day_bound(
    date: Option<DateInput>,
    bound: fn(NaiveDate) -> Option<u64>,
) -> Result<Option<u64>, String> {
    match date {
        Some(DateInput::Day(day)) => bound(day)
            .map(Some)
            .ok_or_else(|| "Dates before 1970 are not supported".to_string()),
        Some(DateInput::DaysAgo(_)) | None => Ok(None),
    }
}

fn parse_date(value: &str) -> Result<Option<DateInput>, String> {
    let value = value.trim().to_lowercase();
    let input = match value.as_str() {
        "" => return Ok(None),
        "today" => Some(DateInput::DaysAgo(0)),
        "yesterday" => Some(DateInput::DaysAgo(1)),
        _ => NaiveDate::parse_from_str(&value, "%Y-%m-%d")
            .ok()
            .map(DateInput::Day)
            .or_else(|| parse_days_ago(&value).map(DateInput::DaysAgo)),
    };
    input
        .map(Some)
        .ok_or_else(|| "Enter a date such as 7 days, 2 weeks, today or 2026-01-31".to_string())
}

/// `7 days`, `last 2 weeks`, `3 months ago`. A month counts as 30 days and a
/// year as 365.
fn parse_days_ago(value: &str) -> Option<u32> {
    let value = value
        .strip_prefix("last ")
        .or_else(|| value.strip_prefix("past "))
        .unwrap_or(value);
    let value = value.strip_suffix(" ago").unwrap_or(value).trim();
    let split = value.find(|character: char| !character.is_ascii_digit());
    let (count, unit) = value.split_at(split.unwrap_or(value.len()));
    let count = match count {
        "" => 1,
        count => count.parse::<u32>().ok()?,
    };
    let days = match unit.trim() {
        "d" | "day" | "days" => 1,
        "w" | "week" | "weeks" => 7,
        "month" | "months" => 30,
        "y" | "year" | "years" => 365,
        _ => return None,
    };
    count.checked_mul(days).filter(|days| *days <= MAX_DAYS_AGO)
}

fn date_text(bound: Option<u64>, days_ago: Option<u32>) -> String {
    match days_ago {
        Some(0) => return "today".to_string(),
        Some(1) => return "yesterday".to_string(),
        Some(days) => return format!("{days} days ago"),
        None => {}
    }
    let Some(bound) = bound else {
        return String::new();
    };
    let Some(date) = i64::try_from(bound)
        .ok()
        .and_then(DateTime::from_timestamp_millis)
    else {
        return String::new();
    };
    // Dates saved before 0.0.3 are bounds of a UTC day. Keep showing the day
    // that was typed, which can be a different one in local time.
    let utc_day = [0, DAY_MILLIS - 1].contains(&(bound % DAY_MILLIS));
    let day = if utc_day {
        date.date_naive()
    } else {
        date.with_timezone(&Local).date_naive()
    };
    day.format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use uuid::Uuid;

    fn fixture_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "explorie-smart-folder-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn complete_draft_validates_into_the_native_criteria_shape() {
        let root = fixture_dir();
        let second_root = root.join("semi;colon");
        fs::create_dir(&second_root).unwrap();
        let mut draft = SmartFolderDraft::new(
            None,
            "Recent source".to_string(),
            SearchCriteria {
                search_paths: vec![root.clone()],
                ..SearchCriteria::default()
            },
        );
        draft.name_pattern = "^(src|test)".to_string();
        draft.search_paths = format!("{}\n{}", root.display(), second_root.display());
        draft.exclude_pattern = "generated$".to_string();
        draft.extensions = ".RS, md, rs".to_string();
        draft.content_search = "needle".to_string();
        draft.tag = " Work ".to_string();
        draft.custom_field = "status = in review".to_string();
        draft.size_min = "12".to_string();
        draft.size_max = "4096".to_string();
        draft.modified_after = "2026-01-02".to_string();
        draft.modified_before = "2026-02-03".to_string();
        draft.name_regex = true;
        draft.type_filter = SearchType::Files;
        draft.recursive = false;
        draft.combine_mode = CombineMode::Or;

        let (name, criteria) = draft.validate().unwrap();
        assert_eq!(name, "Recent source");
        assert_eq!(criteria.name_pattern.as_deref(), Some("^(src|test)"));
        assert_eq!(criteria.exclude_pattern.as_deref(), Some("generated$"));
        assert_eq!(criteria.extensions, ["rs", "md", "rs"]);
        assert_eq!(criteria.content_search.as_deref(), Some("needle"));
        assert_eq!(criteria.tag.as_deref(), Some("Work"));
        assert_eq!(
            criteria.custom_field,
            Some(("status".into(), "in review".into()))
        );
        assert_eq!(criteria.size_min, Some(12));
        assert_eq!(criteria.size_max, Some(4096));
        assert!(criteria.modified_before.unwrap() > criteria.modified_after.unwrap());
        assert_eq!(criteria.search_paths, [root.clone(), second_root]);
        assert_eq!(criteria.type_filter, SearchType::Files);
        assert_eq!(criteria.combine_mode, CombineMode::Or);
        assert!(!criteria.recursive);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_drafts_keep_specific_recoverable_errors() {
        let root = fixture_dir();
        let mut draft = SmartFolderDraft::new(
            None,
            String::new(),
            SearchCriteria {
                search_paths: vec![root.clone()],
                ..SearchCriteria::default()
            },
        );
        assert_eq!(
            draft.validate().unwrap_err(),
            "Smart folder name must be 1–64 characters"
        );

        draft.name = "Broken".to_string();
        draft.name_regex = true;
        draft.name_pattern = "[".to_string();
        assert!(
            draft
                .validate()
                .unwrap_err()
                .starts_with("Name pattern is not valid regex")
        );

        draft.name_regex = false;
        draft.name_pattern.clear();
        draft.size_min = "20".to_string();
        draft.size_max = "10".to_string();
        assert_eq!(
            draft.validate().unwrap_err(),
            "Minimum size cannot exceed maximum size"
        );

        draft.size_min.clear();
        draft.size_max.clear();
        draft.modified_after = "tomorrow".to_string();
        assert_eq!(
            draft.validate().unwrap_err(),
            "Enter a date such as 7 days, 2 weeks, today or 2026-01-31"
        );
        draft.modified_after = "7 days".to_string();
        draft.modified_before = "2 weeks".to_string();
        assert_eq!(
            draft.validate().unwrap_err(),
            "Modified-after date cannot follow modified-before date"
        );
        draft.modified_before.clear();
        draft.size_min = "ten".to_string();
        assert_eq!(
            draft.validate().unwrap_err(),
            "Minimum size must be a size such as 500 KB or 1.5 GB"
        );
        draft.size_min.clear();

        draft.modified_after.clear();
        draft.tag = "Two\nLines".to_string();
        assert_eq!(
            draft.validate().unwrap_err(),
            "Tag names cannot contain line breaks or control characters"
        );

        draft.tag = "   ".to_string();
        assert_eq!(draft.validate().unwrap().1.tag, None);

        draft.search_paths = root.join("missing").to_string_lossy().into_owned();
        assert!(
            draft
                .validate()
                .unwrap_err()
                .starts_with("Search root is not an available folder")
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sizes_accept_units_and_survive_reopening() {
        for units in [SizeUnits::Decimal, SizeUnits::Binary] {
            let base: u64 = if units == SizeUnits::Decimal {
                1000
            } else {
                1024
            };
            assert_eq!(units.parse("4"), Some(4));
            assert_eq!(units.parse(" 10 MB "), Some(10 * base * base));
            assert_eq!(units.parse("500k"), Some(500 * base));
            assert_eq!(units.parse("1.5gb"), Some(3 * base * base * base / 2));
            for invalid in ["MB", "-1", "1.5", "1.2.3 MB", "10 parsecs", "99999999 TB"] {
                assert_eq!(units.parse(invalid), None, "{invalid}");
            }
            for bytes in [0, 1, 999, base, base * base + 1, 20 * base * base, u64::MAX] {
                assert_eq!(units.parse(&units.format_exact(bytes)), Some(bytes));
            }
        }
    }

    #[test]
    fn relative_dates_stay_relative_and_fixed_dates_use_local_days() {
        for (text, days) in [
            ("today", 0),
            ("Yesterday", 1),
            ("7 days", 7),
            ("last 2 weeks", 14),
            ("3 months ago", 90),
            ("last week", 7),
            ("1y", 365),
        ] {
            assert_eq!(
                parse_date(text),
                Ok(Some(DateInput::DaysAgo(days))),
                "{text}"
            );
        }
        for invalid in ["soon", "days ago 7", "7", "200 years", "2026-02-30"] {
            assert!(parse_date(invalid).is_err(), "{invalid}");
        }

        let mut draft = SmartFolderDraft::new(None, String::new(), SearchCriteria::default());
        draft.modified_after = "2026-01-02".to_string();
        draft.modified_before = "2026-02-03".to_string();
        let criteria = draft.validate_filters().unwrap();
        let day = |month, day| NaiveDate::from_ymd_opt(2026, month, day).unwrap();
        assert_eq!(criteria.modified_after, local_day_start(day(1, 2)));
        assert_eq!(criteria.modified_before, local_day_end(day(2, 3)));
        let reopened = SmartFolderDraft::new(None, String::new(), criteria);
        assert_eq!(reopened.modified_after, "2026-01-02");
        assert_eq!(reopened.modified_before, "2026-02-03");

        draft.modified_after = "last 7 days".to_string();
        draft.modified_before.clear();
        let criteria = draft.validate_filters().unwrap();
        assert_eq!(criteria.modified_after, None);
        assert_eq!(criteria.modified_after_days_ago, Some(7));
        let reopened = SmartFolderDraft::new(None, String::new(), criteria);
        assert_eq!(reopened.modified_after, "7 days ago");
    }

    #[test]
    fn utc_dates_saved_by_older_versions_keep_the_day_that_was_typed() {
        let start = 1_767_312_000_000; // 2026-01-02T00:00:00Z
        let criteria = SearchCriteria {
            modified_after: Some(start),
            modified_before: Some(start + DAY_MILLIS - 1),
            ..SearchCriteria::default()
        };
        let draft = SmartFolderDraft::new(None, String::new(), criteria);
        assert_eq!(draft.modified_after, "2026-01-02");
        assert_eq!(draft.modified_before, "2026-01-02");
    }

    #[test]
    fn field_navigation_clamps_at_both_ends() {
        assert_eq!(
            SmartFolderField::Name.offset(-1, &SmartFolderField::ALL),
            SmartFolderField::Name
        );
        assert_eq!(
            SmartFolderField::Name.offset(1, &SmartFolderField::ALL),
            SmartFolderField::SearchPaths
        );
        assert_eq!(
            SmartFolderField::ModifiedBefore.offset(1, &SmartFolderField::ALL),
            SmartFolderField::ModifiedBefore
        );
    }
}
