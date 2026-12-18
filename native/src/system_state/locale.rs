//! Locale names and format patterns as the OS gives them, turned into BCP 47 tags and Unicode
//! (CLDR) date pattern syntax, the syntax ICU and `Intl` use: Windows' date and time pictures,
//! POSIX locale names and strftime formats.
#![cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]

/// A pattern being written: fields as they are, literal text quoted where CLDR needs it.
#[derive(Default)]
struct Pattern {
    out: String,
    literal: String,
}

impl Pattern {
    fn literal(&mut self, c: char) {
        self.literal.push(c);
    }

    fn field(&mut self, field: &str) {
        self.flush();
        self.out.push_str(field);
    }

    fn flush(&mut self) {
        let text = std::mem::take(&mut self.literal);
        let letter = |c: char| c.is_ascii_alphabetic();
        if let (Some(start), Some(last)) = (text.find(letter), text.rfind(letter)) {
            let end = last + 1;
            self.out.push_str(&text[..start].replace('\'', "''"));
            self.out.push('\'');
            self.out.push_str(&text[start..end].replace('\'', "''"));
            self.out.push('\'');
            self.out.push_str(&text[end..].replace('\'', "''"));
        } else {
            self.out.push_str(&text.replace('\'', "''"));
        }
    }

    fn finish(mut self) -> String {
        self.flush();
        self.out
    }
}

/// A Windows date or time picture (`dddd, d' de 'MMMM' de 'yyyy`, `h:mm tt`) in CLDR syntax.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) fn windows_to_cldr(picture: &str) -> String {
    let chars: Vec<char> = picture.chars().collect();
    let mut pattern = Pattern::default();
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c == '\'' {
            index += 1;
            while index < chars.len() {
                if chars[index] == '\'' {
                    if chars.get(index + 1) == Some(&'\'') {
                        pattern.literal('\'');
                        index += 2;
                        continue;
                    }
                    index += 1;
                    break;
                }
                pattern.literal(chars[index]);
                index += 1;
            }
            continue;
        }
        let run = chars[index..].iter().take_while(|&&next| next == c).count();
        index += run;
        let field = match (c, run) {
            ('d', 1) => "d",
            ('d', 2) => "dd",
            ('d', 3) => "EEE",
            ('d', _) => "EEEE",
            ('M', 1) => "M",
            ('M', 2) => "MM",
            ('M', 3) => "MMM",
            ('M', _) => "MMMM",
            ('y', 1 | 2) => "yy",
            ('y', _) => "y",
            ('g', _) => "G",
            ('h', 1) => "h",
            ('h', _) => "hh",
            ('H', 1) => "H",
            ('H', _) => "HH",
            ('m', 1) => "m",
            ('m', _) => "mm",
            ('s', 1) => "s",
            ('s', _) => "ss",
            ('t', 1) => "aaaaa",
            ('t', _) => "a",
            _ => {
                for _ in 0..run {
                    pattern.literal(c);
                }
                continue;
            }
        };
        pattern.field(field);
    }
    pattern.finish()
}

/// A strftime format (`%d/%m/%Y`, `%r`) in CLDR syntax. glibc's flags (`%-d`) and the `E`/`O`
/// modifiers are read; conversions with no CLDR field (`%C`, `%u`) are left out.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn strftime_to_cldr(format: &str) -> String {
    let mut pattern = Pattern::default();
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            pattern.literal(if c == '\n' || c == '\t' { ' ' } else { c });
            continue;
        }
        let mut unpadded = false;
        while let Some(&flag) = chars.peek() {
            if !matches!(flag, '-' | '_' | '0' | '^' | '#') {
                break;
            }
            unpadded |= matches!(flag, '-' | '_');
            chars.next();
        }
        while chars
            .peek()
            .is_some_and(|c| c.is_ascii_digit() || matches!(*c, 'E' | 'O'))
        {
            chars.next();
        }
        let Some(conversion) = chars.next() else {
            break;
        };
        let padded = |unpadded_field: &'static str, field: &'static str| {
            if unpadded { unpadded_field } else { field }
        };
        let field = match conversion {
            'a' => "EEE",
            'A' => "EEEE",
            'b' | 'h' => "MMM",
            'B' => "MMMM",
            'd' => padded("d", "dd"),
            'e' => "d",
            'm' => padded("M", "MM"),
            'y' => "yy",
            'Y' => "y",
            'G' => "Y",
            'g' => "YY",
            'H' => padded("H", "HH"),
            'k' => "H",
            'I' => padded("h", "hh"),
            'l' => "h",
            'M' => padded("m", "mm"),
            'S' => padded("s", "ss"),
            'p' | 'P' => "a",
            'r' => "hh:mm:ss a",
            'R' => "HH:mm",
            'T' | 'X' => "HH:mm:ss",
            'D' | 'x' => "MM/dd/yy",
            'F' => "y-MM-dd",
            'c' => "EEE MMM d HH:mm:ss y",
            'j' => "DDD",
            'U' | 'V' | 'W' => "ww",
            'Z' => "z",
            'z' => "xx",
            'n' | 't' => {
                pattern.literal(' ');
                continue;
            }
            '%' => {
                pattern.literal('%');
                continue;
            }
            _ => continue,
        };
        pattern.field(field);
    }
    pattern.finish()
}

