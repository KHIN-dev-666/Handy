//! Decides whether a replacement looks like a misheard word worth learning:
//! short, sounding or spelled like what the transcript said, and not an
//! everyday word.

use super::diff::{is_cjk, tokenize, Correction, Token};
use natural::phonetics::soundex;
use pinyin::ToPinyin;
use strsim::levenshtein;

/// Longest correction (in characters, spaces excluded) worth learning.
const MAX_TO_CHARS: usize = 10;
const MAX_FROM_CHARS: usize = 14;

/// Why a correction was not learned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterRejection {
    TooLong,
    NoLetters,
    CommonWord,
    SoundsDifferent,
}

fn letter_count(s: &str) -> usize {
    s.chars().filter(|c| !c.is_whitespace()).count()
}

/// Checks one correction. `Ok` means it is worth learning.
pub fn check(c: &Correction) -> Result<(), FilterRejection> {
    if letter_count(&c.to) > MAX_TO_CHARS || letter_count(&c.from) > MAX_FROM_CHARS {
        return Err(FilterRejection::TooLong);
    }
    if !c.to.chars().any(|ch| ch.is_alphabetic()) {
        return Err(FilterRejection::NoLetters);
    }
    if is_common(&c.to) {
        return Err(FilterRejection::CommonWord);
    }
    if similarity(&c.from, &c.to) < MIN_SIMILARITY {
        return Err(FilterRejection::SoundsDifferent);
    }
    Ok(())
}

/// Whether `from` is safe to replace verbatim in future transcripts: long
/// enough and not an everyday word that also appears where it is right.
pub fn safe_to_replace_exactly(from: &str) -> bool {
    let n = letter_count(from);
    let all_cjk = from.chars().filter(|c| !c.is_whitespace()).all(is_cjk);
    let long_enough = if all_cjk { n >= 2 } else { n >= 3 };
    long_enough && !is_common(from) && !from.chars().all(|c| c.is_ascii_digit())
}

// ---------------------------------------------------------------- common words

/// Everyday English words: correcting to one of these is a grammar fix, not
/// a vocabulary gap.
const COMMON_EN: &[&str] = &[
    "a", "about", "after", "again", "all", "also", "am", "an", "and", "any", "are", "as", "at",
    "back", "be", "because", "been", "before", "being", "but", "by", "can", "could", "day", "did",
    "do", "does", "done", "down", "each", "even", "every", "first", "for", "from", "get", "give",
    "go", "going", "good", "got", "had", "has", "have", "he", "her", "here", "him", "his", "how",
    "i", "if", "in", "into", "is", "it", "its", "it's", "just", "know", "last", "let", "like",
    "line", "look", "make", "man", "many", "me", "more", "most", "much", "my", "new", "no", "not",
    "now", "of", "off", "ok", "okay", "on", "one", "only", "or", "other", "our", "out", "over",
    "people", "right", "said", "same", "say", "see", "she", "should", "so", "some", "still",
    "such", "take", "than", "thank", "thanks", "that", "the", "their", "them", "then", "there",
    "these", "they", "thing", "think", "this", "those", "through", "time", "to", "too", "two",
    "up", "us", "use", "very", "want", "was", "way", "we", "well", "were", "what", "when", "where",
    "which", "while", "who", "why", "will", "with", "work", "would", "yeah", "yes", "you", "your",
    "it’s", "don't", "can't", "i'm", "we're", "you're", "they're",
];

