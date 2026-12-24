//! The printf / `NSString` format subset used by macshot's localized strings.

/// An argument for [`tr_format`](crate::tr_format) and [`format_printf`]. Build one with `.into()`.
#[derive(Clone, Debug, PartialEq)]
pub enum FormatArg {
    Text(String),
    Integer(i64),
    Float(f64),
}

macro_rules! from_args {
    ($($source:ty => $variant:ident($target:ty),)*) => {
        $(impl From<$source> for FormatArg {
            fn from(value: $source) -> Self {
                Self::$variant(value as $target)
            }
        })*
    };
}

from_args! {
    i32 => Integer(i64), i64 => Integer(i64), u16 => Integer(i64), u32 => Integer(i64),
    u64 => Integer(i64), usize => Integer(i64), f32 => Float(f64), f64 => Float(f64),
}

impl From<&str> for FormatArg {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for FormatArg {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl FormatArg {
    fn text(&self) -> String {
        match self {
            Self::Text(v) => v.clone(),
            Self::Integer(v) => v.to_string(),
            Self::Float(v) => v.to_string(),
        }
    }

    fn integer(&self) -> i64 {
        match self {
            Self::Text(v) => v.trim().parse().unwrap_or(0),
            Self::Integer(v) => *v,
            Self::Float(v) => *v as i64,
        }
    }

    fn float(&self) -> f64 {
        match self {
            Self::Text(v) => v.trim().parse().unwrap_or(0.0),
            Self::Integer(v) => *v as f64,
            Self::Float(v) => *v,
        }
    }
}

/// Formats `%@ %s %d %i %u %f %x %X %%`, with positions (`%2$@`), flags, width, precision and
/// length modifiers. The decimal separator is always `.`. A missing argument formats as `(null)`
/// or zero, and an unsupported conversion is left as written.
pub fn format_printf(format: &str, args: &[FormatArg]) -> String {
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::with_capacity(format.len() + 16);
    let mut next_arg = 0;
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '%' || i + 1 == chars.len() {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        if chars[i] == '%' {
            out.push('%');
            i += 1;
            continue;
        }

        let mut position = None;
        let mut lookahead = i;
        let number = read_number(&chars, &mut lookahead);
        if lookahead > i && chars.get(lookahead) == Some(&'$') {
            position = Some(number);
            i = lookahead + 1;
        }

        let (mut left, mut zero, mut plus) = (false, false, false);
        while let Some(flag @ ('-' | '0' | '+' | ' ' | '#' | '\'')) = chars.get(i) {
            left |= *flag == '-';
            zero |= *flag == '0';
            plus |= *flag == '+';
            i += 1;
        }
        let width = read_number(&chars, &mut i);
        let mut precision = None;
        if chars.get(i) == Some(&'.') {
            i += 1;
            precision = Some(read_number(&chars, &mut i));
        }
        while matches!(chars.get(i), Some('h' | 'l' | 'q' | 'L' | 'z' | 'j' | 't')) {
            i += 1;
        }
        let Some(&conversion) = chars.get(i) else {
            out.extend(&chars[start..]);
            break;
        };
        i += 1;

        let index = position.map_or_else(
            || {
                next_arg += 1;
                Some(next_arg - 1)
            },
            |p| p.checked_sub(1),
        );
        let arg = index.and_then(|index| args.get(index));
        let integer = arg.map_or(0, FormatArg::integer);
        let signed = |text: String| {
            if plus && !text.starts_with('-') {
                format!("+{text}")
            } else {
                text
            }
        };
        let piece = match conversion {
            '@' | 's' | 'S' => arg.map_or_else(|| "(null)".to_owned(), FormatArg::text),
            'd' | 'i' | 'u' | 'D' | 'U' => signed(integer.to_string()),
            'f' | 'F' => signed(format!(
                "{:.*}",
                precision.unwrap_or(6),
                arg.map_or(0.0, FormatArg::float)
            )),
            'x' => format!("{integer:x}"),
            'X' => format!("{integer:X}"),
            _ => chars[start..i].iter().collect(),
        };

        let padding = width.saturating_sub(piece.chars().count());
        if left {
            out.push_str(&piece);
            out.extend(std::iter::repeat_n(' ', padding));
        } else if zero && !matches!(conversion, '@' | 's' | 'S') {
            let digits = piece.trim_start_matches(['-', '+']);
            out.push_str(&piece[..piece.len() - digits.len()]);
            out.extend(std::iter::repeat_n('0', padding));
            out.push_str(digits);
        } else {
            out.extend(std::iter::repeat_n(' ', padding));
            out.push_str(&piece);
        }
    }
    out
}

/// Reads decimal digits, capped so that a malformed format cannot ask for a huge width.
fn read_number(chars: &[char], i: &mut usize) -> usize {
    let mut value = 0;
    while let Some(digit) = chars.get(*i).and_then(|c| c.to_digit(10)) {
        value = (value * 10 + digit as usize).min(1000);
        *i += 1;
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_the_subset_used_by_the_tables() {
        let cases: &[(&str, &[FormatArg], &str)] = &[
            (
                "Version %@ (%@)",
                &["1.2".into(), "34".into()],
                "Version 1.2 (34)",
            ),
            (
                "Uploading to %@... %d%%",
                &["S3".into(), 40.into()],
                "Uploading to S3... 40%",
            ),
            (
                "%.1f× · follows pointer",
                &[2.0.into()],
                "2.0× · follows pointer",
            ),
            ("%2$@ of %1$d", &[7.into(), "x".into()], "x of 7"),
            ("%f", &[1.5.into()], "1.500000"),
            ("%lld|%lu", &[(-3_i64).into(), 4_usize.into()], "-3|4"),
            (
                "[%5d][%-5d][%05d][%+d]",
                &[42.into(), 42.into(), (-42).into(), 42.into()],
                "[   42][42   ][-0042][+42]",
            ),
            ("%x %X", &[255.into(), 255.into()], "ff FF"),
            ("%@ %d", &[], "(null) 0"),
            ("%0$d", &[9.into()], "0"),
            ("100%", &[], "100%"),
            ("%k", &[], "%k"),
            ("%5", &[], "%5"),
        ];
        for (format, args, expected) in cases {
            assert_eq!(format_printf(format, args), *expected, "{format}");
        }
    }
}
