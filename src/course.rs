//! The built-in course: every jōyō kanji in 72 levels. Levels belong to tiers
//! named after JLPT levels (a rough match) and have common words that use their
//! kanji.
//!
//! The grouping by meaning is this project's own, on top of KANJIDIC2 (old JLPT
//! class, newspaper frequency, stroke count) and JMdict priority tags.

use crate::dict::{self, Entry};
use crate::items::Item;
use crate::kana::is_kanji;
use crate::{db, items};
use anyhow::{Context, Result};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

pub struct Tier {
    pub name: &'static str,
    pub difficulty: &'static str,
    pub about: &'static str,
}

const fn tier(name: &'static str, difficulty: &'static str, about: &'static str) -> Tier {
    Tier {
        name,
        difficulty,
        about,
    }
}

pub const TIERS: [Tier; 6] = [
    tier("N5", "Starter", ""),
    tier("N4", "Easy", ""),
    tier("N3", "Medium", ""),
    tier("N2", "Challenging", ""),
    tier("N1", "Hard", "More common half"),
    tier("N1", "Expert", "Rarer half"),
];

/// The constellation of each level, in English and Japanese. The drawings are
/// in `static/stars.js`, under the English name.
const FIGURES: [(&str, &str); 72] = [
    ("Moon", "月"),
    ("Tree", "木"),
    ("House", "家"),
    ("Book", "本"),
    ("Dog", "犬"),
    ("Apple", "林檎"),
    ("Flower", "花"),
    ("Shoe", "靴"),
    ("Car", "車"),
    ("Bird", "鳥"),
    ("Rabbit", "兎"),
    ("Cat", "猫"),
    ("Fish", "魚"),
    ("Boat", "舟"),
    ("Key", "鍵"),
    ("Hourglass", "砂時計"),
    ("Crane", "鶴"),
    ("Lantern", "提灯"),
    ("Teacup", "茶碗"),
    ("Umbrella", "傘"),
    ("Crown", "冠"),
    ("Sword", "刀"),
    ("Mushroom", "茸"),
    ("Owl", "梟"),
    ("Fox", "狐"),
    ("Kite", "凧"),
    ("Whale", "鯨"),
    ("Bridge", "橋"),
    ("Snail", "蝸牛"),
    ("Swan", "白鳥"),
    ("Acorn", "団栗"),
    ("Shamisen", "三味線"),
    ("Candle", "蝋燭"),
    ("Lighthouse", "灯台"),
    ("Cherry", "桜桃"),
    ("Dragonfly", "蜻蛉"),
    ("Mask", "面"),
    ("Penguin", "ペンギン"),
    ("Frog", "蛙"),
    ("Kettle", "薬缶"),
    ("Mountain", "山"),
    ("Compass", "羅針盤"),
    ("Swallow", "燕"),
    ("Mitten", "手袋"),
    ("Harp", "竪琴"),
    ("Ribbon", "リボン"),
    ("Butterfly", "蝶"),
    ("Snowflake", "雪"),
    ("Torii", "鳥居"),
    ("Turtle", "亀"),
    ("Elephant", "象"),
    ("Scissors", "鋏"),
    ("Arrow", "矢"),
    ("Crab", "蟹"),
    ("Octopus", "蛸"),
    ("Balloon", "気球"),
    ("Bee", "蜂"),
    ("Windmill", "風車"),
    ("Shell", "貝"),
    ("Pagoda", "塔"),
    ("Comb", "櫛"),
    ("Drum", "太鼓"),
    ("Anchor", "錨"),
    ("Deer", "鹿"),
    ("Star", "星"),
    ("Dragon", "竜"),
    ("Feather", "羽"),
    ("Bell", "鈴"),
    ("Squid", "烏賊"),
    ("Snake", "蛇"),
    ("Fan", "扇"),
    ("Bow", "弓"),
];

