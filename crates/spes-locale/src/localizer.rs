use crate::{Catalog, Locale};
use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource, FluentValue};
use fluent_langneg::{NegotiationStrategy, negotiate_languages};
use icu_calendar::Iso;
use icu_datetime::fieldsets;
use icu_datetime::input as icu_input;
use icu_datetime::{DateTimeFormatter, NoCalendarFormatter};
use icu_decimal::input::{Decimal, FloatPrecision};
use icu_decimal::{DecimalFormatter, DecimalFormatterPreferences};
use std::collections::BTreeMap;
use time::{Date, Time, Weekday};
use unic_langid::LanguageIdentifier;
use writeable::Writeable;

pub const MESSAGE_VALIDATION_SELECTION_REQUIRED: &str = "spes-validation-selection-required";
pub const MESSAGE_VALIDATION_REQUIRED: &str = "spes-validation-required";
pub const MESSAGE_VALIDATION_TOO_SHORT: &str = "spes-validation-too-short";
pub const MESSAGE_VALIDATION_TOO_LONG: &str = "spes-validation-too-long";
pub const MESSAGE_VALIDATION_PATTERN: &str = "spes-validation-pattern";
pub const MESSAGE_VALIDATION_DATE_BEFORE_MIN: &str = "spes-validation-date-before-min";
pub const MESSAGE_VALIDATION_DATE_AFTER_MAX: &str = "spes-validation-date-after-max";
pub const MESSAGE_VALIDATION_TIME_BEFORE_MIN: &str = "spes-validation-time-before-min";
pub const MESSAGE_VALIDATION_TIME_AFTER_MAX: &str = "spes-validation-time-after-max";
pub const MESSAGE_VALIDATION_DATETIME_BEFORE_MIN: &str = "spes-validation-datetime-before-min";
pub const MESSAGE_VALIDATION_DATETIME_AFTER_MAX: &str = "spes-validation-datetime-after-max";
pub const MESSAGE_DATE_CHOOSE: &str = "spes-date-choose";
pub const MESSAGE_DATE_PREVIOUS_MONTH: &str = "spes-date-previous-month";
pub const MESSAGE_DATE_NEXT_MONTH: &str = "spes-date-next-month";
pub const MESSAGE_EDIT_UNDO: &str = "spes-edit-undo";
pub const MESSAGE_EDIT_REDO: &str = "spes-edit-redo";
pub const MESSAGE_EDIT_CUT: &str = "spes-edit-cut";
pub const MESSAGE_EDIT_COPY: &str = "spes-edit-copy";
pub const MESSAGE_EDIT_PASTE: &str = "spes-edit-paste";
pub const MESSAGE_EDIT_SELECT_ALL: &str = "spes-edit-select-all";
pub const MESSAGE_EDIT_NO_SUGGESTIONS: &str = "spes-edit-no-suggestions";

const BUILTIN_MESSAGES: &str = "\
spes-validation-selection-required = selection is required
spes-validation-required = value is required
spes-validation-too-short = value is too short
spes-validation-too-long = value is too long
spes-validation-pattern = value does not match the required pattern
spes-validation-date-before-min = date is before minimum
spes-validation-date-after-max = date is after maximum
spes-validation-time-before-min = time is before minimum
spes-validation-time-after-max = time is after maximum
spes-validation-datetime-before-min = datetime is before minimum
spes-validation-datetime-after-max = datetime is after maximum
spes-date-choose = Choose date
spes-date-previous-month = Previous month
spes-date-next-month = Next month
spes-edit-undo = Undo
spes-edit-redo = Redo
spes-edit-cut = Cut
spes-edit-copy = Copy
spes-edit-paste = Paste
spes-edit-select-all = Select all
spes-edit-no-suggestions = No suggestions
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Length {
    Short,
    Medium,
    Long,
}