/// Everyday Chinese characters (Traditional and Simplified). A two-character
/// correction made only of these is an ordinary word.
const COMMON_ZH: &str = "的一是不了人我在有他這这個个們们中來来上大為为和國国地到以說说時时要就出會会可也你對对生能而子那得於于著着下自之年過过發发後后作裡里用道行所然家種种事成方多經经麼么去法學学如都同現现當当沒没動动面起看定天分還还進进好小部其些主樣样理心她本前開开但因只從从想實实日軍军者意無无力它與与長长把機机十民第公此已工使情明性知全三又關关點点正業业外將将兩两高間间由問问很最重並并物手應应戰战向頭头文體体政美相見见被利什二等產产或新己制身果加西斯月話话合回特代內内信表化老給给世位次度門门任常先海通教兒儿原東东聲声提立及比員员解水名真論论處处走義义各入幾几口認认條条平系氣气題题活爾尔更別别打女變变四神總总何電电數数安少報报才結结反受目太量再感建務务做接必場场件計计管期市直德資资命山金指克許许統统區区保至隊队形社便空決决治展馬马科司五基眼書书非則则聽听白卻却界達达光放強强即像難难且權权思王象完設设式色路記记南品住告類类求據据程北邊边死張张該该交規规萬万取拉格望覺觉術术領领共確确傳传師师觀观清今切院讓让識识候帶带導导爭争運运笑飛飞風风步改收根干造言聯联持組组每濟济車车親亲極极林服快辦办議议往元英士證证近失轉转夫令準准布始怎呢存未遠远叫台單单影具羅罗字愛爱擊击流備备兵連连調调深商算質质團团集百需價价花黨党華华城石級级整府離离況况亞亚請请技際际約约示復复病息究線线似官火斷断精滿满支視视消越器容照須须九增研寫写稱称企八功嗎吗包片史委乎查輕轻易早曾除農农找裝装廣广顯显吧阿李標标談谈吃圖图念六引歷历首醫医局突專专費费號号盡尽另周較较注語语僅仅考落青隨随選选列武紅红響响雖虽推勢势參参希古眾众構构房半節节土投某案黑維维革劃划敵敌致陳陈律足態态護护七興兴派孩驗验責责營营星夠够章音跟志底站嚴严巴例防族供效續续施留講讲型料終终答緊紧黃黄絕绝奇察母京段依批群項项故按河米圍围江織织害鬥斗雙双境客紀纪采舉举殺杀攻父蘇苏密低朝友訴诉止細细願愿千值仍男錢钱破網网熱热助倒育屬属坐帝限船臉脸職职速刻樂乐否剛刚威毛狀状率甚獨独球般普怕彈弹校苦創创假久錯错承印晚蘭兰試试股拿腦脑預预誰谁益陽阳若哪微尼繼继送急血驚惊伤素藥药適适波夜省初喜衛卫源食險险待述陸陆習习置居勞劳財财環环排福納纳歡欢雷警獲获模充負负雲云停木遊游龍龙樹树疑層层冷洲衝冲射略範范竟句室異异激漢汉村哈策演簡简卡罪判擔担州靜静退既衣您宗積积餘余痛檢检差富靈灵協协角佔占配征修皮揮挥勝胜降階阶審审沉堅坚善媽妈劉刘讀读啊超免壓压銀银買买皇養养伊懷怀執执副亂乱抗犯追幫帮宣佛歲岁航優优怪香著田鐵铁控稅税左右份穿藝艺背陣阵草腳脚概惡恶塊块頓顿敢守酒島岛托央戶户烈洋哥索胡款靠評评版寶宝座釋释景顧顾弟登貨货互付伯慢歐欧換换閃闪";

fn is_common(word: &str) -> bool {
    let trimmed = word.trim();
    let tokens = tokenize(trimmed);
    // A single CJK character is never a vocabulary word on its own.
    if tokens.len() == 1 {
        if let Token::Cjk(_) = tokens[0] {
            return true;
        }
    }
    let all_cjk = trimmed.chars().all(is_cjk);
    if all_cjk {
        let n = trimmed.chars().count();
        return n <= 2 && trimmed.chars().all(|c| COMMON_ZH.contains(c));
    }
    if let [Token::Word(w)] = tokens.as_slice() {
        let lower = w.to_lowercase();
        // Inner capitals mark a name or brand ("LINE", "iPhone"), even when the
        // lowercase spelling is an everyday word.
        let inner_caps = w.chars().skip(1).any(|c| c.is_uppercase())
            || (w.chars().next().is_some_and(|c| c.is_lowercase())
                && w.chars().any(|c| c.is_uppercase()));
        return !inner_caps && COMMON_EN.contains(&lower.as_str());
    }
    false
}