/// The kanji of each level, by tier and grouped by meaning, in the order of
/// `FIGURES`. The sorting is this project's own.
const THEMES: [&[(&str, &str)]; 6] = [
    &[
        (
            "Numbers and time",
            "日一年十二三時月五四今九八六七午百千半万毎週分円多少",
        ),
        (
            "Nature, food and size",
            "山川水土木天火花雨魚空気白金電大小高長新古安食飲生",
        ),
        (
            "Places and directions",
            "国会社店駅道車上下左右中外前後先東西南北入出行来間買",
        ),
        (
            "People, senses and study",
            "人子女男母父友手目口足耳名学校本書読語話言聞見何立休",
        ),
    ],
    &[
        (
            "People, body and health",
            "民者員自主首体族親弟兄妹姉私頭顔心死病医薬力好悪強弱短太低元不",
        ),
        (
            "Food, shopping and things",
            "飯茶菜肉味料品物売借貸洗服着作使用切注持代有質特別計重軽同以",
        ),
        (
            "Nature, seasons and colors",
            "海野田池森林洋春夏秋冬風光朝昼夕夜暑寒黒赤青色銀地明暗鳥牛犬曜",
        ),
        (
            "Town, home and work",
            "市京都区県町村場所館堂屋家室門院台世界方広住建工業仕働産図事",
        ),
        (
            "Travel and movement",
            "発通進運転乗送急止起帰去歩走旅近遠動回待集便引開始終早度合",
        ),
        (
            "Study, language and art",
            "題問答試験研究教文字説英漢習勉写映画歌音楽声紙意思考知理真正",
        ),
    ],
    &[
        (
            "People, body and family",
            "身夫婦児妻彼歳若脳指面性育健療命独優宅様呼迎訪助与神福美愛保効",
        ),
        (
            "Feelings and thinking",
            "信感情疑想念望観察識認求必要難易苦良可否非確解判決定断実無処由",
        ),
        (
            "Nature and food",
            "米島原石農葉景港谷候湾岸竹馬河根油園環種流球象深冷果採満消然",
        ),
        (
            "Travel and movement",
            "連交向線渡移路接登速飛降航寄込返逆過放達橋階席座復配落取受付超",
        ),
        (
            "Place and shape",
            "部内全側両位置境域辺横形型周央幅細直平点状拡展並戸丸極支張容況",
        ),
        (
            "Time and order",
            "期続初次昨予末再久未番常在存残旧際段現最限程故完余成活変化換",
        ),
        (
            "Talking and recording",
            "記報告談述評批講録編号伝辞示表約論査検調申史歴課例第組件参科介",
        ),
        (
            "Money and trade",
            "済資価利得費収商財値販貿富給経営券額量率算割増減積数賞供客輸蔵",
        ),
        (
            "Work, tools and skill",
            "機設造製技術具器管装備鉄材職務任労役演劇舞能担専師授修導整構針",
        ),
        (
            "Links and comparison",
            "相関共和各比差違他類般諸単異適応当基準因的式結係加含除対格補個",
        ),
        (
            "Government and rules",
            "政議党選制治公総領権府委官局省州王条法規副革改団協案税禁印標欧",
        ),
        (
            "Conflict and danger",
            "戦軍争武兵勝敗負守防警殺破暴突打投捕追退危害亡反競将責捜失勢被",
        ),
    ],
    &[
        (
            "Food and kitchen",
            "香酒塩焼杯甘乳卵喫湯粉辛麦菓皿蒸脂粒濃毒沸燃箱袋筒包薄豊混械貯",
        ),
        (
            "Body and health",
            "背血骨臓歯胸腕毛肩腹腰髪肌鼻膚皮胃息痛老康齢疲眠寝汗涙救看吸頂",
        ),
        (
            "Plants, animals and clothes",
            "植羽草枝咲枯緑黄紅虫猫鳴群畜畑耕綿糸匹角節坂棒灰布衣靴帽帯純",
        ),
        (
            "Sky, weather and time",
            "星宇宙陽晴雪雲曇暖涼季温熱昇照吹乾燥散煙暮翌晩灯秒昔永途更刻延",
        ),
        (
            "Water, sea and stone",
            "船陸波浮岩漁砂泉湖浅沈泳氷泥舟貝液湿滴溶鉱銅炭玉底凍掘清浴宝干",
        ),
        (
            "Buildings and places",
            "宿署庁城庭築居庫寺殿郊壁柱床窓畳軒坊塔板層隅奥裏囲郵駐机占到泊",
        ),
        (
            "Hands and actions",
            "伸抜押抱触払探折操捨掃拾挟刺塗磨濯拝召戻替埋届詰留絡越束傾遊伺",
        ),
        (
            "Feelings and wishes",
            "幸喜静善笑願希欲夢悲快悩敬恋泣恥勇忘祈努頼怒志慣精依忙肯承賛珍",
        ),
        (
            "Amount, size and hardness",
            "倍均億巨枚複厚双片零兆狭測普皆硬軟柔鋭鈍固等較互似輪順了雑列緒",
        ),
        (
            "Art, writing and study",
            "芸版曲著誌刊像絵筆章詞冊巻簡練級卒徒績訓律才賢覚刷踊符略則令札",
        ),
        (
            "People, custom and money",
            "婚姓祖孫娘童幼君臣仲紹招礼祭仏祝御貨募勤雇賃預贈貧栄恵荷尊司偉",
        ),
        (
            "Danger and trouble",
            "険罪停爆乱圧損倒犯汚逃盗恐怖迷困欠誤閉絶震遅荒封叫憎仮許偶",
        ),
    ],
    &[
        (
            "Plants and farming",
            "稲樹桜梅菊杉柳茂華栽培繁芳芝葛牧殖飼稼糧垣縄俵盛拓",
        ),
        (
            "Animals and food",
            "鹿熊竜亀鶴鯨駒翼釣獲酸糖煮熟腐滋鮮渋尾猛缶瓶豆梨養",
        ),
        (
            "Body and health",
            "筋傷患診症肝剤脚肺胞眼脈妊胆肥須膨粘麻視障耐屈衰姿冒",
        ),
        (
            "People and character",
            "我僕己輩姫誕孤稚孝丈仙隣雄俊仁貞士秀哲愚庶威豪顧曽奇朗功践陳遇",
        ),
        (
            "Feelings and mind",
            "惑焦驚歓慰嫌悔懐慢狂奮憶悟恩誇惨騒慎穏懇誠寛忠励頑慮駄緩秘紛雰",
        ),
        (
            "House and tools",
            "邸房舎荘棟炉鏡帳架軸鎖枠盤礎壇欄卓冠柄鋼堅鑑隔覆索玄陰斜隠",
        ),
        (
            "Land, water and fire",
            "丘岳穴沼滝瀬潮浪涯沿源露漏浸没潜漂噴雷炎災壌浄滑崩壊滅烈端臨",
        ),
        (
            "Names of people and places",
            "沢井岡松阪崎奈埼韓藤佐江沖栃岐阜茨潟津浦郷里街浜郎堀塚亜吉紀跡",
        ),
        (
            "Movement",
            "離及踏避迫撤還至往巡駆躍遂遭滞距径軌随揺揚墜透逸促催推脱翻徐",
        ),
        (
            "Hands and actions",
            "提摘振執握控扱掛携挑排抑択把抽披撮擦拍撲拒抵敷据搭掲擁揮削措摩",
        ),
        (
            "Words and sound",
            "訳弁称請詳唱喚勧諮諭黙稿載聴響諾啓銘唆項誓謝旨薦覧奨尋徹",
        ),
        (
            "Threads and links",
            "織維縮継緯繊縁綱懸添伴絞繰締括網融渉従貫縦裂系併籍譲誘致析",
        ),
        (
            "Beauty, art and color",
            "雅飾彩錦紫紋粧輝染彫俳詩句棋淡丹影魅妙趣奏描塾鈴模創彰顕巧博",
        ),
        (
            "Time, degree and state",
            "微漫激厳緊暫既即唯殊概偏恒虚素密妥甲丁昭態却瞬暇旬隆尽敏為是尚",
        ),
        (
            "Faith and ceremony",
            "宮宗聖霊鬼魔墓葬喪斎牲犠祥寿慶賀儀典徳祉幻義遺誉斉序興泰粛",
        ),
        (
            "Money and goods",
            "株債償購貢賠益需銭納託契舗簿倉蓄献酬卸貴裕充剰隻徴棄廃勘騰",
        ),
        (
            "Government and office",
            "氏統派策閣挙企票盟邦僚宣施援幹衆幕帝皇陛閥郡圏就准遣兼属拠克",
        ),
        (
            "Law and crime",
            "裁証監審訴憲逮刑罰獄訟廷懲偽詐欺賄拐拘戒範秩免釈倫虐謀陥妨阻脅",
        ),
        (
            "War and weapons",
            "撃核討攻隊抗塁陣闘弾射銃砲盾剣矢艦敵襲侵旗覇矛勲狙督艇衛護衝奪",
        ),
    ],
    &[
        (
            "Food and cooking",
            "鍋釜炊漬汁醸酵酢酪丼膳餅箸麺煎酎蜜芋飽宴酌串辣臼搾渇穀享",
        ),
        (
            "Body",
            "髄尿腎掌膜脇腸舌胎肪胴椎唇爪瞳眉股脊膝肢喉肘咽腺顎頰尻牙拳骸貌",
        ),
        (
            "Illness and rest",
            "疾菌疫癒娠盲窒餓飢吐痢腫痘痩瘍痴痕癖酔剖睡憩嗅唾哺泌醒昧臭窮堪",
        ),
        (
            "Animals and hunting",
            "虎獣蛇猿羊豚鶏蛍蚊蜂巣狩猟雌跳騎蹴殻斑貪逐蛮蚕踪餌",
        ),
        (
            "Plants and fields",
            "桑穂芽苗柿桃茎藻穫刈墾畝薪沃采繭芯鎌薫旺朽畔梗萎籠潤",
        ),
        (
            "Land, water and weather",
            "漠洞堤溝峡峰峠岬礁渓麓崖窟洪渦沙霧嵐虹霜泡澄濁湧孔坑塊堆闇暁濫",
        ),
        (
            "Buildings and home",
            "棚廊亭寮郭扉瓦塀桟楼呂柵椅枕傘坪栓桁蓋槽隙塞塡宛鉢蔽",
        ),
        (
            "Clothes, jewels and color",
            "裸袖襟裾巾縫紡紺藍褐朱珠璃瑠璧漆紳履麗艶匂粋扇戴絹繕",
        ),
        (
            "Music, craft and play",
            "謡琴碁鐘鼓弦笛譜韻詠吟唄伎戯娯玩塑墨陶匠窯鋳楷稽擬賭弄拙眺閑",
        ),
        (
            "Metal, tools and ships",
            "鉛刃刀弓鍛錬冶硝硫錠鍵磁晶凸凹砕粗斬枢汽帆舶舷旋緻弧剝衡矯勾",
        ),
        (
            "People and family",
            "嫁伯僧尼翁叔俺奴侍嬢婿嫡婆侶戚誰姻媛某嗣隷儒肖昆賓俗陪卑疎恣",
        ),
        (
            "Virtue and calm",
            "剛謙潔慈寧恭悦愉睦悠淑篤廉謹摯爽佳朴敢忍褒宜諧遜倹衷傑扶遵赦壮",
        ),
        (
            "Sadness, fear and envy",
            "嘆憂悼憾哀憤慨恨愁怨嫉妬羨惜慌惧煩慄畏羞憬憧諦嘲傲鬱寂怠惰慕凄",
        ),
        (
            "Words and documents",
            "呈訂叙抄謄彙喩詮箋閲媒嘱該喝款偵附倣挨拶乞貼錯糾頒瞭暦",
        ),
        (
            "Amount and size",
            "寸尺斤厘升斗壱弐乙丙又且但幾凡甚僅箇頻累遍冗庸頃旦宵如猶汎寡乏",
        ),
        (
            "Movement and change",
            "赴搬循垂伏遮迭迅奔挿逓漸罷遡溺頓凝綻捗傍摂拭抹捉捻屯堕耗氾汰勃",
        ),
        (
            "Faith, death and mystery",
            "邪魂禅墳碑弔棺呪冥訃刹詣妖怪幽謎逝忌禍厄崇奉盆仰弥虞妄曖臆",
        ),
        (
            "Court, rank and tax",
            "宰藩侯爵勅詔帥尉曹租幣俸璽賜謁賦吏后妃陵遷班轄征鎮唐呉畿那朕羅",
        ),
        (
            "Harm and crime",
            "殴縛辱伐窃賊拷囚虜殉劾斥罵嚇酷凶毀潰挫拉苛𠮟錮淫賂侮蔑劣醜弊匿",
        ),
    ],
];

