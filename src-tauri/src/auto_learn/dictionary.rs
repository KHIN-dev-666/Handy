//! How learned corrections change the settings: `custom_words`, the exact
//! replacement table, the pending list, and usage stats. Pure functions on
//! [`AppSettings`] so they can be tested without an app.

use super::diff::is_cjk;
use super::filter::safe_to_replace_exactly;
use crate::settings::{
    AppSettings, LearnSource, LearnedWord, PendingCorrection, WordReplacement, WordUsage,
};

/// Sightings needed before auto mode learns a correction on its own.
pub const AUTO_LEARN_THRESHOLD: u32 = 2;
/// Pending suggestions kept; the oldest go first.
const MAX_PENDING: usize = 50;

fn same_word(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// What happened to one correction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LearnOutcome {
    /// `to` was added to the dictionary.
    Learned(String),
    /// `to` was already in the dictionary (a replacement may have been added).
    AlreadyKnown(String),
    /// Auto mode: seen `n` times, waiting for more or the user.
    Pending(u32),
    /// The user dismissed this pair before.
    Ignored,
}

/// Adds `to` (and `from → to`) to the dictionary.
pub fn learn(
    settings: &mut AppSettings,
    from: &str,
    to: &str,
    source: LearnSource,
    now: u32,
) -> LearnOutcome {
    let to = to.trim();
    let from = from.trim();
    settings
        .pending_corrections
        .retain(|p| !(p.from == from && p.to == to));

    if !from.is_empty() && from != to && safe_to_replace_exactly(from) {
        match settings
            .word_replacements
            .iter_mut()
            .find(|r| r.from == from)
        {
            Some(existing) => existing.to = to.to_string(),
            None => settings.word_replacements.push(WordReplacement {
                from: from.to_string(),
                to: to.to_string(),
            }),
        }
    }

    let usage = settings
        .custom_word_usage
        .entry(to.to_string())
        .or_default();
    usage.uses += 1;
    usage.last_used_at = now;

    if let Some(learned) = settings.learned_words.iter_mut().find(|w| w.word == to) {
        if !from.is_empty() && !learned.from.iter().any(|f| f == from) {
            learned.from.push(from.to_string());
        }
    }

    if settings.custom_words.iter().any(|w| same_word(w, to)) {
        return LearnOutcome::AlreadyKnown(to.to_string());
    }
    settings.custom_words.push(to.to_string());
    settings.learned_words.push(LearnedWord {
        word: to.to_string(),
        from: if from.is_empty() {
            vec![]
        } else {
            vec![from.to_string()]
        },
        source,
        added_at: now,
    });
    LearnOutcome::Learned(to.to_string())
}

/// Auto mode: counts a sighting, learning once it has been seen
/// [`AUTO_LEARN_THRESHOLD`] times.
pub fn record_sighting(settings: &mut AppSettings, from: &str, to: &str, now: u32) -> LearnOutcome {
    let (from, to) = (from.trim(), to.trim());
    if settings
        .ignored_corrections
        .iter()
        .any(|r| r.from == from && r.to == to)
    {
        return LearnOutcome::Ignored;
    }
    if settings
        .word_replacements
        .iter()
        .any(|replacement| replacement.from == from && replacement.to == to)
    {
        return LearnOutcome::AlreadyKnown(to.to_string());
    }
    let count = match settings
        .pending_corrections
        .iter_mut()
        .find(|p| p.from == from && p.to == to)
    {
        Some(p) => {
            p.count += 1;
            p.last_seen_at = now;
            p.count
        }
        None => {
            settings.pending_corrections.push(PendingCorrection {
                from: from.to_string(),
                to: to.to_string(),
                count: 1,
                last_seen_at: now,
            });
            1
        }
    };
    if count >= AUTO_LEARN_THRESHOLD {
        return learn(settings, from, to, LearnSource::Auto, now);
    }
    if settings.pending_corrections.len() > MAX_PENDING {
        settings
            .pending_corrections
            .sort_by_key(|p| std::cmp::Reverse(p.last_seen_at));
        settings.pending_corrections.truncate(MAX_PENDING);
    }
    LearnOutcome::Pending(count)
}

/// Dismisses a pending suggestion for good.
pub fn ignore(settings: &mut AppSettings, from: &str, to: &str) {
    settings
        .pending_corrections
        .retain(|p| !(p.from == from && p.to == to));
    if !settings
        .ignored_corrections
        .iter()
        .any(|r| r.from == from && r.to == to)
    {
        settings.ignored_corrections.push(WordReplacement {
            from: from.to_string(),
            to: to.to_string(),
        });
    }
}

/// Forgets a learned word: out of the dictionary, the replacement table and
/// the stats.
pub fn forget(settings: &mut AppSettings, word: &str) {
    settings.learned_words.retain(|w| w.word != word);
    settings.custom_words.retain(|w| w != word);
    settings.word_replacements.retain(|r| r.to != word);
    settings.custom_word_usage.remove(word);
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() && !is_cjk(c)
}

