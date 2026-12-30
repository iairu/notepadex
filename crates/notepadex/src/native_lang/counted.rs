//! Texts about a number that are used in several places.

use crate::said;

/// "3 days ago"; `unit` is one of "minute" to "year".
pub fn ago(n: i64, unit: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    match unit {
        "minute" => said!("{n} minute{s} ago"),
        "hour" => said!("{n} hour{s} ago"),
        "day" => said!("{n} day{s} ago"),
        "week" => said!("{n} week{s} ago"),
        "month" => said!("{n} month{s} ago"),
        _ => said!("{n} year{s} ago"),
    }
}

/// "in 3 days".
pub fn ahead(n: i64, unit: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    match unit {
        "minute" => said!("in {n} minute{s}"),
        "hour" => said!("in {n} hour{s}"),
        "day" => said!("in {n} day{s}"),
        "week" => said!("in {n} week{s}"),
        "month" => said!("in {n} month{s}"),
        _ => said!("in {n} year{s}"),
    }
}

/// "3 extension(s) installed".
pub fn ui_extensions_installed(count: usize) -> String {
    said!("{} extension(s) installed", count)
}