/// Words picked per kanji, and the stage a kanji needs before its words open.
const WORDS_PER_KANJI: usize = 2;
const KNOWN: i64 = 5;

#[derive(Debug, Clone)]
pub struct Word {
    pub seq: i64,
    pub word: String,
    pub reading: String,
    pub meaning: String,
}

pub struct Level {
    pub tier: usize,
    pub theme: &'static str,
    pub kanji: Vec<String>,
    pub words: Vec<Word>,
}

pub struct Course {
    /// Level 1 is `levels[0]`.
    pub levels: Vec<Level>,
    by_kanji: HashMap<String, usize>,
}

pub const JLPT: [&str; 5] = ["N5", "N4", "N3", "N2", "N1"];

/// JLPT level of a text by its hardest kanji, as an index of `JLPT`: a rough
/// match, like the tiers. A kanji outside the course is N1. A word in kana
/// counts as N4: the dictionaries don't say.
pub fn jlpt(text: &str) -> usize {
    let of = |c: char| {
        let has = |themes: &&[(&str, &str)]| themes.iter().any(|(_, list)| list.contains(c));
        let tier = THEMES.iter().position(|t| has(&&t[..]));
        tier.map_or(4, |t| t.min(4))
    };
    text.chars()
        .filter(|c| crate::kana::is_kanji(*c) && !matches!(c, '々' | '〆' | 'ヶ'))
        .map(of)
        .max()
        .unwrap_or(1)
}

