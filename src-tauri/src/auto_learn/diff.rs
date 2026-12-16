//! Finds the words a user replaced between a transcript and their edit of it.
//!
//! Text is split so Chinese/Japanese/Korean compare character by character
//! and everything else word by word, then aligned with a longest common
//! subsequence. Only replacements count: text that was purely added or
//! deleted says nothing about how a word was misheard.

/// One unit of text for alignment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Token {
    /// A single CJK character.
    Cjk(char),
    /// A run of letters/digits (with inner `'`, `-`, `.`, `&`).
    Word(String),
    Space,
    Punct(char),
}

impl Token {
    fn is_content(&self) -> bool {
        matches!(self, Token::Cjk(_) | Token::Word(_))
    }

    fn push_to(&self, out: &mut String) {
        match self {
            Token::Cjk(c) | Token::Punct(c) => out.push(*c),
            Token::Word(w) => out.push_str(w),
            Token::Space => out.push(' '),
        }
    }
}

pub(crate) fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF       // Hiragana, Katakana
        | 0x3400..=0x4DBF     // CJK Ext A
        | 0x4E00..=0x9FFF     // CJK Unified
        | 0xAC00..=0xD7AF     // Hangul
        | 0xF900..=0xFAFF     // CJK Compatibility
        | 0x20000..=0x2FA1F) // Ext B+
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() && !is_cjk(c)
}

pub(crate) fn tokenize(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if is_cjk(c) {
            tokens.push(Token::Cjk(c));
            i += 1;
        } else if is_word_char(c) {
            let start = i;
            i += 1;
            while i < chars.len() {
                let c = chars[i];
                let joiner = matches!(c, '\'' | '’' | '-' | '.' | '&')
                    && chars.get(i + 1).is_some_and(|n| is_word_char(*n));
                if is_word_char(c) || joiner {
                    i += 1;
                } else {
                    break;
                }
            }
            tokens.push(Token::Word(chars[start..i].iter().collect()));
        } else if c.is_whitespace() {
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            tokens.push(Token::Space);
        } else {
            tokens.push(Token::Punct(c));
            i += 1;
        }
    }
    tokens
}

/// A region where the two texts differ: `a[a_start..a_end]` became
/// `b[b_start..b_end]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hunk {
    a_start: usize,
    a_end: usize,
    b_start: usize,
    b_end: usize,
}

/// Above this many tokens on a side, alignment is skipped (too costly, and
/// such an edit is not a word correction anyway).
const MAX_TOKENS: usize = 1500;

fn diff_hunks(a: &[Token], b: &[Token]) -> Option<Vec<Hunk>> {
    // Trim the common prefix and suffix so the table stays small.
    let mut pre = 0;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf]
    {
        suf += 1;
    }
    let a_mid = &a[pre..a.len() - suf];
    let b_mid = &b[pre..b.len() - suf];
    if a_mid.len() > MAX_TOKENS || b_mid.len() > MAX_TOKENS {
        return None;
    }

    let (n, m) = (a_mid.len(), b_mid.len());
    // lcs[i][j] = LCS length of a_mid[i..], b_mid[j..]
    let mut lcs = vec![0u32; (n + 1) * (m + 1)];
    let idx = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[idx(i, j)] = if a_mid[i] == b_mid[j] {
                lcs[idx(i + 1, j + 1)] + 1
            } else {
                lcs[idx(i + 1, j)].max(lcs[idx(i, j + 1)])
            };
        }
    }

    let mut hunks = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut open: Option<(usize, usize)> = None;
    let close = |open: &mut Option<(usize, usize)>, i: usize, j: usize, hunks: &mut Vec<Hunk>| {
        if let Some((a_start, b_start)) = open.take() {
            hunks.push(Hunk {
                a_start: a_start + pre,
                a_end: i + pre,
                b_start: b_start + pre,
                b_end: j + pre,
            });
        }
    };
    while i < n || j < m {
        if i < n && j < m && a_mid[i] == b_mid[j] {
            close(&mut open, i, j, &mut hunks);
            i += 1;
            j += 1;
        } else {
            open.get_or_insert((i, j));
            if j < m && (i == n || lcs[idx(i, j + 1)] >= lcs[idx(i + 1, j)]) {
                j += 1;
            } else {
                i += 1;
            }
        }
    }
    close(&mut open, i, j, &mut hunks);
    Some(hunks)
}

