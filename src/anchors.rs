//! One picture per on'yomi. The same sound always gets the same English word,
//! so a hint learned on one card helps on every other card with that sound.
//! Our own list: ordinary things that are easy to picture.

const ANCHORS: &[(&str, &str)] = &[
    ("い", "eel"),
    ("いん", "inn"),
    ("えい", "ape"),
    ("えん", "yen"),
    ("おう", "oat"),
    ("か", "car"),
    ("かい", "kite"),
    ("がい", "guy"),
    ("かく", "cactus"),
    ("かん", "can"),
    ("がん", "gong"),
    ("き", "key"),
    ("きゅう", "queue"),
    ("きょ", "Kyoto"),
    ("きょう", "Kyoto"),
    ("きん", "king"),
    ("く", "cuckoo"),
    ("けい", "cake"),
    ("けん", "kennel"),
    ("こ", "koala"),
    ("ご", "golf"),
    ("こう", "coat"),
    ("ごう", "goat"),
    ("こく", "coconut"),
    ("さい", "cyclist"),
    ("さく", "sack"),
    ("さん", "sun"),
    ("し", "sheep"),
    ("じ", "jeep"),
    ("しつ", "sheets"),
    ("しゃ", "shark"),
    ("しゅ", "shoe"),
    ("しゅう", "shoe"),
    ("じゅう", "juice"),
    ("しょ", "show"),
    ("しょう", "show"),
    ("じょう", "joker"),
    ("しょく", "shock"),
    ("しん", "shin"),
    ("じん", "jeans"),
    ("すい", "sweets"),
    ("せい", "sailor"),
    ("せつ", "sets"),
    ("せん", "cent"),
    ("ぜん", "zen"),
    ("そう", "soap"),
    ("そく", "sock"),
    ("たい", "tie"),
    ("だい", "dice"),
    ("たん", "tank"),
    ("だん", "dance"),
    ("ち", "cheese"),
    ("ちゅう", "chewing gum"),
    ("ちょう", "chocolate"),
    ("つう", "two"),
    ("てい", "tape"),
    ("てん", "tent"),
    ("でん", "den"),
    ("と", "toe"),
    ("ど", "door"),
    ("とう", "toast"),
    ("どう", "doughnut"),
    ("に", "knee"),
    ("にゅう", "news"),
    ("にん", "ninja"),
    ("のう", "nose"),
    ("はい", "hyena"),
    ("ばい", "bike"),
    ("はく", "hacker"),
    ("はつ", "hats"),
    ("ばん", "bun"),
    ("ひ", "heel"),
    ("び", "bee"),
    ("ふ", "food"),
    ("ぶ", "boot"),
    ("ふく", "hook"),
    ("へい", "hay"),
    ("へん", "hen"),
    ("べん", "bench"),
    ("ほう", "hose"),
    ("ぼう", "boat"),
    ("ほん", "horn"),
    ("まい", "mice"),
    ("まん", "mansion"),
    ("みん", "mint"),
    ("む", "moon"),
    ("めい", "mail"),
    ("めん", "menu"),
    ("もく", "mocha"),
    ("もん", "monkey"),
    ("や", "yard"),
    ("やく", "yak"),
    ("ゆう", "unicorn"),
    ("よう", "yo-yo"),
    ("らい", "rice"),
    ("らく", "rock"),
    ("り", "reef"),
    ("りん", "ring"),
    ("れい", "rake"),
    ("れん", "wrench"),
    ("ろう", "rope"),
    ("ろく", "rocket"),
    ("わ", "wasp"),
];

/// The word for a reading in hiragana.
pub fn anchor(reading: &str) -> Option<&'static str> {
    ANCHORS.iter().find(|(r, _)| *r == reading).map(|a| a.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reading_is_listed_once() {
        let mut seen: Vec<&str> = ANCHORS.iter().map(|a| a.0).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ANCHORS.len());
        assert!(seen.iter().all(|r| crate::kana::is_all_kana(r)));
        assert_eq!(anchor("しゅう"), Some("shoe"));
    }
}
