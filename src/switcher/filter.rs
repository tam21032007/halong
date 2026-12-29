//! Typing in Alt+Tab: which windows fit the words. Accents and case don't
//! count, and a word fits where a name's word begins, somewhere inside, by the
//! initials ("vsc" for Visual Studio Code) or with a few letters left out.
//!
//! While Alt is held no typing program puts marks on letters, so what somebody
//! types the Vietnamese way arrives as keys: "tieengs" or "tie6ng1". If nothing
//! fits as it stands, it is read like that.
//! From Smooth (GPL-3.0-only), changed since.

use windows::Win32::Globalization::{NormalizationD, NormalizeString};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, MAPVK_VK_TO_CHAR, MapVirtualKeyExW};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// The most letters that are kept.
pub const MOST: usize = 40;

/// `s` without accents. Capitals stay: they begin words ("OneNote").
fn bare(s: &str) -> Vec<char> {
    let wide: Vec<u16> = s.encode_utf16().collect();
    // One letter with two marks (Vietnamese) becomes three.
    let mut apart = vec![0u16; wide.len() * 4 + 8];
    let n = if s.is_ascii() || wide.is_empty() { 0 } else { unsafe { NormalizeString(NormalizationD, &wide, Some(&mut apart)) } };
    let whole = if n > 0 { String::from_utf16_lossy(&apart[..n as usize]) } else { s.to_string() };
    whole
        .chars()
        .filter(|c| !('\u{300}'..='\u{36F}').contains(c))
        .map(|c| match c {
            // Letters of their own, which come apart into nothing.
            'đ' | 'ð' => 'd',
            'Đ' | 'Ð' => 'D',
            'ł' => 'l',
            'Ł' => 'L',
            'ø' => 'o',
            'Ø' => 'O',
            'ı' => 'i',
            'ß' => 's',
            c => c,
        })
        .collect()
}

fn low(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// A name, ready to be looked through.
struct Name {
    low: Vec<char>,
    /// Whether a word begins there.
    begins: Vec<bool>,
}

impl Name {
    fn new(s: &str) -> Name {
        let kept = bare(s);
        let low: Vec<char> = kept.iter().map(|c| low(*c)).collect();
        let begins = (0..low.len())
            .map(|i| i == 0 || !low[i - 1].is_alphanumeric() || (kept[i].is_uppercase() && kept[i - 1].is_lowercase()) || (low[i].is_ascii_digit() && !low[i - 1].is_ascii_digit()))
            .collect();
        Name { low, begins }
    }

    fn fits(&self, word: &[char]) -> bool {
        let n = word.len();
        if self.low.windows(n.max(1)).any(|w| w == word) {
            return true;
        }
        let starts = || (0..self.low.len()).filter(|&i| self.begins[i] && self.low[i].is_alphanumeric());
        if n >= 2 && starts().map(|i| self.low[i]).take(n).eq(word.iter().copied()) {
            return true;
        }
        // The letters in order from where a word begins, without big holes.
        n >= 3 && starts().filter(|&i| self.low[i] == word[0]).any(|i| self.skipped(i, word).is_some_and(|gaps| gaps <= n))
    }

    /// How many letters lie between those of `word`, which begins at `at`.
    fn skipped(&self, mut at: usize, word: &[char]) -> Option<usize> {
        let mut gaps = 0;
        for c in &word[1..] {
            let next = self.low[at + 1..].iter().position(|x| x == c)?;
            (gaps, at) = (gaps + next, at + next + 1);
        }
        Some(gaps)
    }
}

/// A word typed the Vietnamese way (Telex, or VNI with digits) without its
/// marks: "ddoongf" and "d9o6ng2" are both "dong".
fn unmarked(word: &[char]) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(word.len());
    for &c in word {
        let vowels = out.iter().any(|v| "aeiouy".contains(*v));
        let last = out.last().copied();
        match c {
            // Written twice: â, ê, ô, đ.
            'a' | 'e' | 'o' | 'd' if last == Some(c) => {}
            'w' if vowels => {}
            'w' => out.push('u'),
            // The tones, which come behind the vowels.
            's' | 'f' | 'r' | 'x' | 'j' | 'z' if vowels => {}
            '0'..='9' if vowels || (c == '9' && last == Some('d')) => {}
            c => out.push(c),
        }
    }
    out
}