/// A replacement the user made: `from` (what the transcript said) became `to`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Correction {
    pub from: String,
    pub to: String,
}

/// Why no corrections came out of an edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffRejection {
    /// The texts are the same.
    Unchanged,
    /// Too much changed for it to be word fixes (a rewrite or another text).
    Rewrite,
}

fn content_count(tokens: &[Token]) -> usize {
    tokens.iter().filter(|t| t.is_content()).count()
}

/// Strips spaces and punctuation from both ends of a token range.
fn trim_range(tokens: &[Token], mut start: usize, mut end: usize) -> (usize, usize) {
    while start < end && !tokens[start].is_content() {
        start += 1;
    }
    while end > start && !tokens[end - 1].is_content() {
        end -= 1;
    }
    (start, end)
}

fn join(tokens: &[Token]) -> String {
    let mut out = String::new();
    for t in tokens {
        t.push_to(&mut out);
    }
    out
}

/// Particles, pronouns and common verbs that sit next to a word rather than
/// inside it. Widening never crosses them.
const BOUNDARY_CHARS: &str = "的地得了在是和跟與与找去到給给把被讓让向從从對对我你他她它們们這这那就也都還还很要會会說说嗎吗呢吧啊喔個个及或但而又再才已並并於于為为以用來来上下裡里中請请幫帮叫問问";

fn widenable(tokens: &[Token], i: usize) -> bool {
    matches!(tokens.get(i), Some(Token::Cjk(c)) if !BOUNDARY_CHARS.contains(*c))
}

/// Grows a one- or two-character CJK replacement by one unchanged
/// neighbour, since without a dictionary a changed character is usually
/// part of a longer word or name: "台"→"臺" becomes "台北"→"臺北",
/// "王小"→"汪曉" becomes "王小明"→"汪曉明". A lone character looks left
/// first (names usually change in the given name), a pair right first.
fn widen_cjk(a: &[Token], b: &[Token], h: &mut Hunk) {
    let cjk_len = |tokens: &[Token], s: usize, e: usize| {
        tokens[s..e]
            .iter()
            .all(|t| matches!(t, Token::Cjk(_)))
            .then_some(e - s)
    };
    let Some(len) = cjk_len(a, h.a_start, h.a_end)
        .into_iter()
        .chain(cjk_len(b, h.b_start, h.b_end))
        .min()
    else {
        return;
    };
    if len == 0 || len > 2 {
        return;
    }
    // Neighbours outside a hunk are equal in both texts by construction.
    let left = h.a_start > 0 && h.b_start > 0 && widenable(a, h.a_start - 1);
    let right = h.a_end < a.len() && h.b_end < b.len() && widenable(a, h.a_end);
    let go_left = if len == 1 { left } else { left && !right };
    if go_left {
        h.a_start -= 1;
        h.b_start -= 1;
    } else if right {
        h.a_end += 1;
        h.b_end += 1;
    }
}

/// Joins hunks separated by a single space, so "cloud code" → "Claude Code"
/// stays one phrase instead of two words.
fn merge_space_separated(a: &[Token], hunks: Vec<Hunk>) -> Vec<Hunk> {
    let mut merged: Vec<Hunk> = Vec::with_capacity(hunks.len());
    for h in hunks {
        if let Some(prev) = merged.last_mut() {
            let gap = &a[prev.a_end..h.a_start];
            if gap.len() == 1 && gap[0] == Token::Space {
                prev.a_end = h.a_end;
                prev.b_end = h.b_end;
                continue;
            }
        }
        merged.push(h);
    }
    merged
}

