//! Compact JSON writer for scan previews (`--json`) and `trace --json`.
//!
//! Hand-written on purpose: pureko only emits a handful of flat shapes, so avoiding a
//! general-purpose serialiser keeps the binary small and startup memory low.

use crate::growth::Grown;
use crate::model::{Item, tilde};
use std::fmt::Write as _;
use std::path::Path;

/// Current scan preview schema version.
pub const SCAN_SCHEMA: u32 = 1;

/// Encodes a string as a JSON string literal, escaping quotes, backslashes and control characters
/// (so terminal escape codes inside file names can never reach a terminal raw).
pub fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Encodes an optional string as `"..."` or `null`.
pub fn opt_string(s: Option<&str>) -> String {
    s.map_or_else(|| "null".to_string(), string)
}

/// Encodes an optional unsigned integer as a JSON number or `null`.
pub fn opt_u64(n: Option<u64>) -> String {
    n.map_or_else(|| "null".to_string(), |v| v.to_string())
}

/// Formats a full scan preview (`pureko -n --json`, `pureko dev -n --json`, `pureko junk -n --json`)
/// as a single JSON object.
pub fn scan_preview(items: &[Item], grown: &[Grown], free_bytes: Option<u64>, home: &Path) -> String {
    let mut preselected_bytes: u64 = 0;
    let mut preselected_count: usize = 0;
    let mut pick_yourself_bytes: u64 = 0;
    let mut pick_yourself_count: usize = 0;
    let mut blocked_bytes: u64 = 0;
    let mut blocked_count: usize = 0;
    let mut unknown_size = false;

    for item in items {
        if item.blocked.is_some() {
            blocked_bytes = blocked_bytes.saturating_add(item.bytes);
            blocked_count += 1;
        } else if item.preselected() {
            preselected_bytes = preselected_bytes.saturating_add(item.bytes);
            preselected_count += 1;
            unknown_size |= item.unknown_size;
        } else {
            pick_yourself_bytes = pick_yourself_bytes.saturating_add(item.bytes);
            pick_yourself_count += 1;
            unknown_size |= item.unknown_size;
        }
    }

    let item_rows: Vec<String> = items
        .iter()
        .map(|item| {
            let loses = item.loses();
            let path_str = item.path.display().to_string();
            let display_path = tilde(&item.path, home);
            format!(
                concat!(
                    "{{\"category\":{},\"category_title\":{},\"label\":{},\"path\":{},\"display_path\":{},",
                    "\"detail\":{},\"bytes\":{},\"size\":{},\"approx\":{},\"unknown_size\":{},",
                    "\"action\":{},\"tier\":{},\"risk\":{},\"preselected\":{},",
                    "\"what\":{},\"why\":{},\"comes_back\":{},\"loses\":{},\"blocked\":{}}}"
                ),
                string(item.category.slug()),
                string(item.category.title()),
                string(&item.label),
                string(&path_str),
                string(&display_path),
                string(&item.detail),
                item.bytes,
                string(&item.size()),
                item.approx,
                item.unknown_size,
                string(item.action.slug()),
                item.risk.tier(),
                string(item.risk.slug()),
                item.preselected(),
                string(&item.explain.what),
                string(&item.explain.why),
                string(&item.explain.comes_back),
                opt_string(loses.as_deref()),
                opt_string(item.blocked.as_deref()),
            )
        })
        .collect();

    let grown_rows: Vec<String> = grown
        .iter()
        .map(|g| {
            let path_str = g.path.display().to_string();
            let display_path = tilde(&g.path, home);
            format!(
                "{{\"path\":{},\"display_path\":{},\"bytes\":{},\"grew_bytes\":{},\"secs\":{}}}",
                string(&path_str),
                string(&display_path),
                g.bytes,
                g.grew,
                g.secs,
            )
        })
        .collect();

    let tips = if crate::scan::dev::needs_cargo_tip(items) { vec![string(crate::scan::dev::CARGO_TIP)] } else { Vec::new() };

    format!(
        concat!(
            "{{\"schema\":{},\"os\":{},\"free_bytes\":{},",
            "\"summary\":{{\"preselected_bytes\":{},\"preselected_count\":{},",
            "\"pick_yourself_bytes\":{},\"pick_yourself_count\":{},",
            "\"blocked_bytes\":{},\"blocked_count\":{},\"unknown_size\":{}}},",
            "\"items\":[{}],\"grown\":[{}],\"tips\":[{}]}}"
        ),
        SCAN_SCHEMA,
        string(crate::platform::TEXT.os),
        opt_u64(free_bytes),
        preselected_bytes,
        preselected_count,
        pick_yourself_bytes,
        pick_yourself_count,
        blocked_bytes,
        blocked_count,
        unknown_size,
        item_rows.join(","),
        grown_rows.join(","),
        tips.join(","),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Action, Category, Risk, SIGNED_OUT_ON_REINSTALL};
    use std::path::PathBuf;

    #[test]
    fn escapes_control_characters_and_quotes() {
        assert_eq!(string("a\"b\\c\nd\r\t\u{1b}[2J"), "\"a\\\"b\\\\c\\nd\\r\\t\\u001b[2J\"");
    }

    #[test]
    fn scan_preview_sums_tiers_and_blocked_separately() {
        let home = PathBuf::from("/Users/me");
        let mut free_item =
            Item::new(Category::App, "wonder-client-updater", home.join("Library/Caches/wonder-client-updater"), Action::Remove)
                .with_detail("~/Library/Caches")
                .with_explain("Downloaded update files for wonder-client", "Staged by auto-updater.", "Downloaded again on next check.");
        free_item.bytes = 1_600_000_000;

        let mut costs_item =
            Item::new(Category::Leftovers, "Ardia · app data", home.join("Library/Application Support/Ardia"), Action::Remove)
                .with_detail("com.ardia.browser");
        costs_item.bytes = 700_000_000;
        costs_item.risk = Risk::Costs(SIGNED_OUT_ON_REINSTALL);

        let mut yours_item = Item::new(Category::Installers, "setup.dmg", home.join("Downloads/setup.dmg"), Action::Trash);
        yours_item.bytes = 200_000_000;

        let mut blocked_item = Item::new(Category::App, "net.imput.helium", home.join("Library/Caches/net.imput.helium"), Action::Remove);
        blocked_item.bytes = 2_000_000_000;
        blocked_item.blocked = Some("quit Helium first".to_string());

        let grown = [Grown { path: home.join(".gemini/logs"), bytes: 6_000_000_000, grew: 5_000_000_000, secs: 3600 }];

        let out = scan_preview(&[free_item, costs_item, yours_item, blocked_item], &grown, Some(45_000_000_000), &home);

        assert!(out.contains("\"schema\":1"));
        assert!(out.contains("\"free_bytes\":45000000000"));
        assert!(out.contains("\"preselected_bytes\":1600000000,\"preselected_count\":1"));
        assert!(out.contains("\"pick_yourself_bytes\":900000000,\"pick_yourself_count\":2"));
        assert!(out.contains("\"blocked_bytes\":2000000000,\"blocked_count\":1"));
        assert!(out.contains("\"tier\":1,\"risk\":\"free\",\"preselected\":true"));
        assert!(out.contains("\"tier\":2,\"risk\":\"costs\",\"preselected\":false"));
        assert!(out.contains("\"loses\":\"sign-in lost if you reinstall\""));
        assert!(out.contains("\"tier\":3,\"risk\":\"yours\",\"preselected\":false"));
        assert!(out.contains("\"blocked\":\"quit Helium first\""));
        assert!(out.contains("\"grew_bytes\":5000000000"));
    }

    #[test]
    fn empty_scan_is_still_valid_json() {
        let out = scan_preview(&[], &[], None, Path::new("/home/me"));
        assert!(out.starts_with("{\"schema\":1,"));
        assert!(out.contains("\"free_bytes\":null"));
        assert!(out.contains("\"items\":[],\"grown\":[],\"tips\":[]}"));
    }
}
