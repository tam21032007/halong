//! Sums typed into Search ("12*7+3", "15% of 80", "sqrt(2)"), worked out.
//!
//! Functions, "of" and the thousands of the user's number format are from
//! Smooth (GPL-3.0-only), changed since.

/// Which sign the user writes decimals with; the other one, or a space, parts
/// thousands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marks {
    /// Nobody said: "1,000" is a thousand to some and one to others, so it is
    /// no number.
    Unknown,
    /// 1.500.000,25
    Comma,
    /// 1,500,000.25
    Point,
}

/// An answer: as it reads best, and as it goes on the clipboard, without the
/// signs between thousands.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub shown: String,
    pub copied: String,
}

/// The answer to `text` when it is a sum; `None` for words, a bare number
/// or a sum without an answer (1/0).
#[cfg(test)]
pub fn eval(text: &str) -> Option<f64> {
    eval_in(text, Marks::Unknown).map(|(v, _)| v)
}

/// The same with numbers as the user writes them, and whether a decimal sign
/// in it was a comma or, if there was none, would be one.
fn eval_in(text: &str, marks: Marks) -> Option<(f64, bool)> {
    // "2*3=", as on a calculator.
    let text = text.trim().trim_end_matches('=');
    if is_date(text) {
        return None;
    }
    let mut s = Sum { chars: text.chars().map(|c| if c == '−' { '-' } else { c }).collect(), at: 0, depth: 0, worked: false, marks, comma: false, point: false, percent_at: usize::MAX };
    let v = s.expr()?;
    s.skip_spaces();
    let comma = s.comma || (marks == Marks::Comma && !s.point);
    (s.at == s.chars.len() && s.worked && v.is_finite()).then_some((v, comma))
}

/// The answer to `text` as written in the result row, with a comma where
/// `text` has one or the user writes one.
pub fn answer(text: &str) -> Option<Answer> {
    answer_in(text, marks())
}

fn answer_in(text: &str, marks: Marks) -> Option<Answer> {
    let (v, comma) = eval_in(text, marks)?;
    let copied = if comma { shown(v).replace('.', ",") } else { shown(v) };
    let between = match marks {
        Marks::Comma if comma => Some('.'),
        Marks::Point if !comma => Some(','),
        _ => None,
    };
    Some(Answer { shown: between.map_or(copied.clone(), |c| grouped(&copied, c)), copied })
}

/// The signs of Windows' number format. Tests don't ask this PC.
#[cfg(test)]
fn marks() -> Marks {
    Marks::Unknown
}

#[cfg(not(test))]
fn marks() -> Marks {
    use std::sync::OnceLock;
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SDECIMAL};
    static MARKS: OnceLock<Marks> = OnceLock::new();
    *MARKS.get_or_init(|| {
        let mut buf = [0u16; 8];
        // SAFETY: the buffer outlives the call; null means the user's own format.
        let n = unsafe { GetLocaleInfoEx(windows::core::PCWSTR::null(), LOCALE_SDECIMAL, Some(&mut buf)) };
        match (n, char::from_u32(u32::from(buf[0]))) {
            (2, Some(',')) => Marks::Comma,
            (2, Some('.')) => Marks::Point,
            _ => Marks::Unknown,
        }
    })
}

/// `number` with `sign` between its thousands; one written with a power of ten
/// stays as it is.
fn grouped(number: &str, sign: char) -> String {
    let end = number.find([',', '.']).unwrap_or(number.len());
    let (whole, rest) = number.split_at(end);
    let (minus, digits) = whole.strip_prefix('-').map_or(("", whole), |d| ("-", d));
    if digits.len() < 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return number.to_string();
    }
    let mut out = String::from(minus);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(sign);
        }
        out.push(d);
    }
    out + rest
}

/// "2024-12-12", "12/12/2024": a file is looked for, not a sum.
fn is_date(text: &str) -> bool {
    let text = text.trim();
    ['-', '/', '.'].iter().any(|sep| {
        let parts: Vec<&str> = text.split(*sep).collect();
        let [a, b, c] = parts.as_slice() else { return false };
        if !parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
            return false;
        }
        // Allow year first or last, and both day/month orders.
        let year = |p: &str| matches!(p.len(), 2 | 4);
        let day_month = |x: &str, y: &str| {
            if x.len() > 2 || y.len() > 2 {
                return false;
            }
            let x = x.parse::<u8>().unwrap_or(0);
            let y = y.parse::<u8>().unwrap_or(0);
            (1..=12).contains(&x.min(y)) && x.max(y) <= 31
        };
        (year(a) && day_month(b, c)) || (year(c) && day_month(a, b))
    })
}