fn has_punct(tokens: &[Token]) -> bool {
    tokens.iter().any(|t| matches!(t, Token::Punct(_)))
}

/// When text was typed (or deleted) right next to a replacement at either
/// end, the hunk swallows it: "小姐" → "曉潔，然後再補上報價單". Cut the
/// longer side back to the clause that lines up. Returns `false` when a
/// middle hunk can't be split that way.
fn trim_clause(a: &[Token], b: &[Token], h: &mut Hunk) -> bool {
    let a_punct = has_punct(&a[h.a_start..h.a_end]);
    let b_punct = has_punct(&b[h.b_start..h.b_end]);
    if a_punct == b_punct {
        return true;
    }
    // Shorten whichever side has the extra clause.
    let (tokens, start, end, at_end, at_start) = if b_punct {
        (
            b,
            &mut h.b_start,
            &mut h.b_end,
            h.a_end == a.len(),
            h.a_start == 0,
        )
    } else {
        (
            a,
            &mut h.a_start,
            &mut h.a_end,
            h.b_end == b.len(),
            h.b_start == 0,
        )
    };
    let is_punct = |t: &Token| matches!(t, Token::Punct(_));
    if at_end {
        if let Some(i) = tokens[*start..*end].iter().position(is_punct) {
            *end = *start + i;
        }
    } else if at_start {
        if let Some(i) = tokens[*start..*end].iter().rposition(is_punct) {
            *start += i + 1;
        }
    } else {
        return false;
    }
    true
}

/// Most corrections one edit can yield; more looks like a rewrite.
const MAX_CORRECTIONS: usize = 6;
/// Share of the original's words that may change before it counts as a
/// rewrite.
const MAX_CHANGED_SHARE: f64 = 0.5;