/// A CLDR pattern's parts: fields (a run of one letter) and literal text (quoted or not).
fn segments(pattern: &str) -> Vec<(bool, String)> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut segments: Vec<(bool, String)> = Vec::new();
    let literal = |segments: &mut Vec<(bool, String)>, text: String| match segments.last_mut() {
        Some((false, last)) => last.push_str(&text),
        _ => segments.push((false, text)),
    };
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c == '\'' {
            let start = index;
            index += 1;
            while index < chars.len() {
                if chars[index] == '\'' {
                    if chars.get(index + 1) == Some(&'\'') {
                        index += 2;
                        continue;
                    }
                    index += 1;
                    break;
                }
                index += 1;
            }
            literal(&mut segments, chars[start..index].iter().collect());
        } else if c.is_ascii_alphabetic() {
            let run = chars[index..].iter().take_while(|&&next| next == c).count();
            segments.push((true, chars[index..index + run].iter().collect()));
            index += run;
        } else {
            literal(&mut segments, c.to_string());
            index += 1;
        }
    }
    segments
}

/// Whether a CLDR pattern shows a 12-hour clock (`h`, `K`) or a 24-hour one (`H`, `k`); None
/// without an hour.
pub(crate) fn uses_12_hour(pattern: &str) -> Option<bool> {
    segments(pattern)
        .iter()
        .filter(|(field, _)| *field)
        .find_map(|(_, text)| match text.chars().next() {
            Some('h' | 'K') => Some(true),
            Some('H' | 'k') => Some(false),
            _ => None,
        })
}

/// The length of the unit a literal starts with (`秒`, `초`, `'s'`), 0 when it starts with a
/// separator.
fn unit_length(literal: &str) -> usize {
    if let Some(quoted) = literal.strip_prefix('\'') {
        return match quoted.find('\'') {
            Some(end) if quoted.chars().next().is_some_and(char::is_alphabetic) => end + 2,
            _ => 0,
        };
    }
    literal
        .chars()
        .take_while(|c| c.is_alphabetic())
        .map(char::len_utf8)
        .sum()
}

/// The pattern without its seconds: with their unit where one follows them (`HH時mm分ss秒` →
/// `HH時mm分`), else with the separator before them (`hh:mm:ss a` → `hh:mm a`).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn without_seconds(pattern: &str) -> String {
    let mut segments = segments(pattern);
    if let Some(at) = segments
        .iter()
        .position(|(field, text)| *field && text.starts_with('s'))
    {
        segments.remove(at);
        let after = segments.get(at).filter(|(field, _)| !field);
        let literal_after = after.is_some();
        let unit = after.map_or(0, |(_, text)| unit_length(text));
        if unit > 0 {
            segments[at].1.drain(..unit);
            if segments[at].1.is_empty() {
                segments.remove(at);
            }
            // The space between the minutes' unit and the seconds goes too (`mm분 ss초`).
            if at > 0 && !segments[at - 1].0 {
                let kept = segments[at - 1].1.trim_end().len();
                segments[at - 1].1.truncate(kept);
            }
        } else if at > 1 && !segments[at - 1].0 {
            segments.remove(at - 1);
        } else if literal_after {
            segments.remove(at);
        }
    }
    segments.into_iter().map(|(_, text)| text).collect()
}