/// The tier and theme that teach a kanji. One without a theme (a newer
/// dictionary may add some) goes to the last theme of its old JLPT class.
fn place(kanji: &str, jlpt: Option<i64>) -> (usize, usize) {
    for (tier, themes) in THEMES.iter().enumerate() {
        if let Some(n) = themes.iter().position(|(_, list)| list.contains(kanji)) {
            return (tier, n);
        }
    }
    let tier = match jlpt {
        Some(4) => 0,
        Some(3) => 1,
        Some(2) => 3,
        _ => 5,
    };
    (tier, THEMES[tier].len() - 1)
}

impl Course {
    pub fn build(conn: &Connection) -> Result<Course> {
        let mut st = conn.prepare(
            "SELECT literal, jlpt FROM kanji_dict WHERE grade BETWEEN 1 AND 8
             ORDER BY freq IS NULL, freq, strokes, literal",
        )?;
        let rows = st
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut parts = THEMES.map(|themes| vec![Vec::new(); themes.len()]);
        for (kanji, jlpt) in rows {
            let (tier, n) = place(&kanji, jlpt);
            parts[tier][n].push(kanji);
        }
        let mut levels = Vec::new();
        for (tier, parts) in parts.into_iter().enumerate() {
            for (n, kanji) in parts.into_iter().enumerate() {
                if !kanji.is_empty() {
                    levels.push(Level {
                        tier,
                        theme: THEMES[tier][n].0,
                        kanji,
                        words: Vec::new(),
                    });
                }
            }
        }
        let by_kanji = levels
            .iter()
            .enumerate()
            .flat_map(|(i, l)| l.kanji.iter().map(move |k| (k.clone(), i)))
            .collect();
        let mut course = Course { levels, by_kanji };
        course.pick_words(conn)?;
        Ok(course)
    }