/// The replacements between `original` and `edited`.
///
/// Pure insertions and deletions are dropped, as are changes at the very ends
/// that only drop text (the user selected part of the transcript, or typed
/// more after it).
pub fn find_corrections(original: &str, edited: &str) -> Result<Vec<Correction>, DiffRejection> {
    let a = tokenize(original);
    let b = tokenize(edited);
    let hunks = merge_space_separated(&a, diff_hunks(&a, &b).ok_or(DiffRejection::Rewrite)?);
    if hunks.is_empty() {
        return Err(DiffRejection::Unchanged);
    }

    // Only the span of the original the edit lines up with counts toward the
    // rewrite check: a selection of one sentence of a paragraph is not a
    // rewrite of the rest.
    let edge_drop = |h: &Hunk| content_count(&b[h.b_start..h.b_end]) == 0;
    let first = hunks.first().filter(|h| h.a_start == 0 && edge_drop(h));
    let last = hunks.last().filter(|h| h.a_end == a.len() && edge_drop(h));
    let span_start = first.map_or(0, |h| h.a_end);
    let span_end = last.map_or(a.len(), |h| h.a_start).max(span_start);
    let span_words = content_count(&a[span_start..span_end]);

    let mut changed_words = 0;
    let mut corrections: Vec<Correction> = Vec::new();
    for mut h in hunks {
        let a_words = content_count(&a[h.a_start..h.a_end]);
        let b_words = content_count(&b[h.b_start..h.b_end]);
        if a_words == 0 || b_words == 0 {
            // Pure insertion/deletion (or punctuation only). Deletions inside
            // the span still count as change.
            if h.a_start >= span_start && h.a_end <= span_end {
                changed_words += a_words;
            }
            continue;
        }
        changed_words += a_words;
        if !trim_clause(&a, &b, &mut h) {
            continue;
        }
        widen_cjk(&a, &b, &mut h);
        let (as_, ae) = trim_range(&a, h.a_start, h.a_end);
        let (bs, be) = trim_range(&b, h.b_start, h.b_end);
        if as_ == ae || bs == be {
            continue;
        }
        let c = Correction {
            from: join(&a[as_..ae]),
            to: join(&b[bs..be]),
        };
        if c.from != c.to && !corrections.contains(&c) {
            corrections.push(c);
        }
    }

    if span_words == 0 {
        return Err(DiffRejection::Rewrite);
    }
    if changed_words as f64 / span_words as f64 > MAX_CHANGED_SHARE
        || corrections.len() > MAX_CORRECTIONS
    {
        return Err(DiffRejection::Rewrite);
    }
    Ok(corrections)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(original: &str, edited: &str) -> Vec<(String, String)> {
        find_corrections(original, edited)
            .unwrap()
            .into_iter()
            .map(|c| (c.from, c.to))
            .collect()
    }

    fn p(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    #[test]
    fn tokenizes_chinese_by_char_and_english_by_word() {
        let t = tokenize("用ChatGPT寫 e-mail,好");
        assert_eq!(
            t,
            vec![
                Token::Cjk('用'),
                Token::Word("ChatGPT".into()),
                Token::Cjk('寫'),
                Token::Space,
                Token::Word("e-mail".into()),
                Token::Punct(','),
                Token::Cjk('好'),
            ]
        );
    }

    #[test]
    fn finds_chinese_replacement() {
        assert_eq!(
            pairs("我明天要去找王小明開會", "我明天要去找汪曉明開會"),
            vec![p("王小明", "汪曉明")]
        );
    }

    #[test]
    fn widens_single_chinese_character() {
        assert_eq!(
            pairs("我們約在台北車站見面", "我們約在臺北車站見面"),
            vec![p("台北", "臺北")]
        );
    }

    #[test]
    fn finds_english_replacement_inside_chinese() {
        assert_eq!(
            pairs(
                "請幫我打開 cloud code 然後執行",
                "請幫我打開 Claude Code 然後執行"
            ),
            vec![p("cloud code", "Claude Code")]
        );
    }

    #[test]
    fn finds_english_word_replacement() {
        assert_eq!(
            pairs(
                "send it to the handy app today",
                "send it to the Handy app today"
            ),
            vec![p("handy", "Handy")]
        );
    }

    #[test]
    fn ignores_pure_insertions_and_deletions() {
        assert_eq!(
            find_corrections("今天天氣很好", "今天天氣真的很好"),
            Ok(vec![])
        );
        assert_eq!(
            find_corrections("今天天氣很好喔", "今天天氣很好"),
            Ok(vec![])
        );
    }

    #[test]
    fn ignores_punctuation_only_changes() {
        assert_eq!(
            find_corrections("好 我知道了", "好，我知道了。"),
            Ok(vec![])
        );
    }

    #[test]
    fn unchanged_is_reported() {
        assert_eq!(
            find_corrections("一樣的文字", "一樣的文字"),
            Err(DiffRejection::Unchanged)
        );
    }

    #[test]
    fn rejects_rewrites() {
        assert_eq!(
            find_corrections("今天下午三點開會討論預算", "明早改成線上會議就好"),
            Err(DiffRejection::Rewrite)
        );
    }

    #[test]
    fn selection_of_part_of_transcript_is_not_a_rewrite() {
        // The user selected only the second sentence, after fixing it.
        let original = "第一句話不用改。我要跟陳大文討論合約。最後一句也不用改。";
        assert_eq!(
            pairs(original, "我要跟陳大雯討論合約。"),
            vec![p("大文", "大雯")]
        );
    }

    #[test]
    fn extra_text_typed_after_paste_is_ignored() {
        assert_eq!(
            pairs("記得問一下黃小姐", "記得問一下黃曉潔，然後再補上報價單"),
            vec![p("黃小姐", "黃曉潔")]
        );
    }
}