/// Applies the exact replacements. A replacement whose ends are Latin
/// letters only matches whole words, so "teh" never rewrites "tehran".
pub fn apply_replacements(text: &str, replacements: &[WordReplacement]) -> String {
    if replacements.is_empty() {
        return text.to_string();
    }
    let mut ordered: Vec<&WordReplacement> = replacements
        .iter()
        .filter(|r| !r.from.is_empty() && r.from != r.to)
        .collect();
    // Longest first, so "cloud code" wins over "cloud".
    ordered.sort_by_key(|r| std::cmp::Reverse(r.from.chars().count()));

    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    'outer: while !rest.is_empty() {
        for r in &ordered {
            if let Some(after) = rest.strip_prefix(r.from.as_str()) {
                let before_ok = !r.from.starts_with(is_word_char)
                    || !out.chars().last().is_some_and(is_word_char);
                let after_ok = !r.from.ends_with(is_word_char)
                    || !after.chars().next().is_some_and(is_word_char);
                if before_ok && after_ok {
                    out.push_str(&r.to);
                    rest = after;
                    continue 'outer;
                }
            }
        }
        let c = rest.chars().next().expect("non-empty");
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Counts each custom word that appears in a finished transcript. Returns
/// whether anything changed.
pub fn record_usage(settings: &mut AppSettings, text: &str, now: u32) -> bool {
    let lower = text.to_lowercase();
    let mut changed = false;
    for word in &settings.custom_words {
        let w = word.trim();
        if !w.is_empty() && lower.contains(&w.to_lowercase()) {
            let usage = settings.custom_word_usage.entry(w.to_string()).or_default();
            usage.uses = usage.uses.saturating_add(1);
            usage.last_used_at = now;
            changed = true;
        }
    }
    // Drop stats for words no longer in the dictionary.
    let before = settings.custom_word_usage.len();
    let words = &settings.custom_words;
    settings
        .custom_word_usage
        .retain(|w, _| words.iter().any(|cw| cw.trim() == w));
    changed || before != settings.custom_word_usage.len()
}

/// The custom words, most recently and most often used first. Words never
/// seen keep their order at the end.
pub fn ranked_words(settings: &AppSettings) -> Vec<String> {
    let mut words: Vec<(usize, &String, WordUsage)> = settings
        .custom_words
        .iter()
        .enumerate()
        .filter(|(_, w)| !w.trim().is_empty())
        .map(|(i, w)| {
            let usage = settings
                .custom_word_usage
                .get(w.trim())
                .copied()
                .unwrap_or_default();
            (i, w, usage)
        })
        .collect();
    words.sort_by(|a, b| {
        b.2.last_used_at
            .cmp(&a.2.last_used_at)
            .then(b.2.uses.cmp(&a.2.uses))
            .then(a.0.cmp(&b.0))
    });
    words
        .into_iter()
        .map(|(_, w, _)| w.trim().to_string())
        .collect()
}

/// Joins ranked words with `sep` up to `max_chars`, skipping any that would
/// overflow so shorter ones further down can still fit.
pub fn vocabulary_list(settings: &AppSettings, sep: &str, max_chars: usize) -> Option<String> {
    let mut out = String::new();
    let mut len = 0;
    let sep_len = sep.chars().count();
    for word in ranked_words(settings) {
        let n = word.chars().count();
        let extra = if out.is_empty() { n } else { n + sep_len };
        if len + extra > max_chars {
            continue;
        }
        if !out.is_empty() {
            out.push_str(sep);
        }
        out.push_str(&word);
        len += extra;
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::get_default_settings;

    fn rep(from: &str, to: &str) -> WordReplacement {
        WordReplacement {
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn learn_adds_word_and_replacement_once() {
        let mut s = get_default_settings();
        assert_eq!(
            learn(&mut s, "克勞德", "Claude", LearnSource::Shortcut, 10),
            LearnOutcome::Learned("Claude".into())
        );
        assert_eq!(
            learn(&mut s, "cloud", "Claude", LearnSource::Shortcut, 11),
            LearnOutcome::AlreadyKnown("Claude".into())
        );
        assert_eq!(s.custom_words, vec!["Claude".to_string()]);
        assert_eq!(s.learned_words.len(), 1);
        assert_eq!(s.learned_words[0].from, vec!["克勞德", "cloud"]);
        assert_eq!(
            s.word_replacements,
            vec![rep("克勞德", "Claude"), rep("cloud", "Claude")]
        );
    }

    #[test]
    fn dedupes_against_existing_custom_words_case_insensitively() {
        let mut s = get_default_settings();
        s.custom_words = vec!["handy".into()];
        assert_eq!(
            learn(&mut s, "handi", "Handy", LearnSource::Shortcut, 1),
            LearnOutcome::AlreadyKnown("Handy".into())
        );
        assert_eq!(s.custom_words.len(), 1);
    }

    #[test]
    fn common_from_gets_no_exact_replacement() {
        let mut s = get_default_settings();
        learn(&mut s, "line", "LINE", LearnSource::Shortcut, 1);
        assert!(s.word_replacements.is_empty());
        assert_eq!(s.custom_words, vec!["LINE".to_string()]);
    }

    #[test]
    fn auto_mode_waits_for_second_sighting() {
        let mut s = get_default_settings();
        assert_eq!(
            record_sighting(&mut s, "王小明", "汪曉明", 1),
            LearnOutcome::Pending(1)
        );
        assert!(s.custom_words.is_empty());
        assert_eq!(s.pending_corrections.len(), 1);
        assert_eq!(
            record_sighting(&mut s, "王小明", "汪曉明", 2),
            LearnOutcome::Learned("汪曉明".into())
        );
        assert!(s.pending_corrections.is_empty());
        assert_eq!(s.learned_words[0].source, LearnSource::Auto);
    }

    #[test]
    fn auto_mode_requires_two_sightings_for_a_new_mapping_to_a_known_word() {
        let mut s = get_default_settings();
        s.custom_words.push("Claude".into());
        assert_eq!(
            record_sighting(&mut s, "克勞德", "Claude", 1),
            LearnOutcome::Pending(1)
        );
        assert!(s.word_replacements.is_empty());
        assert_eq!(
            record_sighting(&mut s, "克勞德", "Claude", 2),
            LearnOutcome::AlreadyKnown("Claude".into())
        );
        assert_eq!(s.word_replacements, vec![rep("克勞德", "Claude")]);
    }

    #[test]
    fn ignored_pairs_are_not_suggested_again() {
        let mut s = get_default_settings();
        record_sighting(&mut s, "王小明", "汪曉明", 1);
        ignore(&mut s, "王小明", "汪曉明");
        assert!(s.pending_corrections.is_empty());
        assert_eq!(
            record_sighting(&mut s, "王小明", "汪曉明", 2),
            LearnOutcome::Ignored
        );
        assert!(s.custom_words.is_empty());
    }

    #[test]
    fn forget_removes_everything() {
        let mut s = get_default_settings();
        s.custom_words = vec!["Handy".into()];
        learn(&mut s, "克勞德", "Claude", LearnSource::Shortcut, 1);
        forget(&mut s, "Claude");
        assert_eq!(s.custom_words, vec!["Handy".to_string()]);
        assert!(s.learned_words.is_empty());
        assert!(s.word_replacements.is_empty());
        assert!(!s.custom_word_usage.contains_key("Claude"));
    }

    #[test]
    fn replacements_are_exact_and_whole_word_for_latin() {
        let reps = vec![
            rep("teh", "the"),
            rep("克勞德", "Claude"),
            rep("cloud code", "Claude Code"),
        ];
        assert_eq!(
            apply_replacements("用克勞德跟 cloud code 寫 teh tehran", &reps),
            "用Claude跟 Claude Code 寫 the tehran"
        );
    }

    #[test]
    fn ranks_recent_and_frequent_words_first() {
        let mut s = get_default_settings();
        s.custom_words = vec![
            "Alpha".into(),
            "Beta".into(),
            "Gamma".into(),
            "Delta".into(),
        ];
        s.custom_word_usage.insert(
            "Gamma".into(),
            WordUsage {
                uses: 1,
                last_used_at: 100,
            },
        );
        s.custom_word_usage.insert(
            "Beta".into(),
            WordUsage {
                uses: 5,
                last_used_at: 50,
            },
        );
        assert_eq!(ranked_words(&s), vec!["Gamma", "Beta", "Alpha", "Delta"]);
    }

    #[test]
    fn vocabulary_list_respects_cap_and_keeps_ranking() {
        let mut s = get_default_settings();
        s.custom_words = vec!["Old".into(), "VeryLongWordHere".into(), "New".into()];
        s.custom_word_usage.insert(
            "New".into(),
            WordUsage {
                uses: 1,
                last_used_at: 9,
            },
        );
        assert_eq!(vocabulary_list(&s, "、", 8).as_deref(), Some("New、Old"));
        s.custom_words.clear();
        assert_eq!(vocabulary_list(&s, "、", 8), None);
    }

    #[test]
    fn usage_is_recorded_for_words_in_transcript() {
        let mut s = get_default_settings();
        s.custom_words = vec!["Claude".into(), "Kufu".into()];
        assert!(record_usage(&mut s, "我用 claude 寫的", 7));
        assert_eq!(s.custom_word_usage["Claude"].uses, 1);
        assert!(!s.custom_word_usage.contains_key("Kufu"));
    }
}