/// Which of `all` (an app's name and a window's title each) fit what is typed,
/// in their order. With nothing typed, all of them.
pub fn fitting(all: &[(&str, &str)], typed: &str) -> Vec<usize> {
    let words: Vec<Vec<char>> = typed.split_whitespace().map(|w| bare(w).into_iter().map(low).collect()).collect();
    let names: Vec<[Name; 2]> = all.iter().map(|(app, title)| [Name::new(app), Name::new(title)]).collect();
    let fit = |words: &[Vec<char>]| -> Vec<usize> {
        (0..names.len()).filter(|&i| words.iter().all(|w| names[i].iter().any(|n| n.fits(w)))).collect()
    };
    let found = fit(&words);
    if !found.is_empty() {
        return found;
    }
    let read: Vec<Vec<char>> = words.iter().map(|w| unmarked(w)).collect();
    if read == words || read.iter().any(Vec::is_empty) { found } else { fit(&read) }
}

/// The place (from 0) a digit jumps to, on either block of the keyboard.
pub fn digit_of(vk: u32) -> Option<usize> {
    match vk {
        0x31..=0x39 => Some(vk as usize - 0x31),
        0x61..=0x69 => Some(vk as usize - 0x61),
        _ => None,
    }
}

/// The letter, digit or space of key `vk` on the keyboard of the window in
/// front.
pub fn letter_of(vk: u32) -> Option<char> {
    let layout = unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None)) };
    let c = unsafe { MapVirtualKeyExW(vk, MAPVK_VK_TO_CHAR, Some(layout)) } & 0xFFFF;
    char::from_u32(c).filter(|c| c.is_alphanumeric() || *c == ' ').map(low)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS: [(&str, &str); 6] = [
        ("Visual Studio Code", "main.rs - pixel"),
        ("Google Chrome", "Tiếng Việt – Wikipedia"),
        ("File Explorer", "Ảnh đám cưới"),
        ("OneNote", "Công thức nấu ăn"),
        ("Google Chrome", "Đồng hồ thế giới"),
        ("", "Müller & Søn"),
    ];

    fn fit(typed: &str) -> Vec<usize> {
        fitting(&WINDOWS, typed)
    }

    #[test]
    fn a_window_is_found_by_its_app_or_its_title() {
        assert_eq!(fit("chrome"), [1, 4]);
        assert_eq!(fit("wiki"), [1]);
        assert_eq!(fit("chrome dong"), [4], "a word for each");
        assert_eq!(fit("ellO"), [] as [usize; 0]);
        assert_eq!(fit(""), [0, 1, 2, 3, 4, 5]);
        assert_eq!(fit("  "), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn initials_capitals_and_left_out_letters_do() {
        assert_eq!(fit("vsc"), [0]);
        assert_eq!(fit("note"), [3]);
        assert_eq!(fit("on"), [3, 4, 5], "somewhere inside, too");
        assert_eq!(fit("chrm"), [1, 4]);
        assert_eq!(fit("cxe"), [] as [usize; 0]);
    }

    #[test]
    fn accents_and_case_make_no_difference() {
        assert_eq!((fit("tieng viet"), fit("Tiếng Việt"), fit("TIENG")), (vec![1], vec![1], vec![1]));
        assert_eq!((fit("anh dam cuoi"), fit("đám")), (vec![2], vec![2]));
        assert_eq!((fit("muller"), fit("son")), (vec![5], vec![5]));
        assert_eq!((fit("dong ho"), fit("cong thuc")), (vec![4], vec![3]));
    }

    #[test]
    fn vietnamese_typed_with_its_marks_is_understood() {
        let un = |s: &str| unmarked(&s.chars().collect::<Vec<_>>()).into_iter().collect::<String>();
        for (typed, meant) in [("tieengs", "tieng"), ("tiees", "tie"), ("vieetj", "viet"), ("ddoongf", "dong"), ("cuowis", "cuoi"), ("thuwcs", "thuc"), ("nuwowcs", "nuoc"), ("tie6ng1", "tieng"), ("d9o6ng2", "dong"), ("anh", "anh"), ("hoax", "hoa")] {
            assert_eq!(un(typed), meant, "{typed}");
        }
        assert_eq!((fit("tieengs vieetj"), fit("tie6ng1")), (vec![1], vec![1]));
        assert_eq!((fit("ddoongf hoof"), fit("coong thuwcs")), (vec![4], vec![3]));
        // As it stands first: "docs" is no "đóc" while something is called so.
        assert_eq!(fitting(&[("Google Docs", ""), ("", "Doc 1")], "docs"), [0]);
    }

    #[test]
    fn digits_jump_from_both_blocks_of_the_keyboard() {
        assert_eq!((digit_of(0x31), digit_of(0x39), digit_of(0x61), digit_of(0x69)), (Some(0), Some(8), Some(0), Some(8)));
        assert_eq!((digit_of(0x30), digit_of(0x60), digit_of(0x41)), (None, None, None));
    }
}
