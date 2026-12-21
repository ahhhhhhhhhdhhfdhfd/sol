use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::fmt;

use mlua::prelude::*;

use chrono::format::{Item as ChronoFormatItem, StrftimeItems};
use chrono::prelude::*;
use chrono::{DateTime as ChronoDateTime, TimeDelta};
use chrono_lc::LocaleDate;

use crate::result::{DateTimeError, DateTimeResult};
use crate::values::DateTimeValues;

const DEFAULT_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const DEFAULT_LOCALE: &str = "en";

thread_local! {
    /// Last local time zone lookup, keyed by the UTC second.
    ///
    /// On Windows chrono resolves the local offset with
    /// `GetTimeZoneInformationForYear` on every conversion, which is a Win32
    /// call in the microsecond range. Offsets only change at DST
    /// transitions, which happen on whole seconds, so an offset cached for
    /// one UTC second is exact for every instant inside that second.
    static LOCAL_OFFSET: Cell<Option<(i64, FixedOffset)>> = const { Cell::new(None) };

    /// Reusable output buffer for the Lua-facing formatting methods.
    static FORMAT_BUF: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Offset of the local time zone at `utc`, memoized per UTC second.
fn local_offset_for(utc: NaiveDateTime) -> FixedOffset {
    let secs = utc.and_utc().timestamp();
    if let Some((cached_secs, offset)) = LOCAL_OFFSET.with(|cell| cell.get())
        && cached_secs == secs
    {
        return offset;
    }
    let offset = Local.offset_from_utc_datetime(&utc);
    LOCAL_OFFSET.with(|cell| cell.set(Some((secs, offset))));
    offset
}

/// Errors when `format` contains a token chrono cannot render.
///
/// chrono's delayed format panics on invalid tokens when it is displayed, so
/// every formatting entry point validates the format string first.
fn validate_format(format: &str) -> DateTimeResult<()> {
    if StrftimeItems::new(format).any(|item| matches!(item, ChronoFormatItem::Error)) {
        return Err(DateTimeError::InvalidFormat(format.to_string()));
    }
    Ok(())
}

/// Runs `f` with the thread's format buffer.
///
/// The buffer is taken out while `f` runs, so a reentrant call (a Lua
/// allocation inside `f` triggering a finalizer) just allocates its own;
/// the capacity is kept for the next call either way.
fn with_format_buf<R>(f: impl FnOnce(&mut String) -> R) -> R {
    let mut buf = FORMAT_BUF.with(|cell| std::mem::take(&mut *cell.borrow_mut()));
    buf.clear();
    let result = f(&mut buf);
    FORMAT_BUF.with(|cell| *cell.borrow_mut() = buf);
    result
}

/**
    An instant in time, stored as UTC, paired with the fixed UTC offset
    used when formatting it.

    Equality and ordering only ever compare the underlying instant, so
    the same moment formatted with different offsets still compares equal.
*/
#[derive(Debug, Clone, Copy)]
pub struct DateTime {
    // NOTE: We store this as the UTC time zone since it is the most commonly
    // used and getting the generics right for TimeZone is somewhat tricky,
    // but none of the method implementations below should rely on this tz
    inner: ChronoDateTime<Utc>,
    // Display-only offset; never affects the instant or comparisons.
    display_offset: FixedOffset,
}

impl PartialEq for DateTime {
    fn eq(&self, other: &Self) -> bool {
        self.inner == other.inner
    }
}

impl Eq for DateTime {}

impl PartialOrd for DateTime {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DateTime {
    fn cmp(&self, other: &Self) -> Ordering {
        self.inner.cmp(&other.inner)
    }
}

impl DateTime {
    fn from_chrono(inner: ChronoDateTime<Utc>) -> Self {
        Self {
            inner,
            display_offset: Utc.fix(),
        }
    }

    /**
        Creates a new `DateTime` struct representing the current moment in time.

        See [`chrono::DateTime::now`] for additional details.
    */
    #[must_use]
    pub fn now() -> Self {
        Self::from_chrono(Utc::now())
    }

    /**
        Creates a new `DateTime` struct representing the current moment in
        time, explicitly displayed in the universal (UTC) time zone.

        This is the same instant as [`DateTime::now`]; it exists so call
        sites can state which clock they mean.
    */
    #[must_use]
    pub fn now_utc() -> Self {
        Self::now()
    }

    /**
        Creates a new `DateTime` struct representing the current moment in
        time, displayed in the current local time zone.

        The instant is identical to [`DateTime::now_utc`]; only the offset
        used by [`DateTime::format_string`] differs.
    */
    #[must_use]
    pub fn now_local() -> Self {
        let inner = Utc::now();
        let display_offset = local_offset_for(inner.naive_utc());
        Self {
            inner,
            display_offset,
        }
    }

    /**
        Creates a new `DateTime` struct from the given `unix_timestamp`,
        which is a float of seconds passed since the UNIX epoch.

        This is somewhat unconventional, but fits our Luau interface and dynamic types quite well.
        To use this method the same way you would use a more traditional `from_unix_timestamp`
        that takes a `u64` of seconds or similar type, casting the value is sufficient:

        ```rust ignore
        DateTime::from_unix_timestamp_float(123456789u64 as f64)
        ```

        See [`chrono::DateTime::from_timestamp`] for additional details.

        # Errors

        Returns an error if the input value is out of range.
    */
    pub fn from_unix_timestamp_float(unix_timestamp: f64) -> DateTimeResult<Self> {
        // NaN and the infinities have no instant; `floor` + `as i64` would
        // silently turn NaN into the epoch.
        if !unix_timestamp.is_finite() {
            return Err(DateTimeError::OutOfRangeUnspecified);
        }
        // Floor (not trunc) so the fractional part is always in [0, 1);
        // with trunc, negative fractional timestamps would lose their
        // fraction and round-trip to the wrong instant.
        let whole_floor = unix_timestamp.floor();
        let mut whole = whole_floor as i64;
        let fract = unix_timestamp - whole_floor;
        // Whole seconds are exact - the fraction math only runs when there
        // is a fraction.
        let mut nanos = if fract == 0.0 {
            0
        } else {
            (fract * 1_000_000_000f64).round() as u32
        };
        if nanos >= 1_000_000_000 {
            nanos = 0;
            whole += 1;
        }
        // An f64 cannot represent every millisecond exactly: one ulp around
        // today's timestamps is ~240ns, so `ms / 1000` can round to a value
        // just below the millisecond. When a millisecond boundary is inside
        // the f64 rounding window it is the only millisecond the input can
        // denote - snap to it, so
        // `fromUnixTimestamp(ms / 1000).unixTimestampMillis == ms`.
        let millis = (unix_timestamp * 1000.0).round();
        let ulp = f64::from_bits(unix_timestamp.abs().to_bits() + 1) - unix_timestamp.abs();
        if fract != 0.0
            && millis.abs() < 9_007_199_254_740_992.0
            && (unix_timestamp * 1000.0 - millis).abs() <= ulp * 1000.0
        {
            whole = (millis / 1000.0).floor() as i64;
            nanos = ((millis - whole as f64 * 1000.0) * 1_000_000.0) as u32;
        }
        let inner = ChronoDateTime::<Utc>::from_timestamp(whole, nanos)
            .ok_or(DateTimeError::OutOfRangeUnspecified)?;
        Ok(Self::from_chrono(inner))
    }

    /**
        Transforms individual date & time values into a new
        `DateTime` struct, using the universal (UTC) time zone.

        See [`chrono::NaiveDate::from_ymd_opt`] and [`chrono::NaiveTime::from_hms_milli_opt`]
        for additional details and cases where this constructor may return an error.

        # Errors

        Returns an error if the date or time values are invalid.
    */
    pub fn from_universal_time(values: &DateTimeValues) -> DateTimeResult<Self> {
        let date = NaiveDate::from_ymd_opt(values.year, values.month, values.day)
            .ok_or(DateTimeError::InvalidDate)?;

        let time = NaiveTime::from_hms_milli_opt(
            values.hour,
            values.minute,
            values.second,
            values.millisecond,
        )
        .ok_or(DateTimeError::InvalidTime)?;

        let inner = Utc.from_utc_datetime(&NaiveDateTime::new(date, time));

        Ok(Self::from_chrono(inner))
    }

    /**
        Transforms individual date & time values into a new
        `DateTime` struct, using the current local time zone.

        See [`chrono::NaiveDate::from_ymd_opt`] and [`chrono::NaiveTime::from_hms_milli_opt`]
        for additional details and cases where this constructor may return an error.

        # Errors

        Returns an error if the date or time values are invalid or ambiguous.
    */
    pub fn from_local_time(values: &DateTimeValues) -> DateTimeResult<Self> {
        let date = NaiveDate::from_ymd_opt(values.year, values.month, values.day)
            .ok_or(DateTimeError::InvalidDate)?;

        let time = NaiveTime::from_hms_milli_opt(
            values.hour,
            values.minute,
            values.second,
            values.millisecond,
        )
        .ok_or(DateTimeError::InvalidTime)?;

        let local = Local
            .from_local_datetime(&NaiveDateTime::new(date, time))
            .single()
            .ok_or(DateTimeError::Ambiguous)?;

        Ok(Self {
            inner: local.with_timezone(&Utc),
            display_offset: *local.offset(),
        })
    }

    /**
        Formats the `DateTime` using the universal (UTC) time
        zone, the given format string, and the given locale.

        `format` and `locale` default to `"%Y-%m-%d %H:%M:%S"` and `"en"` respectively.

        See [`chrono_lc::DateTime::formatl`] for additional details.
    */
    pub fn format_string_local(
        &self,
        format: Option<&str>,
        locale: Option<&str>,
    ) -> DateTimeResult<String> {
        let format = format.unwrap_or(DEFAULT_FORMAT);
        validate_format(format)?;
        Ok(self
            .inner
            .with_timezone(&local_offset_for(self.inner.naive_utc()))
            .formatl(format, locale.unwrap_or(DEFAULT_LOCALE))
            .to_string())
    }

    /**
        Formats the `DateTime` using the universal (UTC) time
        zone, the given format string, and the given locale.

        `format` and `locale` default to `"%Y-%m-%d %H:%M:%S"` and `"en"` respectively.

        See [`chrono_lc::DateTime::formatl`] for additional details.
    */
    pub fn format_string_universal(
        &self,
        format: Option<&str>,
        locale: Option<&str>,
    ) -> DateTimeResult<String> {
        let format = format.unwrap_or(DEFAULT_FORMAT);
        validate_format(format)?;
        Ok(self
            .inner
            .with_timezone(&Utc)
            .formatl(format, locale.unwrap_or(DEFAULT_LOCALE))
            .to_string())
    }

    /**
        Formats the `DateTime` using the given format string and the
        offset this value is currently displayed with.

        The full `strftime`-inspired token set is supported, including
        `%Y`, `%m`, `%d`, `%H`, `%M`, `%S`, `%z` (numeric UTC offset), and
        `%s` (UNIX timestamp).

        See [`chrono::format::strftime`] for a full list of tokens.

        # Errors

        Returns an error if the format string contains an invalid token.
    */
    pub fn format_string(&self, format: &str) -> DateTimeResult<String> {
        let mut out = String::new();
        self.write_formatted(&mut out, format)?;
        Ok(out)
    }

    /// Writes this value formatted with `format` into `out`.
    fn write_formatted(&self, out: &mut impl fmt::Write, format: &str) -> DateTimeResult<()> {
        // chrono renders invalid tokens as a panic when the delayed format
        // is displayed, so validate before formatting anything. The items are
        // kept so the format string is only walked once.
        let items: Vec<ChronoFormatItem> = StrftimeItems::new(format).collect();
        if items.iter().any(|item| matches!(item, ChronoFormatItem::Error)) {
            return Err(DateTimeError::InvalidFormat(format.to_string()));
        }
        write!(
            out,
            "{}",
            self.inner
                .with_timezone(&self.display_offset)
                .format_with_items(items.iter())
        )
        .map_err(|_| DateTimeError::InvalidFormat(format.to_string()))
    }

    /**
        Parses a time string into a new `DateTime` struct.

        When `format` is not provided this accepts RFC 3339, RFC 2822, and
        the common ISO 8601 shapes `%Y-%m-%dT%H:%M:%S`, `%Y-%m-%d %H:%M:%S`,
        and `%Y-%m-%d` (midnight UTC for the date-only form).

        When `format` is provided it is a `strftime`-inspired format string;
        an offset token such as `%z` keeps the parsed offset for formatting,
        otherwise UTC is assumed.

        # Errors

        Returns an error if the input string does not match the format.
    */
    pub fn parse(date: impl AsRef<str>, format: Option<&str>) -> DateTimeResult<Self> {
        let date = date.as_ref();
        match format {
            Some(format) => Self::parse_with_format(date, format),
            None => Self::parse_auto(date),
        }
    }

    fn parse_auto(date: &str) -> DateTimeResult<Self> {
        if let Ok(parsed) = ChronoDateTime::parse_from_rfc3339(date) {
            return Ok(Self {
                inner: parsed.with_timezone(&Utc),
                display_offset: *parsed.offset(),
            });
        }
        if let Ok(parsed) = ChronoDateTime::parse_from_rfc2822(date) {
            return Ok(Self {
                inner: parsed.with_timezone(&Utc),
                display_offset: *parsed.offset(),
            });
        }
        for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
            if let Ok(naive) = NaiveDateTime::parse_from_str(date, format) {
                return Ok(Self::from_chrono(Utc.from_utc_datetime(&naive)));
            }
        }
        if let Ok(naive_date) = NaiveDate::parse_from_str(date, "%Y-%m-%d") {
            let naive = naive_date
                .and_hms_opt(0, 0, 0)
                .ok_or(DateTimeError::InvalidTime)?;
            return Ok(Self::from_chrono(Utc.from_utc_datetime(&naive)));
        }
        // Nothing matched; surface the RFC 3339 error since that is the
        // primary format this function is meant to accept.
        Err(ChronoDateTime::parse_from_rfc3339(date)
            .expect_err("date should have failed to parse")
            .into())
    }

    fn parse_with_format(date: &str, format: &str) -> DateTimeResult<Self> {
        if let Ok(parsed) = ChronoDateTime::parse_from_str(date, format) {
            return Ok(Self {
                inner: parsed.with_timezone(&Utc),
                display_offset: *parsed.offset(),
            });
        }
        if let Ok(naive) = NaiveDateTime::parse_from_str(date, format) {
            return Ok(Self::from_chrono(Utc.from_utc_datetime(&naive)));
        }
        if let Ok(naive_date) = NaiveDate::parse_from_str(date, format) {
            let naive = naive_date
                .and_hms_opt(0, 0, 0)
                .ok_or(DateTimeError::InvalidTime)?;
            return Ok(Self::from_chrono(Utc.from_utc_datetime(&naive)));
        }
        Err(NaiveDateTime::parse_from_str(date, format)
            .expect_err("date should have failed to parse")
            .into())
    }

    /**
        Parses a time string in the RFC 3339 format, such as
        `1996-12-19T16:39:57-08:00`, into a new `DateTime` struct.

        See [`chrono::DateTime::parse_from_rfc3339`] for additional details.

        # Errors

        Returns an error if the input string is not a valid RFC 3339 date-time.
    */
    pub fn from_rfc_3339(date: impl AsRef<str>) -> DateTimeResult<Self> {
        let parsed = ChronoDateTime::parse_from_rfc3339(date.as_ref())?;
        Ok(Self {
            inner: parsed.with_timezone(&Utc),
            display_offset: *parsed.offset(),
        })
    }

    /**
        Parses a time string in the RFC 2822 format, such as
        `Tue, 1 Jul 2003 10:52:37 +0200`, into a new `DateTime` struct.

        See [`chrono::DateTime::parse_from_rfc2822`] for additional details.

        # Errors

        Returns an error if the input string is not a valid RFC 2822 date-time.
    */
    pub fn from_rfc_2822(date: impl AsRef<str>) -> DateTimeResult<Self> {
        let parsed = ChronoDateTime::parse_from_rfc2822(date.as_ref())?;
        Ok(Self {
            inner: parsed.with_timezone(&Utc),
            display_offset: *parsed.offset(),
        })
    }

    /**
        Returns a new `DateTime` for the same instant, displayed using the
        current local time zone offset.
    */
    #[must_use]
    pub fn to_local(self) -> Self {
        let display_offset = local_offset_for(self.inner.naive_utc());
        Self {
            display_offset,
            ..self
        }
    }

    /**
        Returns a new `DateTime` for the same instant, displayed using the
        universal (UTC) time zone.
    */
    #[must_use]
    pub fn to_utc(self) -> Self {
        Self {
            display_offset: Utc.fix(),
            ..self
        }
    }

    /**
        Returns a new `DateTime` shifted forward by `seconds`.

        Fractional seconds are kept to millisecond precision.

        # Errors

        Returns an error if `seconds` is not finite, or the result is out of range.
    */
    pub fn add_seconds(self, seconds: f64) -> DateTimeResult<Self> {
        let delta = duration_from_seconds(seconds)?;
        let inner = self
            .inner
            .checked_add_signed(delta)
            .ok_or(DateTimeError::OutOfRangeUnspecified)?;
        Ok(Self { inner, ..self })
    }

    /**
        Returns a new `DateTime` shifted backward by `seconds`.

        Fractional seconds are kept to millisecond precision.

        # Errors

        Returns an error if `seconds` is not finite, or the result is out of range.
    */
    pub fn sub_seconds(self, seconds: f64) -> DateTimeResult<Self> {
        self.add_seconds(-seconds)
    }

    /**
        Returns the number of seconds between this `DateTime` and `other`,
        positive when `self` is the later instant.

        Precision is milliseconds, matching the rest of this type.
    */
    #[must_use]
    pub fn seconds_since(self, other: Self) -> f64 {
        let delta = self.inner.signed_duration_since(other.inner);
        delta.num_milliseconds() as f64 / 1000.0
    }

    /**
        Extracts individual date & time values from this
        `DateTime`, using the current local time zone.
    */
    #[must_use]
    pub fn to_local_time(self) -> DateTimeValues {
        DateTimeValues::from(self.inner.with_timezone(&local_offset_for(self.inner.naive_utc())))
    }

    /**
        Extracts individual date & time values from this
        `DateTime`, using the universal (UTC) time zone.
    */
    #[must_use]
    pub fn to_universal_time(self) -> DateTimeValues {
        DateTimeValues::from(self.inner.with_timezone(&Utc))
    }

    /**
        Formats a time string in the RFC 3339 format, such as `1996-12-19T16:39:57-08:00`.

        See [`chrono::DateTime::to_rfc3339`] for additional details.
    */
    #[must_use]
    pub fn to_rfc_3339(self) -> String {
        self.inner.to_rfc3339()
    }

    /**
        Formats a time string in the RFC 2822 format, such as `Tue, 1 Jul 2003 10:52:37 +0200`.

        See [`chrono::DateTime::to_rfc2822`] for additional details.
    */
    #[must_use]
    pub fn to_rfc_2822(self) -> String {
        self.inner.to_rfc2822()
    }
}

fn duration_from_seconds(seconds: f64) -> DateTimeResult<TimeDelta> {
    if !seconds.is_finite() {
        return Err(DateTimeError::InvalidDuration);
    }
    let millis = (seconds * 1000.0).round();
    if millis.abs() > i64::MAX as f64 {
        return Err(DateTimeError::OutOfRangeUnspecified);
    }
    TimeDelta::try_milliseconds(millis as i64).ok_or(DateTimeError::OutOfRangeUnspecified)
}

impl LuaUserData for DateTime {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("unixTimestamp", |_, this| Ok(this.inner.timestamp()));
        fields.add_field_method_get("unixTimestampMillis", |_, this| {
            Ok(this.inner.timestamp_millis())
        });
        fields.add_field_method_get("utcOffset", |_, this| {
            Ok(this.display_offset.local_minus_utc())
        });
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        // Metamethods to compare DateTime as instants in time
        methods.add_meta_method(
            LuaMetaMethod::Eq,
            |_, this: &Self, other: LuaUserDataRef<Self>| Ok(this.eq(&other)),
        );
        methods.add_meta_method(
            LuaMetaMethod::Lt,
            |_, this: &Self, other: LuaUserDataRef<Self>| {
                Ok(matches!(this.cmp(&other), Ordering::Less))
            },
        );
        methods.add_meta_method(
            LuaMetaMethod::Le,
            |_, this: &Self, other: LuaUserDataRef<Self>| {
                Ok(matches!(this.cmp(&other), Ordering::Less | Ordering::Equal))
            },
        );
        // Adding a number shifts the instant by that many seconds
        methods.add_meta_method(LuaMetaMethod::Add, |lua, this: &Self, other: LuaValue| {
            let seconds = f64::from_lua(other, lua)?;
            Ok(this.add_seconds(seconds)?)
        });
        // Subtracting a DateTime yields seconds between them,
        // subtracting a number shifts the instant back
        methods.add_meta_method(LuaMetaMethod::Sub, |lua, this: &Self, other: LuaValue| {
            if let LuaValue::UserData(ud) = &other
                && let Ok(other) = ud.borrow::<Self>()
            {
                return Ok(LuaValue::Number(this.seconds_since(*other)));
            }
            let seconds = f64::from_lua(other, lua)?;
            Ok(LuaValue::UserData(
                lua.create_userdata(this.sub_seconds(seconds)?)?,
            ))
        });
        // Normal methods
        methods.add_method("toIsoDate", |_, this, ()| Ok(this.to_rfc_3339())); // FUTURE: Remove this rfc3339 alias method
        methods.add_method("toRfc3339", |_, this, ()| Ok(this.to_rfc_3339()));
        methods.add_method("toRfc2822", |_, this, ()| Ok(this.to_rfc_2822()));
        methods.add_method(
            "formatUniversalTime",
            |_, this, (format, locale): (Option<String>, Option<String>)| {
                Ok(this.format_string_universal(format.as_deref(), locale.as_deref())?)
            },
        );
        methods.add_method(
            "formatLocalTime",
            |_, this, (format, locale): (Option<String>, Option<String>)| {
                Ok(this.format_string_local(format.as_deref(), locale.as_deref())?)
            },
        );
        methods.add_method("format", |lua, this, format: String| {
            // Format into the reusable buffer and copy once into the VM;
            // the intermediate Rust string allocation is not needed.
            with_format_buf(|buf| {
                this.write_formatted(buf, &format)?;
                lua.create_string(buf.as_bytes())
            })
        });
        methods.add_method("addSeconds", |_, this, seconds: f64| {
            Ok(this.add_seconds(seconds)?)
        });
        methods.add_method("subSeconds", |_, this, seconds: f64| {
            Ok(this.sub_seconds(seconds)?)
        });
        methods.add_method("secondsSince", |_, this, other: LuaUserDataRef<Self>| {
            Ok(this.seconds_since(*other))
        });
        methods.add_method("toLocal", |_, this: &Self, ()| Ok(this.to_local()));
        methods.add_method("toUtc", |_, this: &Self, ()| Ok(this.to_utc()));
        methods.add_method("toUniversalTime", |_, this: &Self, ()| {
            Ok(this.to_universal_time())
        });
        methods.add_method("toLocalTime", |_, this: &Self, ()| Ok(this.to_local_time()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> DateTime {
        DateTime::parse(s, None).expect("string should parse")
    }

    #[test]
    fn parse_rfc3339_keeps_offset_for_display() {
        let parsed = parse("2024-03-15T10:30:45+05:30");
        let expected = ChronoDateTime::parse_from_rfc3339("2024-03-15T10:30:45+05:30").unwrap();
        assert_eq!(parsed.inner.timestamp(), expected.timestamp());
        assert_eq!(parsed.display_offset.local_minus_utc(), 5 * 3600 + 30 * 60);
    }

    #[test]
    fn parse_iso_fallback() {
        let parsed = parse("2024-03-15 10:30:45");
        assert_eq!(
            parsed.format_string("%Y-%m-%d %H:%M:%S").unwrap(),
            "2024-03-15 10:30:45"
        );
        let fractional = parse("2024-03-15T10:30:45.123");
        assert_eq!(fractional.inner.timestamp_subsec_millis(), 123);
        let date_only = parse("2024-03-15");
        assert_eq!(date_only.format_string("%H:%M:%S").unwrap(), "00:00:00");
    }

    #[test]
    fn parse_with_format_roundtrip() {
        let parsed = DateTime::parse("15/03/2024 10:30", Some("%d/%m/%Y %H:%M")).unwrap();
        assert_eq!(
            parsed.format_string("%Y-%m-%d %H:%M").unwrap(),
            "2024-03-15 10:30"
        );
    }

    #[test]
    fn parse_rejects_garbage() {
        assert!(DateTime::parse("not a date", None).is_err());
        assert!(DateTime::parse("2024-03-15", Some("%d/%m/%Y")).is_err());
    }

    #[test]
    fn format_subset() {
        let epoch = DateTime::from_unix_timestamp_float(0.0).unwrap();
        assert_eq!(
            epoch.format_string("%Y-%m-%d %H:%M:%S %z %s").unwrap(),
            "1970-01-01 00:00:00 +0000 0"
        );
    }

    #[test]
    fn format_uses_display_offset() {
        let parsed = parse("2024-03-15T10:30:45+05:30");
        assert_eq!(parsed.format_string("%z").unwrap(), "+0530");
        assert_eq!(parsed.format_string("%H").unwrap(), "10");
        assert_eq!(parsed.to_utc().format_string("%H").unwrap(), "05");
    }

    #[test]
    fn format_rejects_invalid_token() {
        let epoch = DateTime::from_unix_timestamp_float(0.0).unwrap();
        assert!(epoch.format_string("%Q").is_err());
    }

    #[test]
    fn comparisons_ignore_display_offset() {
        let a = parse("2024-01-01T00:00:00Z");
        let b = parse("2024-01-01T05:00:00+05:00");
        assert_eq!(a, b);
        assert!(!(a < b));
    }

    #[test]
    fn add_sub_and_difference() {
        let a = DateTime::from_unix_timestamp_float(0.0).unwrap();
        let b = DateTime::from_unix_timestamp_float(3600.0).unwrap();
        assert_eq!(b.seconds_since(a), 3600.0);
        assert_eq!(a.add_seconds(90.5).unwrap().seconds_since(a), 90.5);
        assert_eq!(b.sub_seconds(90.5).unwrap().seconds_since(a), 3509.5);
    }

    #[test]
    fn add_rejects_non_finite() {
        let a = DateTime::now();
        assert!(a.add_seconds(f64::NAN).is_err());
        assert!(a.add_seconds(f64::INFINITY).is_err());
    }

    #[test]
    fn to_local_and_back_is_coherent() {
        let a = DateTime::from_unix_timestamp_float(1693115659.0).unwrap();
        let local = a.to_local();
        let expected = Local.offset_from_utc_datetime(&a.inner.naive_utc());
        assert_eq!(local.display_offset, expected);
        assert_eq!(local.to_utc().display_offset, Utc.fix());
        assert_eq!(local.inner, a.inner);
    }

    #[test]
    fn negative_fractional_timestamp() {
        let a = DateTime::from_unix_timestamp_float(-1.5).unwrap();
        assert_eq!(a.inner.timestamp(), -2);
        assert_eq!(a.inner.timestamp_subsec_millis(), 500);
    }
}