// ------------------------------------------------------------------ similarity

const MIN_SIMILARITY: f64 = 0.5;

/// Pinyin syllable for a character, without tone.
fn syllable(c: char) -> Option<String> {
    c.to_pinyin().map(|p| p.plain().to_string())
}

/// Collapses sounds speech recognition commonly confuses in Mandarin
/// (retroflex vs. dental, n/l, front vs. back nasals, f/h).
fn fuzzy_syllable(s: &str) -> String {
    let mut s = s.to_string();
    for (from, to) in [("zh", "z"), ("ch", "c"), ("sh", "s")] {
        if let Some(rest) = s.strip_prefix(from) {
            s = format!("{to}{rest}");
        }
    }
    if let Some(rest) = s.strip_prefix('n') {
        if !rest.is_empty() {
            s = format!("l{rest}");
        }
    }
    if let Some(rest) = s.strip_prefix('f') {
        s = format!("h{rest}");
    }
    for (from, to) in [("ang", "an"), ("eng", "en"), ("ing", "in")] {
        if let Some(stem) = s.strip_suffix(from) {
            s = format!("{stem}{to}");
            break;
        }
    }
    s
}

/// A spoken-form key: CJK as pinyin syllables, other words lowercased.
fn sound_units(text: &str) -> Vec<String> {
    let mut units = Vec::new();
    for t in tokenize(text) {
        match t {
            Token::Cjk(c) => units.push(syllable(c).unwrap_or_else(|| c.to_string())),
            Token::Word(w) => units.push(w.to_lowercase()),
            Token::Space | Token::Punct(_) => {}
        }
    }
    units
}

fn ratio(a: &str, b: &str) -> f64 {
    let max = a.chars().count().max(b.chars().count());
    if max == 0 {
        return 1.0;
    }
    1.0 - levenshtein(a, b) as f64 / max as f64
}

fn syllable_score(a: &str, b: &str) -> f64 {
    if a == b {
        1.0
    } else if fuzzy_syllable(a) == fuzzy_syllable(b) {
        0.85
    } else {
        let r = ratio(a, b);
        if r >= 0.5 {
            r
        } else {
            0.0
        }
    }
}

/// English spelled-out key that maps letters to rough sounds, so "cloud"
/// and "claude" or "kelaode" line up.
fn latin_sound_key(s: &str) -> String {
    let s = s.to_lowercase();
    let mut out = String::new();
    for c in s.chars().filter(|c| c.is_ascii_alphanumeric()) {
        let mapped = match c {
            'k' | 'q' => 'c',
            'z' => 's',
            'v' | 'w' => 'u',
            'y' => 'i',
            'o' => 'a',
            'e' => 'a',
            other => other,
        };
        if !out.ends_with(mapped) {
            out.push(mapped);
        }
    }
    out
}

