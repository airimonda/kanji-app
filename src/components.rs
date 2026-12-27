//! English names for kanji components, so their meaning can be typed and
//! checked. Most come from KANJIDIC2. The short names below are this project's
//! own plain descriptions and long-used reference names, never another app's.

use crate::{dict, items};
use anyhow::Result;
use rusqlite::Connection;

const NAMES: &[(&str, &[&str])] = &[
    ("L", &["letter L", "corner"]),
    ("⺌", &["small"]),
    ("又", &["right hand", "again"]),
    ("忄", &["heart", "feeling"]),
    ("扌", &["hand"]),
    ("氵", &["water"]),
    ("灬", &["fire"]),
    ("犭", &["animal", "beast"]),
    ("阝", &["hill", "village"]),
    ("疒", &["sickness"]),
    ("衤", &["clothes"]),
    ("罒", &["net"]),
    ("禸", &["footprint"]),
    ("啇", &["stem"]),
    ("⻌", &["road", "movement", "walking"]),
    ("｜", &["line", "vertical line", "rod"]),
    ("丨", &["line", "vertical line"]),
    ("ノ", &["slash", "katakana no", "no"]),
    ("丿", &["slash", "no"]),
    ("ト", &["katakana to", "to", "divination"]),
    ("ナ", &["katakana na", "na"]),
    ("ネ", &["altar", "katakana ne", "ne"]),
    ("ハ", &["eight", "katakana ha", "ha"]),
    ("ホ", &["tree", "katakana ho", "ho"]),
    ("マ", &["katakana ma", "ma"]),
    ("ム", &["katakana mu", "mu", "private"]),
    ("厶", &["private"]),
    ("メ", &["katakana me", "me", "cross"]),
    ("ユ", &["katakana yu", "yu"]),
    ("ヨ", &["katakana yo", "yo", "snout"]),
    ("丆", &["one with a slash"]),
    ("业", &["business", "row"]),
    ("丷", &["two dots"]),
    ("龸", &["crown with dots"]),
    ("ｲ", &["person"]),
    ("𠂉", &["lying person", "person"]),
    ("𠆢", &["person", "person roof"]),
    ("耂", &["old", "old person"]),
    ("艹", &["grass", "plants"]),
    ("冋", &["box with a mouth", "border"]),
    ("亠", &["lid"]),
    ("冖", &["cover", "crown"]),
    ("冂", &["upside-down box", "frame"]),
    ("宀", &["roof"]),
    ("冫", &["ice"]),
    ("几", &["table", "desk"]),
    ("儿", &["legs"]),
    ("凵", &["open box"]),
    ("勹", &["wrap", "wrapping"]),
    ("匚", &["box on its side"]),
    ("囗", &["enclosure", "border"]),
    ("卩", &["seal"]),
    ("厂", &["cliff"]),
    ("广", &["cliff with a dot", "shelter"]),
    ("尸", &["corpse", "flag"]),
    ("夂", &["winter"]),
    ("幺", &["short thread", "thread"]),
    ("廴", &["long stride"]),
    ("廾", &["two hands"]),
    ("弋", &["ceremony"]),
    ("彡", &["short hair", "bristles"]),
    ("彳", &["step", "going"]),
    ("攵", &["strike"]),
    ("歹", &["death"]),
    ("气", &["steam"]),
    ("禾", &["grain"]),
    ("乚", &["hook"]),
    ("亅", &["hook", "barb"]),
    ("刂", &["knife", "sword"]),
];

/// "tick or dot radical (no. 3)" becomes "tick" and "dot". Glosses that only
/// point to another radical are dropped.
fn plain(gloss: &str) -> Vec<String> {
    if !gloss.contains("radical") {
        return vec![gloss.to_string()];
    }
    let text = gloss.split(" (n").next().unwrap_or_default();
    let text = text.trim_end_matches(" variant");
    let Some(text) = text.strip_suffix("radical") else {
        return Vec::new();
    };
    text.split(" or ")
        .map(|s| s.trim().trim_end_matches(" radical").to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// This project's own name for a component, if it has one.
pub fn own_name(component: &str) -> Option<&'static str> {
    let own = NAMES.iter().find(|(c, _)| *c == component)?;
    own.1.first().copied()
}

/// Accepted names, the plainest first. Empty for an unknown component.
pub fn names(conn: &Connection, component: &str) -> Result<Vec<String>> {
    let own = NAMES.iter().find(|(c, _)| *c == component);
    let mut out: Vec<String> = own
        .iter()
        .flat_map(|(_, names)| names.iter().map(|n| n.to_string()))
        .collect();
    if let Some(info) = dict::kanji_info(conn, component)? {
        for name in info.meanings.iter().flat_map(|m| plain(m)) {
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    Ok(out)
}

/// Name the components that have no meaning yet. Names already there, typed or
/// imported, are never touched. Returns how many were filled in.
pub fn fill_missing(conn: &Connection) -> Result<usize> {
    let mut st = conn.prepare(
        "SELECT id, characters FROM item
         WHERE kind = 'component' AND meanings = '[]' AND characters <> ''",
    )?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut filled = 0;
    for (id, characters) in rows {
        let names = names(conn, &characters)?;
        if !names.is_empty() {
            let edit = items::Edit {
                meanings: Some(names),
                ..Default::default()
            };
            items::edit(conn, id, edit)?;
            filled += 1;
        }
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn radical_glosses_become_plain_names() {
        let cases: [(&str, &[&str]); 7] = [
            ("mouth", &["mouth"]),
            ("kettle lid radical (no. 8)", &["kettle lid"]),
            ("tick or dot radical (no. 3)", &["tick", "dot"]),
            ("death radical (n. 78)", &["death"]),
            ("fishhook radical variant (no. 5)", &["fishhook"]),
            (
                "two-stroke water radical or ice radical (no. 15)",
                &["two-stroke water", "ice"],
            ),
            ("radical number 140", &[]),
        ];
        for (gloss, want) in cases {
            assert_eq!(plain(gloss), want, "{gloss}");
        }
    }
}
