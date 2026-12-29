//! "All apps": Windows' apps by name.

use std::cmp::Ordering;

use windows::Win32::Globalization::{COMPARE_STRING_FLAGS, CompareStringEx, LINGUISTIC_IGNORECASE};
use windows::core::PCWSTR;

use crate::search::AppItem;

/// As the user's language sorts names, whatever their case.
fn compared(a: &str, b: &str) -> Ordering {
    let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    // SAFETY: plain comparison of two strings; null means the user's language.
    let r = unsafe { CompareStringEx(PCWSTR::null(), COMPARE_STRING_FLAGS(LINGUISTIC_IGNORECASE.0), &wide(a), &wide(b), None, None, None) }.0;
    match r {
        1 => Ordering::Less,
        2 => Ordering::Equal,
        3 => Ordering::Greater,
        // Windows couldn't: by their characters then.
        _ => a.cmp(b),
    }
}

/// The order they stand in, as places in `apps`: letters first, then digits and
/// signs, whose names are mostly those of small tools.
pub fn by_name(apps: &[AppItem]) -> Vec<usize> {
    let after = |i: usize| !apps[i].name.trim_start().starts_with(char::is_alphabetic);
    let mut order: Vec<usize> = (0..apps.len()).collect();
    order.sort_by(|a, b| after(*a).cmp(&after(*b)).then_with(|| compared(&apps[*a].name, &apps[*b].name)));
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_stand_by_their_names_whatever_their_case() {
        let list = ["Zoom", "paint", "7-Zip", "Photos", "Editor", "édition"].map(|n| AppItem { name: n.into(), id: n.to_lowercase() });
        let names: Vec<&str> = by_name(&list).into_iter().map(|i| list[i].name.as_str()).collect();
        assert_eq!(names, ["édition", "Editor", "paint", "Photos", "Zoom", "7-Zip"]);
        assert!(by_name(&[]).is_empty());
    }
}