    /// Give each kanji its most common words. A word belongs to the level of
    /// its latest kanji, so it never needs a kanji that comes later.
    fn pick_words(&mut self, conn: &Connection) -> Result<()> {
        let mut st = conn.prepare("SELECT seq, prio, json FROM jm_entry WHERE prio >= 3")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut candidates: Vec<(i64, usize, Word, usize)> = Vec::new();
        for row in rows {
            let (seq, prio, json) = row?;
            let entry: Entry = serde_json::from_str(&json)?;
            let (Some(word), Some(sense)) = (entry.k.first(), entry.s.first()) else {
                continue;
            };
            let len = word.chars().count();
            let odd = ["arch", "obs", "vulg", "derog", "X", "rare", "dated"];
            if len > 5 || sense.misc.iter().any(|m| odd.contains(&m.as_str())) {
                continue;
            }
            let kanji: Vec<String> = word
                .chars()
                .filter(|c| is_kanji(*c))
                .map(String::from)
                .collect();
            let levels: Option<Vec<usize>> = kanji.iter().map(|k| self.level_of(k)).collect();
            let Some(level) = levels.and_then(|l| l.into_iter().max()) else {
                continue;
            };
            let Some(reading) = entry.readings_for(word).first().cloned() else {
                continue;
            };
            // Words normally written in kana are poor practice for their kanji.
            let usually_kana = sense.misc.iter().any(|m| m == "uk");
            let score = prio - if usually_kana { 12 } else { 0 };
            let meaning = sense
                .gloss
                .iter()
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            candidates.push((
                -score,
                len,
                Word {
                    seq,
                    word: word.clone(),
                    reading,
                    meaning,
                },
                level,
            ));
        }
        candidates.sort_by_key(|c| (c.0, c.1, c.2.seq));
        let mut have: HashMap<char, usize> = HashMap::new();
        let mut seen: HashSet<String> = HashSet::new();
        for (_, _, word, level) in candidates {
            let own: Vec<char> = word
                .word
                .chars()
                .filter(|c| self.level_of(c.encode_utf8(&mut [0; 4])) == Some(level))
                .collect();
            let wanted = own
                .iter()
                .any(|c| have.get(c).copied().unwrap_or(0) < WORDS_PER_KANJI);
            if wanted && seen.insert(word.word.clone()) {
                for c in own {
                    *have.entry(c).or_default() += 1;
                }
                self.levels[level].words.push(word);
            }
        }
        Ok(())
    }