/// The answer as written in the result row: no needless zeros.
fn shown(v: f64) -> String {
    if v != 0.0 && v.abs() < 1e-10 {
        return format!("{v:e}");
    }
    // Scaling first can add a fractional part to an exact integer.
    let text = format!("{v:.10}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".into() } else { text.into() }
}

/// Whether `whole` is parted into thousands by `sign`: "1.500.000". The first
/// group starts with no 0, or "0,617" would be 617.
fn in_thousands(whole: &str, sign: char) -> bool {
    let groups: Vec<&str> = whole.split(sign).collect();
    let digits = |g: &&str| g.bytes().all(|b| b.is_ascii_digit());
    groups.len() > 1 && (1..=3).contains(&groups[0].len()) && !groups[0].starts_with('0') && groups.iter().all(digits) && groups[1..].iter().all(|g| g.len() == 3)
}

/// A number with the same sign between its thousands twice or more, as `with_dot`
/// gives it: "1.500.000" is one and a half million whatever sign Windows is set
/// to, which often is an English one where people don't write so.
fn in_millions(digits: &str) -> Option<(String, Option<char>)> {
    [('.', ','), (',', '.')].into_iter().find_map(|(thousands, decimal)| {
        let (whole, part) = digits.split_once(decimal).map_or((digits, None), |(w, p)| (w, Some(p)));
        let sure = whole.matches(thousands).count() > 1 && in_thousands(whole, thousands) && part.is_none_or(|p| !p.contains([',', '.']));
        sure.then(|| (whole.replace(thousands, "") + &part.map(|p| format!(".{p}")).unwrap_or_default(), part.map(|_| decimal)))
    })
}

/// The digits of a number with nothing between thousands and a dot before the
/// decimals, and which sign (if any) those had.
fn with_dot(digits: &str, marks: Marks) -> Option<(String, Option<char>)> {
    if let Some(sure) = in_millions(digits) {
        return Some(sure);
    }
    let (thousands, decimal) = match marks {
        Marks::Comma => ('.', ','),
        Marks::Point => (',', '.'),
        Marks::Unknown => {
            let Some((whole, part)) = digits.split_once(',') else { return Some((digits.into(), digits.contains('.').then_some('.'))) };
            let unclear = part.len() == 3 && matches!(whole.len(), 1..=3) && !whole.starts_with('0');
            let is_part = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) && !whole.contains('.');
            return (is_part && !unclear).then(|| (format!("{whole}.{part}"), Some(',')));
        }
    };
    let (whole, part) = digits.split_once(decimal).map_or((digits, None), |(w, p)| (w, Some(p)));
    if part.is_some_and(|p| p.contains([',', '.'])) {
        return None;
    }
    let sign = part.map(|_| decimal);
    let part = part.map(|p| format!(".{p}")).unwrap_or_default();
    if !whole.contains(thousands) {
        return Some((format!("{whole}{part}"), sign));
    }
    if in_thousands(whole, thousands) {
        return Some((whole.replace(thousands, "") + &part, sign));
    }
    // Written the other way after all: "1.5" where decimals have a comma.
    let other = part.is_empty() && whole.matches(thousands).count() == 1 && !whole.ends_with(thousands);
    other.then(|| (whole.replace(thousands, "."), Some(thousands)))
}

/// "of" between a percentage and what it is taken of, as people write it.
const OF: [&str; 12] = ["of", "von", "vom", "de", "di", "do", "z", "van", "của", "cua", "от", "из"];

/// Reads a sum from left to right; each level binds tighter than the last.
struct Sum {
    chars: Vec<char>,
    at: usize,
    depth: u8,
    /// There was something to work out: a bare number is no sum.
    worked: bool,
    marks: Marks,
    /// A number had a decimal comma, or a decimal point.
    comma: bool,
    point: bool,
    /// Where the last percent sign ended.
    percent_at: usize,
}