/// How alike two spellings sound, from 0 (unrelated) to 1 (the same).
pub fn similarity(from: &str, to: &str) -> f64 {
    let from_cjk = from.chars().any(is_cjk);
    let to_cjk = to.chars().any(is_cjk);
    let a = sound_units(from);
    let b = sound_units(to);
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }

    if from_cjk && to_cjk && a.len() == b.len() {
        // Same length: compare syllable by syllable.
        let total: f64 = a.iter().zip(&b).map(|(x, y)| syllable_score(x, y)).sum();
        return total / a.len() as f64;
    }

    if !from_cjk && !to_cjk {
        let (fa, fb) = (a.join(" "), b.join(" "));
        if fa == fb {
            return 1.0; // only capitalization changed
        }
        let spelled = ratio(&a.concat(), &b.concat());
        let sounded = ratio(&latin_sound_key(&fa), &latin_sound_key(&fb));
        let soundex_match = a.len() == 1 && b.len() == 1 && soundex(&a[0], &b[0]);
        let best = spelled.max(sounded);
        return if soundex_match { best.max(0.6) } else { best };
    }

    // Mixed scripts or different lengths: compare the joined sound keys.
    let ja: String = a.iter().map(|u| fuzzy_syllable(u)).collect();
    let jb: String = b.iter().map(|u| fuzzy_syllable(u)).collect();
    ratio(&latin_sound_key(&ja), &latin_sound_key(&jb))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(from: &str, to: &str) -> Correction {
        Correction {
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn traditional_characters_have_pinyin() {
        assert_eq!(syllable('臺').as_deref(), Some("tai"));
        assert_eq!(syllable('曉').as_deref(), Some("xiao"));
    }

    #[test]
    fn accepts_homophone_names() {
        assert_eq!(check(&c("王小明", "汪曉明")), Ok(()));
        assert_eq!(check(&c("大文", "大雯")), Ok(()));
        assert_eq!(check(&c("台北", "臺北")), Ok(()));
    }

    #[test]
    fn accepts_near_homophones() {
        // zh/z and eng/en confusions.
        assert_eq!(check(&c("張成", "臧晨")), Ok(()));
        // Retroflex vs dental, as a southern accent often produces.
        assert_eq!(check(&c("四十", "事實")), Err(FilterRejection::CommonWord));
        assert!(similarity("四十", "事實") > 0.8);
    }

    #[test]
    fn rejects_unrelated_chinese() {
        assert_eq!(
            check(&c("蘋果", "香蕉汁")),
            Err(FilterRejection::SoundsDifferent)
        );
        assert_eq!(
            check(&c("合約", "鄰居")),
            Err(FilterRejection::SoundsDifferent)
        );
    }

    #[test]
    fn accepts_english_spelling_fixes() {
        assert_eq!(check(&c("cloud code", "Claude Code")), Ok(()));
        assert_eq!(check(&c("chat gpt", "ChatGPT")), Ok(()));
        assert_eq!(check(&c("handy", "Handy")), Ok(()));
        assert_eq!(check(&c("Shopfy", "Shopify")), Ok(()));
    }

    #[test]
    fn accepts_english_heard_as_chinese() {
        assert!(similarity("克勞德", "Claude") >= MIN_SIMILARITY);
        assert_eq!(check(&c("酷夫", "Kufu")), Ok(()));
    }

    #[test]
    fn rejects_unrelated_english() {
        assert_eq!(
            check(&c("meeting", "Tuesday")),
            Err(FilterRejection::SoundsDifferent)
        );
    }

    #[test]
    fn rejects_common_words() {
        assert_eq!(check(&c("they", "there")), Err(FilterRejection::CommonWord));
        assert_eq!(check(&c("再", "在")), Err(FilterRejection::CommonWord));
        assert_eq!(check(&c("的話", "時候")), Err(FilterRejection::CommonWord));
        // A brand spelled like an everyday word is still learned.
        assert_eq!(check(&c("line", "LINE")), Ok(()));
    }

    #[test]
    fn rejects_long_or_letterless() {
        assert_eq!(
            check(&c("一二三四五六七八九十", "壹貳參肆伍陸柒捌玖拾零")),
            Err(FilterRejection::TooLong)
        );
        assert_eq!(check(&c("十", "10")), Err(FilterRejection::NoLetters));
    }

    #[test]
    fn exact_replacement_safety() {
        assert!(safe_to_replace_exactly("克勞德"));
        assert!(safe_to_replace_exactly("cloud code"));
        assert!(!safe_to_replace_exactly("台"));
        assert!(!safe_to_replace_exactly("line"));
        assert!(!safe_to_replace_exactly("ok"));
    }
}