    /// Index of the level that teaches this kanji.
    pub fn level_of(&self, kanji: &str) -> Option<usize> {
        self.by_kanji.get(kanji).copied()
    }

    /// Index of the level of its latest kanji.
    pub fn level_of_item(&self, item: &Item) -> Option<usize> {
        let kanji = items::kanji_in(&item.characters);
        kanji.iter().filter_map(|k| self.level_of(k)).max()
    }

    pub fn figure(&self, index: usize) -> (&'static str, &'static str) {
        FIGURES[index % FIGURES.len()]
    }

    /// Indexes of the levels in the same JLPT group.
    pub fn group(&self, index: usize) -> Vec<usize> {
        let name = |i: usize| TIERS[self.levels[i].tier].name;
        (0..self.levels.len())
            .filter(|i| name(*i) == name(index))
            .collect()
    }
}

// ---------------------------------------------------------------- progress

#[derive(Debug, Clone, Copy)]
pub struct Known {
    pub id: i64,
    pub stage: i64,
    /// Reached glow at least once.
    pub passed: bool,
}

/// The user's kanji and words, by characters.
pub struct Progress {
    kanji: HashMap<String, Known>,
    vocab: HashMap<String, Known>,
    opened: Vec<usize>,
    /// The level the user switched to, if any.
    chosen: Option<usize>,
}