/// A POSIX locale name (`pt_BR.UTF-8`, `sr_RS@latin`) as a BCP 47 tag (`pt-BR`, `sr-Latn-RS`);
/// None for C, POSIX or a name that is no locale.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn posix_to_bcp47(name: &str) -> Option<String> {
    let name = name.trim();
    let (main, modifier) = match name.split_once('@') {
        Some((main, modifier)) => (main, Some(modifier)),
        None => (name, None),
    };
    let main = main.split('.').next().unwrap_or(main);
    if matches!(main, "" | "C" | "POSIX") {
        return None;
    }
    let mut parts = main.split(['_', '-']);
    let language = parts.next()?;
    if !(2..=3).contains(&language.len()) || !language.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut tag = language.to_ascii_lowercase();
    match modifier {
        Some("latin") => tag.push_str("-Latn"),
        Some("cyrillic") => tag.push_str("-Cyrl"),
        Some("devanagari") => tag.push_str("-Deva"),
        _ => {}
    }
    if let Some(region) = parts.next() {
        if region.len() == 2 && region.chars().all(|c| c.is_ascii_alphabetic()) {
            tag.push('-');
            tag.push_str(&region.to_ascii_uppercase());
        } else if region.len() == 3 && region.chars().all(|c| c.is_ascii_digit()) {
            tag.push('-');
            tag.push_str(region);
        } else {
            return None;
        }
    }
    Some(tag)
}

/// The region of a BCP 47 tag (`pt-BR` → `BR`, `sr-Latn-RS` → `RS`).
pub(crate) fn region_of(tag: &str) -> Option<String> {
    tag.split(['-', '_'])
        .skip(1)
        .take_while(|part| part.len() <= 4)
        .find(|part| {
            (part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()))
                || (part.len() == 3 && part.chars().all(|c| c.is_ascii_digit()))
        })
        .map(|part| part.to_ascii_uppercase())
}

/// The first set variable of `names` (an empty one is unset, as glibc reads them).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn first_set(env: &dyn Fn(&str) -> Option<String>, names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|name| env(name).filter(|value| !value.is_empty()))
}

/// The language the C locale speaks, and the locale its formats are (as ICU reads C).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) const C_LOCALE: &str = "en-US";

/// The user's languages on Linux, preferred first: `LANGUAGE`'s list, unless messages are in the
/// C locale (gettext then ignores it), then the messages locale (`LC_ALL`, `LC_MESSAGES`, `LANG`).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn linux_languages(env: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let Some(messages) =
        first_set(env, &["LC_ALL", "LC_MESSAGES", "LANG"]).and_then(|name| posix_to_bcp47(&name))
    else {
        return vec![C_LOCALE.into()];
    };
    let mut languages: Vec<String> = Vec::new();
    let listed = env("LANGUAGE").unwrap_or_default();
    for tag in listed
        .split(':')
        .filter_map(posix_to_bcp47)
        .chain(std::iter::once(messages))
    {
        if !languages.contains(&tag) {
            languages.push(tag);
        }
    }
    languages
}

/// The locale the regional formats follow on Linux: `LC_ALL`, `LC_TIME`, then `LANG`.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn linux_format_locale(env: &dyn Fn(&str) -> Option<String>) -> String {
    first_set(env, &["LC_ALL", "LC_TIME", "LANG"])
        .and_then(|name| posix_to_bcp47(&name))
        .unwrap_or_else(|| C_LOCALE.into())
}

/// The first day of the week from glibc's `_NL_TIME_WEEK_1STDAY` (19971130, a Sunday, or
/// 19971201, a Monday) and `_NL_TIME_FIRST_WEEKDAY` (1-based from that day): 1 Monday … 7 Sunday.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn glibc_first_day(week_1stday: u32, first_weekday: u8) -> u8 {
    let base = if week_1stday == 19971201 { 1 } else { 0 };
    let sunday_based = (base + u32::from(first_weekday.max(1)) - 1) % 7;
    if sunday_based == 0 {
        7
    } else {
        sunday_based as u8
    }
}

/// Windows' `LOCALE_IFIRSTDAYOFWEEK` (0 Monday … 6 Sunday): 1 Monday … 7 Sunday.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) fn windows_first_day(value: &str) -> u8 {
    value
        .trim()
        .parse::<u8>()
        .ok()
        .filter(|day| *day <= 6)
        .map_or(1, |day| day + 1)
}