impl Length {
    pub fn parse(name: &str) -> Self {
        match name {
            "short" => Self::Short,
            "medium" => Self::Medium,
            "long" => Self::Long,
            other => panic!("unknown locale format length {other:?}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MessageArg {
    Text(String),
    Integer(i64),
    Float(f64),
}

struct Formatters {
    date_short: DateTimeFormatter<fieldsets::YMD>,
    date_medium: DateTimeFormatter<fieldsets::YMD>,
    date_long: DateTimeFormatter<fieldsets::YMD>,
    month_year: DateTimeFormatter<fieldsets::YM>,
    weekday_short: DateTimeFormatter<fieldsets::E>,
    time_short: NoCalendarFormatter<fieldsets::T>,
    time_medium: NoCalendarFormatter<fieldsets::T>,
    time_long: NoCalendarFormatter<fieldsets::T>,
    datetime_short: DateTimeFormatter<fieldsets::YMDT>,
    datetime_medium: DateTimeFormatter<fieldsets::YMDT>,
    datetime_long: DateTimeFormatter<fieldsets::YMDT>,
    number: DecimalFormatter,
}

pub struct Localizer {
    locale: Locale,
    bundles: Vec<FluentBundle<FluentResource>>,
    formatters: Formatters,
}

impl Default for Localizer {
    fn default() -> Self {
        Self::new(&Catalog::default(), Locale::en_us())
    }
}

impl Localizer {
    pub fn new(catalog: &Catalog, locale: Locale) -> Self {
        let mut available: Vec<LanguageIdentifier> = Vec::new();
        let mut push = |identifier: LanguageIdentifier| {
            if !available.contains(&identifier) {
                available.push(identifier);
            }
        };
        for available_locale in catalog.locales() {
            push(available_locale.identifier());
        }
        push(catalog.default_locale().identifier());
        push(Locale::en_us().identifier());
        let mut bundles: BTreeMap<String, FluentBundle<FluentResource>> = BTreeMap::new();
        for identifier in &available {
            let mut bundle: FluentBundle<FluentResource> =
                FluentBundle::new_concurrent(vec![identifier.clone()]);
            bundle.set_use_isolating(false);
            let builtins = FluentResource::try_new(BUILTIN_MESSAGES.to_string())
                .expect("the built-in message catalog is valid Fluent");
            bundle
                .add_resource(builtins)
                .expect("the built-in message identifiers are unique");
            let tag = Locale::parse(&identifier.to_string());
            if let Some(messages) = catalog.messages(&tag) {
                let resource =
                    FluentResource::try_new(message_source(messages)).unwrap_or_else(|errors| {
                        panic!("the {tag} messages are valid Fluent: {errors:?}")
                    });
                bundle.add_resource_overriding(resource);
            }
            bundles.insert(tag.as_str().to_string(), bundle);
        }
        let requested = locale.identifier();
        let default = catalog.default_locale().identifier();
        let chain: Vec<String> = negotiate_languages(
            &[requested],
            &available,
            Some(&default),
            NegotiationStrategy::Filtering,
        )
        .into_iter()
        .map(|identifier| Locale::parse(&identifier.to_string()).as_str().to_string())
        .collect();
        let bundles: Vec<FluentBundle<FluentResource>> = chain
            .into_iter()
            .filter_map(|tag| bundles.remove(&tag))
            .collect();
        let icu_locale = locale.icu();
        let datetime_prefs = icu_datetime::DateTimeFormatterPreferences::from(icu_locale.clone());
        let decimal_prefs = DecimalFormatterPreferences::from(icu_locale);
        let formatters = Formatters {
            date_short: DateTimeFormatter::try_new(datetime_prefs, fieldsets::YMD::short())
                .expect("compiled date data exists for the requested locale"),
            date_medium: DateTimeFormatter::try_new(datetime_prefs, fieldsets::YMD::medium())
                .expect("compiled date data exists for the requested locale"),
            date_long: DateTimeFormatter::try_new(datetime_prefs, fieldsets::YMD::long())
                .expect("compiled date data exists for the requested locale"),
            month_year: DateTimeFormatter::try_new(datetime_prefs, fieldsets::YM::long())
                .expect("compiled month data exists for the requested locale"),
            weekday_short: DateTimeFormatter::try_new(datetime_prefs, fieldsets::E::short())
                .expect("compiled weekday data exists for the requested locale"),
            time_short: NoCalendarFormatter::try_new(datetime_prefs, fieldsets::T::hm())
                .expect("compiled time data exists for the requested locale"),
            time_medium: NoCalendarFormatter::try_new(datetime_prefs, fieldsets::T::hms())
                .expect("compiled time data exists for the requested locale"),
            time_long: NoCalendarFormatter::try_new(datetime_prefs, fieldsets::T::long())
                .expect("compiled time data exists for the requested locale"),
            datetime_short: DateTimeFormatter::try_new(datetime_prefs, fieldsets::YMDT::short())
                .expect("compiled datetime data exists for the requested locale"),
            datetime_medium: DateTimeFormatter::try_new(datetime_prefs, fieldsets::YMDT::medium())
                .expect("compiled datetime data exists for the requested locale"),
            datetime_long: DateTimeFormatter::try_new(datetime_prefs, fieldsets::YMDT::long())
                .expect("compiled datetime data exists for the requested locale"),
            number: DecimalFormatter::try_new(decimal_prefs, Default::default())
                .expect("compiled decimal data exists for the requested locale"),
        };
        Self {
            locale,
            bundles,
            formatters,
        }
    }

    pub fn locale(&self) -> &Locale {
        &self.locale
    }

    pub fn message(&self, key: &str) -> String {
        self.format_message(key, &[])
    }

    pub fn format_message(&self, key: &str, arguments: &[(String, MessageArg)]) -> String {
        let mut args = FluentArgs::new();
        for (name, value) in arguments {
            match value {
                MessageArg::Text(text) => args.set(name.as_str(), FluentValue::from(text.as_str())),
                MessageArg::Integer(value) => args.set(name.as_str(), FluentValue::from(*value)),
                MessageArg::Float(value) => args.set(name.as_str(), FluentValue::from(*value)),
            }
        }
        for bundle in &self.bundles {
            let Some(message) = bundle.get_message(key) else {
                continue;
            };
            let pattern = message
                .value()
                .unwrap_or_else(|| panic!("the message {key:?} has a value"));
            let mut errors = Vec::new();
            let formatted = bundle.format_pattern(pattern, Some(&args), &mut errors);
            assert!(
                errors.is_empty(),
                "the message {key:?} formats without errors: {errors:?}"
            );
            return formatted.into_owned();
        }
        panic!("the message {key:?} is defined for locale {}", self.locale);
    }

    fn icu_date(date: Date) -> icu_input::Date<Iso> {
        icu_input::Date::try_new_iso(date.year(), date.month() as u8, date.day())
            .expect("a calendar date converts to an ISO date")
    }

    fn icu_time(time: Time) -> icu_input::Time {
        icu_input::Time::try_new(time.hour(), time.minute(), time.second(), time.nanosecond())
            .expect("a clock time converts to an ICU time")
    }

    pub fn format_date(&self, date: Date, length: Length) -> String {
        let date = Self::icu_date(date);
        let formatter = match length {
            Length::Short => &self.formatters.date_short,
            Length::Medium => &self.formatters.date_medium,
            Length::Long => &self.formatters.date_long,
        };
        formatter.format(&date).write_to_string().into_owned()
    }

    pub fn format_time(&self, time: Time, length: Length) -> String {
        let time = Self::icu_time(time);
        let formatter = match length {
            Length::Short => &self.formatters.time_short,
            Length::Medium => &self.formatters.time_medium,
            Length::Long => &self.formatters.time_long,
        };
        formatter.format(&time).write_to_string().into_owned()
    }

    pub fn format_datetime(&self, date: Date, time: Time, length: Length) -> String {
        let datetime = icu_input::DateTime {
            date: Self::icu_date(date),
            time: Self::icu_time(time),
        };
        let formatter = match length {
            Length::Short => &self.formatters.datetime_short,
            Length::Medium => &self.formatters.datetime_medium,
            Length::Long => &self.formatters.datetime_long,
        };
        formatter.format(&datetime).write_to_string().into_owned()
    }

    pub fn format_month_year(&self, year: i32, month: u8) -> String {
        let date = icu_input::Date::try_new_iso(year, month, 1)
            .expect("a calendar month has a valid first day");
        self.formatters
            .month_year
            .format(&date)
            .write_to_string()
            .into_owned()
    }

    pub fn format_weekday_short(&self, weekday: Weekday) -> String {
        let day = 1 + weekday.number_days_from_monday();
        let date = icu_input::Date::try_new_iso(2024, 1, day)
            .expect("the reference week is a valid calendar week");
        self.formatters
            .weekday_short
            .format(&date)
            .write_to_string()
            .into_owned()
    }

    pub fn format_number(&self, value: i64) -> String {
        let decimal = Decimal::from(value);
        self.formatters
            .number
            .format(&decimal)
            .write_to_string()
            .into_owned()
    }

    pub fn format_float(&self, value: f64) -> String {
        let decimal = Decimal::try_from_f64(value, FloatPrecision::RoundTrip)
            .expect("a finite float converts to a decimal");
        self.formatters
            .number
            .format(&decimal)
            .write_to_string()
            .into_owned()
    }
}

fn message_source(messages: &BTreeMap<String, String>) -> String {
    let mut source = String::new();
    for (key, pattern) in messages {
        source.push_str(key);
        source.push_str(" =");
        let pattern = pattern.trim();
        let mut lines = pattern.lines();
        if let Some(first) = lines.next() {
            source.push(' ');
            source.push_str(first.trim_start());
        }
        for line in lines {
            source.push('\n');
            source.push_str("    ");
            source.push_str(line.trim_start());
        }
        source.push('\n');
    }
    source
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Catalog {
        let mut catalog = Catalog::new(Locale::parse("en-US"));
        catalog.insert_message(
            Locale::parse("en-US"),
            "items",
            "{ $count ->\n[one] { $count } item\n*[other] { $count } items\n}",
        );
        catalog.insert_message(Locale::parse("zh-CN"), "items", "共 { $count } 项");
        catalog
    }

    #[test]
    fn falls_back_and_formats_plural_messages() {
        let catalog = catalog();
        let english = Localizer::new(&catalog, Locale::parse("en-US"));
        assert_eq!(
            english.format_message("items", &[("count".to_string(), MessageArg::Integer(1))]),
            "1 item"
        );
        assert_eq!(
            english.format_message("items", &[("count".to_string(), MessageArg::Integer(3))]),
            "3 items"
        );
        let chinese = Localizer::new(&catalog, Locale::parse("zh-CN"));
        assert_eq!(
            chinese.format_message("items", &[("count".to_string(), MessageArg::Integer(2))]),
            "共 2 项"
        );
        assert_eq!(
            chinese.message(MESSAGE_VALIDATION_REQUIRED),
            "value is required"
        );
        let french = Localizer::new(&catalog, Locale::parse("fr-FR"));
        assert_eq!(
            french.format_message("items", &[("count".to_string(), MessageArg::Integer(2))]),
            "2 items"
        );
    }

    #[test]
    fn formats_dates_times_numbers_and_weekdays_by_locale() {
        let catalog = Catalog::default();
        let english = Localizer::new(&catalog, Locale::parse("en-US"));
        let date = Date::from_calendar_date(2026, time::Month::January, 15).unwrap();
        assert_eq!(english.format_date(date, Length::Long), "January 15, 2026");
        assert_eq!(english.format_month_year(2026, 1), "January 2026");
        assert_eq!(english.format_number(1234), "1,234");
        assert_eq!(english.format_float(1234.5), "1,234.5");
        assert_eq!(english.format_weekday_short(Weekday::Monday), "Mon");
        let chinese = Localizer::new(&catalog, Locale::parse("zh-CN"));
        let localized = chinese.format_date(date, Length::Long);
        assert!(localized.contains("2026") && localized.contains("15"));
        assert_ne!(localized, "January 15, 2026");
        let german = Localizer::new(&catalog, Locale::parse("de-DE"));
        assert_eq!(german.format_number(1234), "1.234");
        let afternoon = Time::from_hms(15, 4, 5).unwrap();
        assert_eq!(
            english.format_time(afternoon, Length::Short),
            "3:04\u{202f}PM"
        );
        assert!(
            english
                .format_datetime(date, afternoon, Length::Short)
                .starts_with("1/15/26, 3:04")
        );
    }
}
