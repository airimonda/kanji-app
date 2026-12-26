use kanji_app::{db, dict};

const JMDICT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE JMdict [
<!ENTITY v1 "Ichidan verb">
<!ENTITY vt "transitive verb">
]>
<JMdict>
<entry><ent_seq>1358280</ent_seq>
<k_ele><keb>食べる</keb><ke_pri>ichi1</ke_pri></k_ele>
<r_ele><reb>たべる</reb><re_pri>ichi1</re_pri></r_ele>
<sense><pos>&v1;</pos><pos>&vt;</pos><gloss>to eat</gloss></sense>
<sense><gloss>to live on (e.g. a salary)</gloss></sense>
</entry>
</JMdict>"#;

const KANJIDIC: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kanjidic2><character><literal>食</literal>
<misc><grade>2</grade><stroke_count>9</stroke_count><freq>328</freq><jlpt>4</jlpt></misc>
<reading_meaning><rmgroup>
<reading r_type="pinyin">shi2</reading><reading r_type="ja_on">ショク</reading>
<reading r_type="ja_kun">く.う</reading><reading r_type="ja_kun">た.べる</reading>
<meaning>eat</meaning><meaning>food</meaning><meaning m_lang="fr">manger</meaning>
</rmgroup></reading_meaning></character></kanjidic2>"#;

#[test]
fn imports_sample_dictionaries() {
    let dir = std::env::temp_dir().join(format!("kanji-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("jm.xml"), JMDICT).unwrap();
    std::fs::write(dir.join("kd.xml"), KANJIDIC).unwrap();
    std::fs::write(dir.join("krad"), "# comment\n食 : 人 良\n").unwrap();
    let mut conn = db::open(&dir.join("t.db")).unwrap();
    assert_eq!(
        dict::import_jmdict(&mut conn, &dir.join("jm.xml")).unwrap(),
        1
    );
    assert_eq!(
        dict::import_kanjidic(&mut conn, &dir.join("kd.xml")).unwrap(),
        1
    );
    assert_eq!(
        dict::import_kradfile(&mut conn, &[dir.join("krad").as_path()]).unwrap(),
        1
    );

    let e = dict::best_entry(&conn, "食べる", Some("たべる"))
        .unwrap()
        .unwrap();
    assert_eq!(e.s[1].pos, vec!["v1", "vt"]); // pos carried over
    assert_eq!(e.meanings(1), vec!["to eat"]);
    let k = dict::kanji_info(&conn, "食").unwrap().unwrap();
    assert_eq!(k.meanings, vec!["eat", "food"]);
    assert!(k.accepted_readings().contains(&"しょく".to_string()));
    assert!(k.accepted_readings().contains(&"た".to_string()));
    assert_eq!(dict::components(&conn, "食").unwrap(), vec!["人", "良"]);
}