impl Progress {
    pub fn load(conn: &Connection) -> Result<Progress> {
        let mut p = Progress {
            kanji: HashMap::new(),
            vocab: HashMap::new(),
            opened: opened(conn)?,
            chosen: db::get_meta(conn, CHOSEN)?
                .and_then(|v| v.parse::<usize>().ok())
                .and_then(|level| level.checked_sub(1)),
        };
        let mut st = conn.prepare(
            "SELECT kind, characters, id, stage, passed_at IS NOT NULL OR stage >= ?1
             FROM item WHERE kind IN ('kanji', 'vocab') ORDER BY stage",
        )?;
        let rows = st.query_map([KNOWN], |r| {
            let known = Known {
                id: r.get(2)?,
                stage: r.get(3)?,
                passed: r.get(4)?,
            };
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, known))
        })?;
        for row in rows {
            let (kind, chars, known) = row?;
            if kind == "kanji" {
                &mut p.kanji
            } else {
                &mut p.vocab
            }
            .insert(chars, known);
        }
        Ok(p)
    }

    pub fn kanji(&self, k: &str) -> Option<Known> {
        self.kanji.get(k).copied()
    }

    pub fn word(&self, w: &str) -> Option<Known> {
        self.vocab.get(w).copied()
    }

    /// A word opens once all of its kanji are known.
    pub fn word_ready(&self, w: &str) -> bool {
        items::kanji_in(w)
            .iter()
            .all(|k| self.kanji(k).is_some_and(|k| k.stage >= KNOWN))
    }

    pub fn status(&self, course: &Course, index: usize) -> Status {
        let kanji = &course.levels[index].kanji;
        let known = kanji
            .iter()
            .filter(|k| self.kanji(k).is_some_and(|k| k.passed))
            .count();
        let started = kanji.iter().filter(|k| self.kanji(k).is_some()).count();
        Status {
            level: index + 1,
            name: course.figure(index).0,
            name_ja: course.figure(index).1,
            theme: course.levels[index].theme,
            total: kanji.len(),
            known,
            started,
            needed: (kanji.len() * 9).div_ceil(10),
            passed: known * 10 >= kanji.len() * 9,
            open: self.opened.contains(&index),
        }
    }

    /// The kanji that still have to glow in the constellation of now, and the few
    /// left dark in the ones before it. They go first in reviews.
    pub fn wanted(&self, course: &Course) -> Vec<String> {
        let Some(now) = self.current(course) else {
            return Vec::new();
        };
        let levels =
            (0..course.levels.len()).filter(|l| self.goes_first(course, now.level - 1, *l));
        let kanji = levels.flat_map(|l| course.levels[l].kanji.iter());
        let dark = kanji.filter(|k| self.kanji(k).is_some_and(|k| !k.passed));
        dark.cloned().collect()
    }

    /// The constellation of now, and passed ones before it that may have dark kanji.
    fn goes_first(&self, course: &Course, now: usize, level: usize) -> bool {
        level == now || level < now && self.status(course, level).passed
    }

    /// Lessons in the order that completes one constellation after another:
    /// kanji up to the one of now, their words, then level by level.
    pub fn sort_lessons(&self, course: &Course, list: &mut [Item]) {
        let now = self.current(course).map(|s| s.level - 1);
        let first: Vec<bool> = (0..course.levels.len())
            .map(|l| now.is_some_and(|now| self.goes_first(course, now, l)))
            .collect();
        // Stable, so equal items keep the order in which they were added.
        list.sort_by_key(|i| {
            let word = i.kind == "vocab";
            match course.level_of_item(i) {
                _ if i.kind == "component" => (0, false, 0, false),
                Some(l) if first[l] => (1, word, l, false),
                Some(l) => (2, false, l, word),
                None => (3, false, 0, false),
            }
        });
    }

    /// The level the user switched to until it is passed, else the first that
    /// isn't passed yet.
    pub fn current(&self, course: &Course) -> Option<Status> {
        let chosen = self.chosen.filter(|l| *l < course.levels.len());
        chosen
            .into_iter()
            .chain(0..course.levels.len())
            .map(|i| self.status(course, i))
            .find(|s| !s.passed)
    }
}

/// A level is passed when 90% of its kanji have reached glow.
#[derive(Debug, Serialize)]
pub struct Status {
    pub level: usize,
    pub name: &'static str,
    pub name_ja: &'static str,
    /// What the kanji have in common.
    pub theme: &'static str,
    pub total: usize,
    pub known: usize,
    pub started: usize,
    pub needed: usize,
    pub passed: bool,
    pub open: bool,
}

fn opened(conn: &Connection) -> Result<Vec<usize>> {
    Ok(db::get_meta(conn, "open_levels")?
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default())
}

/// The number of the level the user switched to.
const CHOSEN: &str = "study_level";

/// Make a level the constellation of now, and open it if it isn't yet.
pub fn switch(conn: &mut Connection, course: &Course, index: usize, now: i64) -> Result<()> {
    open(conn, course, index, now)?;
    db::set_meta(conn, CHOSEN, &(index + 1).to_string())
}

/// Put a level's kanji into lessons, plus the words that are ready.
/// Returns how many kanji and words were added.
pub fn open(
    conn: &mut Connection,
    course: &Course,
    index: usize,
    now: i64,
) -> Result<(usize, usize)> {
    let level = course.levels.get(index).context("no such level")?;
    let added = items::add_kanji(conn, &level.kanji, false, now)?
        .iter()
        .filter(|(_, new)| *new)
        .count();
    let mut open = opened(conn)?;
    if !open.contains(&index) {
        open.push(index);
        db::set_meta(conn, "open_levels", &serde_json::to_string(&open)?)?;
    }
    let words = unlock_words(conn, course, now)?.len();
    Ok((added, words))
}