fn finite(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

/// What only rounding has left of nothing (1-0.9-0.1, sin(pi)) is nothing.
fn settled(v: f64, beside: f64) -> f64 {
    if v.abs() < beside * 1e-15 { 0.0 } else { v }
}

impl Sum {
    // Each nested expression uses the UI thread's stack.
    fn nested(&mut self, read: fn(&mut Self) -> Option<f64>) -> Option<f64> {
        if self.depth >= 32 {
            return None;
        }
        self.depth += 1;
        let result = read(self);
        self.depth -= 1;
        result
    }

    fn skip_spaces(&mut self) {
        let percent = self.at == self.percent_at;
        while self.chars.get(self.at).is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
        if percent {
            self.percent_at = self.at;
        }
    }

    /// The next sign, past spaces.
    fn next(&mut self) -> Option<char> {
        self.skip_spaces();
        self.peek()
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn eat(&mut self, any: &[char]) -> Option<char> {
        let c = self.next().filter(|c| any.contains(c))?;
        self.at += 1;
        Some(c)
    }

    /// The word that comes next, in small letters; it isn't taken yet.
    fn word(&mut self) -> String {
        self.skip_spaces();
        self.chars[self.at..].iter().take_while(|c| c.is_alphabetic()).flat_map(|c| c.to_lowercase()).collect()
    }

    /// Takes the word that comes next when it is one of `any`.
    fn eat_word(&mut self, any: &[&str]) -> bool {
        let word = self.word();
        let there = any.contains(&word.as_str());
        if there {
            self.at += self.chars[self.at..].iter().take_while(|c| c.is_alphabetic()).count();
        }
        there
    }

    /// Two values side by side are multiplied when the second can't be the rest
    /// of the first: "2(3)", "2pi", "15% of 80".
    fn times_unsaid(&mut self) -> bool {
        if self.at == self.percent_at && self.eat_word(&OF) {
            return true;
        }
        let next = self.next();
        let apart = self.at > 0 && self.chars[self.at - 1].is_whitespace();
        match next {
            // "2024 (1)" is rather the second copy of a file.
            Some('(') => !apart || self.chars[..self.at].iter().rev().find(|c| !c.is_whitespace()) == Some(&')'),
            Some('√') => true,
            // Nor is somebody who is about to type "2 pizzas" after a number.
            Some(c) if c.is_alphabetic() => match self.word().as_str() {
                "e" => false,
                "pi" | "π" => !apart,
                _ => true,
            },
            _ => false,
        }
    }

    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(op) = self.eat(&['+', '-']) {
            let r = self.term()?;
            v = finite(settled(if op == '+' { v + r } else { v - r }, v.abs().max(r.abs())))?;
            self.worked = true;
        }
        Some(v)
    }

    fn term(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        while let Some(op) = self.eat(&['*', 'x', 'X', '×', '·', '/', '÷']).or_else(|| self.times_unsaid().then_some('*')) {
            let r = self.unary()?;
            v = finite(if matches!(op, '/' | '÷') {
                if r == 0.0 {
                    return None;
                }
                v / r
            } else {
                v * r
            })?;
            self.worked = true;
        }
        Some(v)
    }

    /// A minus in front is taken after the power, as calculators do: -2^2 is -4.
    fn unary(&mut self) -> Option<f64> {
        if self.eat(&['-']).is_some() {
            return Some(-self.nested(Self::unary)?);
        }
        if self.eat(&['+']).is_some() {
            return self.nested(Self::unary);
        }
        self.power()
    }

    /// `^` groups to the right: 2^3^2 is 2^9, and 2^-1 is a half.
    fn power(&mut self) -> Option<f64> {
        let base = self.percent()?;
        if self.eat(&['^']).is_none() {
            return Some(base);
        }
        self.worked = true;
        finite(base.powf(self.nested(Self::unary)?))
    }

    fn percent(&mut self) -> Option<f64> {
        let v = self.atom()?;
        if self.eat(&['%']).is_some() {
            self.worked = true;
            self.percent_at = self.at;
            return Some(v / 100.0);
        }
        if self.eat(&['°']).is_some() {
            return Some(v.to_radians());
        }
        Some(v)
    }

    /// A number with a name, or what a function makes of what is in its brackets.
    fn named(&mut self) -> Option<f64> {
        if self.eat(&['√']).is_some() {
            self.worked = true;
            return finite(self.nested(Self::atom)?.sqrt());
        }
        if self.eat_word(&["pi", "π"]) {
            return Some(std::f64::consts::PI);
        }
        if self.eat_word(&["e"]) {
            return Some(std::f64::consts::E);
        }
        let word = self.word();
        if !["sqrt", "sin", "cos", "tan", "ln", "log", "abs", "round"].contains(&word.as_str()) {
            return None;
        }
        self.at += word.len();
        self.eat(&['('])?;
        let v = self.nested(Self::expr)?;
        self.eat(&[')'])?;
        self.worked = true;
        finite(match word.as_str() {
            "sqrt" => v.sqrt(),
            "sin" => settled(v.sin(), 1.0),
            "cos" => settled(v.cos(), 1.0),
            "tan" => settled(v.tan(), 1.0),
            "ln" => v.ln(),
            "log" => v.log10(),
            "abs" => v.abs(),
            _ => v.round(),
        })
    }

    /// Whether three more digits follow after one space: "10 000" is one number,
    /// "2 3" and "2026 12" are two.
    fn next_thousand(&self) -> bool {
        let digit = |i: usize| self.chars.get(self.at + i).is_some_and(char::is_ascii_digit);
        matches!(self.peek(), Some(' ' | '\u{A0}' | '\u{202F}')) && digit(1) && digit(2) && digit(3) && !digit(4)
    }

    fn atom(&mut self) -> Option<f64> {
        if self.eat(&['(']).is_some() {
            let v = self.nested(Self::expr)?;
            self.eat(&[')'])?;
            return Some(v);
        }
        if self.next().is_some_and(|c| c.is_alphabetic() || c == '√') {
            return self.named();
        }
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        let mut digits: String = self.chars[start..self.at].iter().collect();
        if (1..=3).contains(&digits.len()) && !digits.starts_with('0') {
            while self.next_thousand() {
                digits.extend(&self.chars[self.at + 1..self.at + 4]);
                self.at += 4;
            }
        }
        while let Some(c) = self.peek().filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',')) {
            digits.push(c);
            self.at += 1;
        }
        let (digits, sign) = with_dot(&digits, self.marks)?;
        self.comma |= sign == Some(',');
        self.point |= sign == Some('.');
        let power = self.at;
        if matches!(self.peek(), Some('e' | 'E')) {
            self.at += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.at += 1;
            }
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.at += 1;
            }
        }
        finite((digits + &self.chars[power..self.at].iter().collect::<String>()).parse().ok()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_follow_the_usual_order() {
        assert_eq!(eval("12*7+3"), Some(87.0));
        assert_eq!(eval("(2+3)^2"), Some(25.0));
        assert_eq!(eval("2^3^2"), Some(512.0));
        assert_eq!(eval("-4+10/4"), Some(-1.5));
        assert_eq!(eval(" 1 + 2 * 3 "), Some(7.0));
    }

    #[test]
    fn x_and_the_signs_on_keys_work_too() {
        assert_eq!(eval("6x7"), Some(42.0));
        assert_eq!(eval("6×7"), Some(42.0));
        assert_eq!(eval("42÷6"), Some(7.0));
        assert_eq!(eval("1.5*2"), Some(3.0));
        assert_eq!(eval("15%"), Some(0.15));
        assert_eq!(eval("200*15%"), Some(30.0));
    }

    #[test]
    fn a_decimal_comma_works_and_the_answer_has_one_too() {
        for (sum, is) in [("1,5*2", "3"), ("2,5+0,25", "2,75"), ("10/4,0", "2,5"), ("0,125*2", "0,25"), ("1234,567+1", "1235,567"), ("1,5e3+0,5", "1500,5")] {
            assert_eq!(copied(sum, Marks::Unknown).as_deref(), Some(is), "{sum}");
        }
        assert_eq!(copied("1.5*3", Marks::Unknown).as_deref(), Some("4.5"));
    }

    #[test]
    fn an_answer_that_looks_like_thousands_keeps_its_comma_and_makes_no_wrong_sum() {
        assert_eq!(copied("0,617*2", Marks::Unknown).as_deref(), Some("1,234"));
        assert_eq!(copied("1,234*2", Marks::Unknown), None);
    }

    fn copied(text: &str, marks: Marks) -> Option<String> {
        answer_in(text, marks).map(|a| a.copied)
    }

    #[test]
    fn numbers_are_read_as_the_user_writes_them() {
        for (sum, point, comma) in [
            ("5,000+500", "5500", "505"),
            ("1,234.56*2", "2469.12", ""),
            ("1.500.000*3", "4500000", "4500000"),
            ("1.500.000,5*2", "3000001", "3000001"),
            ("1.500*2", "3", "3000"),
            ("1.234,500*2", "", "2469"),
            ("1,000,000+1", "1000001", "1000001"),
            ("1,00,000+1", "", ""),
            ("(2,000+1)*1,000", "2001000", "3"),
            ("1,5 * 2", "3", "3"),
            ("0,500*2", "1", "1"),
            ("1,5000*2", "3", "3"),
            (",500*2", "1", "1"),
            ("1.5*3", "4.5", "4.5"),
            ("10/4", "2.5", "2,5"),
            ("2.500/1000", "0.0025", "2,5"),
            ("15% của 80", "12", "12"),
            ("15% cua 1.500.000", "225000", "225000"),
        ] {
            assert_eq!(copied(sum, Marks::Point).unwrap_or_default(), point, "{sum} where decimals have a point");
            assert_eq!(copied(sum, Marks::Comma).unwrap_or_default(), comma, "{sum} where they have a comma");
        }
    }

    #[test]
    fn a_long_answer_shows_its_thousands_and_is_copied_without() {
        let both = |sum, marks| answer_in(sum, marks).map(|a| (a.shown, a.copied)).unwrap();
        let is = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(both("1.500.000*3", Marks::Comma), is("4.500.000", "4500000"));
        assert_eq!(both("1.500,5*2", Marks::Comma), is("3.001", "3001"));
        assert_eq!(both("-1000000/3", Marks::Point), is("-333,333.3333333333", "-333333.3333333333"));
        assert_eq!(both("1000*1000", Marks::Unknown), is("1000000", "1000000"));
        assert_eq!(both("0-999", Marks::Comma), is("-999", "-999"));
        // What was typed with a point on such a PC is answered with one.
        assert_eq!(both("1.5*3000", Marks::Comma), is("4500", "4500"));
    }

    #[test]
    fn functions_percentages_and_brackets_beside_a_number() {
        let near = |sum: &str, v: f64| {
            let is = eval(sum).unwrap_or(f64::NAN);
            assert!((is - v).abs() < 1e-9, "{sum}: {is}");
        };
        for (sum, v) in [
            ("sqrt(2)*10", 14.142135623730951), ("sqrt(16)", 4.0), ("√16", 4.0), ("2√9", 6.0), ("15% of 80", 12.0), ("15% của 80", 12.0), ("15 % von 80", 12.0), ("2(3)", 6.0), ("(1+1)(2+3)", 10.0),
            ("2pi", std::f64::consts::TAU), ("2*π", std::f64::consts::TAU), ("-sin(pi)", 0.0), ("cos(0)", 1.0), ("sin(90°)", 1.0), ("ln(e^2)", 2.0), ("log(1000)", 3.0), ("abs(-3)", 3.0), ("Round(2.6)", 3.0),
            ("2 * SQRT( 9 )", 6.0), ("1-0.9-0.1", 0.0), ("10 000 * 2", 20000.0), ("1 000 000.5+1", 1000001.5), ("12*7=", 84.0), ("(1+1) (2+3)", 10.0), ("2 sqrt(9)", 6.0),
        ] {
            near(sum, v);
        }
        for no in ["pi", "e", "sin", "sin()", "sqrt 2", "sqrt(-1)", "of 80", "15 of 80", "3 of 4", "c++", "x64", "3 inch", "2024 report", "5 min", "7 11", "2026 12", "10 000", "2 3*4", "4*2 3", "1.5 000+1", "1000 000+1", "0 100+1", "log(0)", "12:30", "=", "de 5", "2 e", "2e", "2 pi", "2024 (1)"] {
            assert_eq!(eval(no), None, "{no}");
        }
        assert_eq!(eval(&"sin(".repeat(500)), None);
        assert_eq!(eval(&"√".repeat(500)), None);
    }

    #[test]
    fn a_comma_that_could_mean_something_else_makes_no_sum() {
        for text in ["1,000+1", "12,345*2", "1.234,5+1", "1,234.5+1", "1,2,3+1", "1,+2", "1, 5+2", "1,5", "3,5 inch"] {
            assert_eq!(eval(text), None, "{text:?}");
        }
    }

    #[test]
    fn words_and_bare_numbers_are_not_sums() {
        for text in ["42", "-3", "2024 report", "notes", "", "x", "1/0", "(1+2", "1+", "2..5+1", "0^-1"] {
            assert_eq!(eval(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_minus_in_front_is_taken_after_the_power() {
        assert_eq!(eval("-2^2"), Some(-4.0));
        assert_eq!(eval("2^-1"), Some(0.5));
        assert_eq!(eval("(-2)^2"), Some(4.0));
    }

    #[test]
    fn spaces_inside_a_number_make_it_no_sum() {
        assert_eq!(eval("1 2+3"), None);
        assert_eq!(eval(" 12 + 3 "), Some(15.0));
    }

    #[test]
    fn dates_are_looked_for_not_worked_out() {
        for text in ["2024-12-12", "12/12/2024", "2024.12.12", "12-12-24", "31/1/2024", "1/31/2024", "2024-1-31"] {
            assert_eq!(eval(text), None, "{text:?}");
        }
        assert_eq!(eval("10/12"), Some(10.0 / 12.0));
        assert_eq!(eval("2024-12"), Some(2012.0));
    }

    #[test]
    fn chained_sums_that_cannot_be_dates_are_worked_out() {
        assert_eq!(eval("100-20-5"), Some(75.0));
        assert_eq!(eval("100/10/2"), Some(5.0));
        assert_eq!(eval("50-40-10"), Some(0.0));
        assert_eq!(eval("8/2/2"), Some(2.0));
    }

    #[test]
    fn a_large_integer_keeps_its_digits_in_the_result_row() {
        assert_eq!(shown(eval("1000000000000+1").unwrap()), "1000000000001");
    }

    #[test]
    fn answers_are_written_short() {
        assert_eq!(shown(87.0), "87");
        assert_eq!(shown(-1.5), "-1.5");
        assert_eq!(shown(1.0 / 3.0), "0.3333333333");
        assert_eq!(shown(1e20), "100000000000000000000");
        assert_eq!(shown(-0.0), "0");
    }

    #[test]
    fn a_power_cannot_turn_division_by_zero_into_an_answer() {
        for input in ["(1/0)^0", "1/(2÷0)", "1/(-0)", "(0/0)^0"] {
            assert_eq!(eval(input), None, "{input}");
        }
    }

    #[test]
    fn invalid_powers_and_overflow_do_not_disappear_in_later_steps() {
        for input in ["((-1)^0.5)^0", "1/(10^999)", "1/(10^200 * 10^200)", "1/(10^308 + 10^308)"] {
            assert_eq!(eval(input), None, "{input}");
        }
        assert_eq!(eval(&format!("1/{}", "9".repeat(400))), None);
    }

    #[test]
    fn deeply_nested_input_stops_but_long_flat_sums_still_work() {
        assert_eq!(eval(&format!("{}1+1{}", "(".repeat(500), ")".repeat(500))), None);
        assert_eq!(eval(&"1^".repeat(500)), None);
        assert_eq!(eval(&format!("{}1", "-".repeat(500))), None);
        assert_eq!(eval(&format!("{}1", "1+".repeat(500))), Some(501.0));
    }

    #[test]
    fn exponents_are_part_of_the_number_and_still_need_a_sum() {
        assert_eq!(eval("2.5e-3 * 1000"), Some(2.5));
        assert_eq!(eval("1E+3/4"), Some(250.0));
        for s in ["2e3", "3e + 2", "2e- + 1", "1e999+2", "2e3e4+1"] {
            assert_eq!(eval(s), None, "{s}");
        }
    }

    #[test]
    fn tiny_results_can_be_copied_back_into_a_sum() {
        assert_eq!(shown(1e-12), "1e-12");
        assert_eq!(shown(-1e-12), "-1e-12");
        assert_eq!(eval(&format!("{}*1e12", shown(1e-12))), Some(1.0));
        assert_eq!(shown(1e-10), "0.0000000001");
    }

    #[test]
    fn a_typeset_minus_works_as_a_sign_or_an_operator() {
        assert_eq!(eval("−2×3−4"), Some(-10.0));
        assert_eq!(eval("2^−3"), Some(0.125));
        assert_eq!(eval("1e−3*1000"), Some(1.0));
        assert_eq!(eval("a–b"), None);
    }

    #[test]
    fn positive_signs_work_in_sums_but_do_not_turn_phone_numbers_into_sums() {
        assert_eq!(eval("(+4)×(-3)"), Some(-12.0));
        assert_eq!(eval("2^+3"), Some(8.0));
        assert_eq!(eval("+12345"), None);
        assert_eq!(eval("2+"), None);
    }

    #[test]
    fn parentheses_disambiguate_calendar_dates_and_chained_division() {
        assert_eq!(eval("12/03/24"), None);
        assert_eq!(eval("(12/03)/24"), Some(4.0 / 24.0));
        assert_eq!(eval("-(50%)^2"), Some(-0.25));
        assert_eq!(eval("(-50%)^2"), Some(0.25));
        assert_eq!(eval("2^-2^2"), Some(0.0625));
    }
}