/// Add the words of opened levels whose kanji are all known by now.
pub fn unlock_words(conn: &mut Connection, course: &Course, now: i64) -> Result<Vec<String>> {
    let progress = Progress::load(conn)?;
    let tx = conn.transaction()?;
    let mut out = Vec::new();
    for level in progress.opened.iter().filter_map(|i| course.levels.get(*i)) {
        for w in &level.words {
            if progress.word(&w.word).is_some() || !progress.word_ready(&w.word) {
                continue;
            }
            let entry = dict::entry(&tx, w.seq)?.context("dictionary entry is gone")?;
            if items::add_vocab(&tx, &entry, &w.word, &w.reading, "", now)?.1 {
                out.push(w.word.clone());
            }
        }
    }
    tx.commit()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_constellation_goes_before_the_next() {
        let conn = db::open(std::path::Path::new(":memory:")).unwrap();
        let level = |kanji: &str| Level {
            tier: 0,
            theme: "",
            kanji: kanji.chars().map(String::from).collect(),
            words: Vec::new(),
        };
        // Ten of the first level's eleven glow, so it is passed with one dark.
        let levels = vec![level("一二三四五六七八九十百"), level("木林"), level("家")];
        let by_kanji = levels
            .iter()
            .enumerate()
            .flat_map(|(i, l)| l.kanji.iter().map(move |k| (k.clone(), i)))
            .collect();
        let course = Course { levels, by_kanji };
        let add = |kind: &str, chars: &str, stage: i64| {
            conn.execute(
                "INSERT INTO item(kind, characters, meanings, stage, available_at, created_at)
                 VALUES (?1, ?2, '[\"x\"]', ?3, 1, 1)",
                rusqlite::params![kind, chars, stage],
            )
            .unwrap();
        };
        for k in "一二三四五六七八九十".chars() {
            add("kanji", &k.to_string(), 6);
        }
        add("vocab", "家", 0);
        add("kanji", "家", 0);
        add("vocab", "木の家", 0);
        add("vocab", "百", 0);
        add("kanji", "林", 0);
        add("kanji", "百", 0);
        add("kanji", "木", 4);
        add("vocab", "する", 1);
        let progress = Progress::load(&conn).unwrap();
        assert_eq!(progress.current(&course).unwrap().level, 2);
        assert_eq!(progress.wanted(&course), ["百", "木", "林"]);

        let mut list = items::lessons(&conn, -1).unwrap();
        progress.sort_lessons(&course, &mut list);
        let order: Vec<_> = list
            .iter()
            .map(|i| format!("{} {}", i.kind, i.characters))
            .collect();
        let wish = [
            "kanji 百",
            "kanji 林",
            "vocab 百",
            "kanji 家",
            "vocab 家",
            "vocab 木の家",
        ];
        assert_eq!(order, wish);

        // After a switch its level goes first, and the unfinished one waits.
        db::set_meta(&conn, CHOSEN, "3").unwrap();
        let switched = Progress::load(&conn).unwrap();
        assert_eq!(switched.current(&course).unwrap().level, 3);
        assert_eq!(switched.wanted(&course), ["百", "家"]);
        switched.sort_lessons(&course, &mut list);
        assert_eq!(list[1].characters, "家");
        assert_eq!(list.last().unwrap().characters, "林");
        // A passed level gives way to the first unfinished one.
        db::set_meta(&conn, CHOSEN, "1").unwrap();
        let passed = Progress::load(&conn).unwrap();
        assert_eq!(passed.current(&course).unwrap().level, 2);

        // 木 comes before shakier items, and is due whatever the cap says.
        let first = progress.wanted(&course);
        let due = items::due(&conn, 10, Some(1), &first).unwrap();
        assert_eq!(due[0].characters, "木");
        assert_eq!(items::due_first(&conn, 10, &first).unwrap(), 1);
    }

    #[test]
    fn every_themed_kanji_is_in_one_theme() {
        let all = || THEMES.iter().flat_map(|t| t.iter());
        let kanji: Vec<char> = all().flat_map(|(_, list)| list.chars()).collect();
        assert_eq!(kanji.iter().collect::<HashSet<_>>().len(), kanji.len());
        assert_eq!(kanji.len(), 2136);
        assert_eq!(all().count(), FIGURES.len());
        for (name, list) in all() {
            assert!((25..=31).contains(&list.chars().count()), "{name}");
        }
    }

    #[test]
    fn a_kanji_without_a_theme_is_kept() {
        assert_eq!(place("人", Some(4)), (0, 3));
        assert_eq!(place("々", Some(2)), (3, THEMES[3].len() - 1));
        assert_eq!(place("々", None), (5, THEMES[5].len() - 1));
    }
}
