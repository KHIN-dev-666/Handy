//! Fork: learns words from the user's corrections of pasted transcripts.
//!
//! Two ways in:
//! - the `learn_correction` shortcut compares the selected (corrected) text
//!   with the last transcript and learns right away;
//! - auto mode (macOS) watches the field a transcript was pasted into, and
//!   when the user is done editing, compares what's there with what was
//!   pasted. A correction is suggested the first time and learned the
//!   second.
//!
//! Either way a correction must pass [`filter::check`]: short, sounding or
//! spelled like the original, and not an everyday word.

#[cfg(target_os = "macos")]
mod ax;
pub mod dictionary;
pub mod diff;
pub mod filter;

use crate::managers::history::HistoryManager;
use crate::overlay::{self, OverlayMessage, OverlayMessageKind};
use crate::settings::{self, AppSettings, LearnSource};
use dictionary::LearnOutcome;
use diff::{find_corrections, Correction};
use log::{debug, info, warn};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

/// The last text Handy pasted, the first choice for "the last transcript".
static LAST_PASTED: Mutex<Option<String>> = Mutex::new(None);
/// Serializes dictionary updates from the observer, shortcut and settings.
static DICTIONARY_LOCK: Mutex<()> = Mutex::new(());
/// Bumped on every paste; an observer stops once it is no longer current.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
static PASTE_GENERATION: AtomicU64 = AtomicU64::new(0);

pub const MIN_OBSERVE_SECS: u32 = 10;
pub const MAX_OBSERVE_SECS: u32 = 300;

fn now() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0)
}

/// The corrections between `original` and `edited` worth learning.
pub fn candidates(original: &str, edited: &str) -> Vec<Correction> {
    match find_corrections(original, edited) {
        Ok(corrections) => corrections
            .into_iter()
            .filter(|c| match filter::check(c) {
                Ok(()) => true,
                Err(why) => {
                    debug!("auto-learn: skipped correction ({why:?})");
                    false
                }
            })
            .collect(),
        Err(why) => {
            debug!("auto-learn: no corrections ({why:?})");
            Vec::new()
        }
    }
}

/// Writes settings and tells the settings window to reload them.
fn save(app: &AppHandle, settings: AppSettings) {
    settings::write_settings(app, settings);
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({ "setting": "learned_words" }),
    );
}

/// Applies the learned exact replacements. Called on every transcript
/// before fuzzy custom-word correction.
pub fn apply_replacements(text: &str, settings: &AppSettings) -> String {
    dictionary::apply_replacements(text, &settings.word_replacements)
}

/// The dictionary for a size-capped prompt, most relevant words first.
pub fn vocabulary_list(settings: &AppSettings, sep: &str, max_chars: usize) -> Option<String> {
    dictionary::vocabulary_list(settings, sep, max_chars)
}

/// Ends an older observation before another paste can edit its field.
pub fn begin_paste() -> u64 {
    PASTE_GENERATION.fetch_add(1, Ordering::SeqCst) + 1
}

#[cfg(target_os = "macos")]
pub use observe::{capture_target, watch_paste};

/// Remembers the text Handy pasted and updates usage for capped prompts.
pub fn on_pasted(app: &AppHandle, text: &str) {
    *LAST_PASTED.lock().unwrap_or_else(PoisonError::into_inner) = Some(text.to_string());
    let _guard = DICTIONARY_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut settings = settings::get_settings(app);
    if dictionary::record_usage(&mut settings, text, now()) {
        settings::write_settings(app, settings);
    }
}

/// The transcript the user most likely just corrected.
fn last_transcript(app: &AppHandle) -> Option<String> {
    if let Some(text) = LAST_PASTED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        return Some(text);
    }
    let history = app.try_state::<Arc<HistoryManager>>()?;
    let entry = history.get_latest_completed_entry().ok().flatten()?;
    entry
        .post_processed_text
        .filter(|t| !t.trim().is_empty())
        .or(Some(entry.transcription_text))
}

fn read_selection(app: &AppHandle) -> Option<String> {
    if crate::secure_input::is_enabled_now() {
        return None;
    }
    #[cfg(target_os = "macos")]
    if let Some(element) = ax::focused_element() {
        if element.is_secure() {
            return None;
        }
        if let Some(text) = element.selected_text().filter(|t| !t.trim().is_empty()) {
            return Some(text);
        }
    }
    crate::clipboard::copy_selection(app)
}

fn show(app: &AppHandle, kind: OverlayMessageKind, words: Vec<String>) {
    overlay::show_overlay_message(app, OverlayMessage { kind, words });
}

/// The `learn_correction` shortcut: learn from the selected, corrected text.
pub fn learn_from_selection(app: &AppHandle) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("learn-correction".into())
        .spawn(move || {
            // Let the user let go of the shortcut, so a fallback Cmd+C isn't
            // sent with their modifiers still down.
            std::thread::sleep(std::time::Duration::from_millis(150));
            let Some(selected) = read_selection(&app).filter(|t| !t.trim().is_empty()) else {
                show(&app, OverlayMessageKind::NoSelection, vec![]);
                return;
            };
            let Some(original) = last_transcript(&app) else {
                show(&app, OverlayMessageKind::NoTranscript, vec![]);
                return;
            };
            let found = candidates(&original, &selected);
            if found.is_empty() {
                show(&app, OverlayMessageKind::NothingFound, vec![]);
                return;
            }
            let _guard = DICTIONARY_LOCK
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let mut settings = settings::get_settings(&app);
            let (mut learned, mut known) = (Vec::new(), Vec::new());
            let now = now();
            for c in &found {
                match dictionary::learn(&mut settings, &c.from, &c.to, LearnSource::Shortcut, now) {
                    LearnOutcome::Learned(w) => learned.push(w),
                    LearnOutcome::AlreadyKnown(w) => known.push(w),
                    _ => {}
                }
            }
            save(&app, settings);
            info!(
                "auto-learn: shortcut learned {} new, {} known",
                learned.len(),
                known.len()
            );
            if learned.is_empty() {
                show(&app, OverlayMessageKind::AlreadyKnown, known);
            } else {
                show(&app, OverlayMessageKind::Learned, learned);
            }
        });
    if let Err(e) = spawned {
        warn!("learn-correction: could not start: {e}");
    }
}

/// Auto mode, once the user has finished editing a pasted transcript.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn finish_observation(app: &AppHandle, pasted: &str, edited: &str) {
    let found = candidates(pasted, edited);
    if found.is_empty() {
        return;
    }
    let _guard = DICTIONARY_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut settings = settings::get_settings(app);
    if !settings.auto_learn_enabled {
        return;
    }
    let now = now();
    let mut learned = Vec::new();
    for c in &found {
        let outcome = dictionary::record_sighting(&mut settings, &c.from, &c.to, now);

        if let LearnOutcome::Learned(w) = outcome {
            learned.push(w);
        }
    }
    save(app, settings);
    if !learned.is_empty() {
        info!("auto-learn: learned {} word(s)", learned.len());
        show(app, OverlayMessageKind::Learned, learned);
    }
}

/// The edited region between the text that was before and after the paste,
/// or `None` if that surrounding text changed.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn edited_region<'a>(value: &'a [u16], prefix: &[u16], suffix: &[u16]) -> Option<&'a [u16]> {
    let rest = value.strip_prefix(prefix)?;
    rest.strip_suffix(suffix)
}

#[cfg(target_os = "macos")]
mod observe {
    use super::{ax, edited_region, finish_observation, PASTE_GENERATION};
    use handy_keys::{Key, KeyboardListener, Modifiers};
    use log::warn;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    use tauri::AppHandle;

    const POLL: Duration = Duration::from_millis(200);
    const LOCATE_TRIES: usize = 8;
    const MAX_FIELD_UNITS: usize = 50_000;

    pub struct Target {
        field: ax::Element,
        prefix: Vec<u16>,
        suffix: Vec<u16>,
        selected: Vec<u16>,
    }

    /// Snapshots the selection (UTF-16) and its surroundings before paste.
    pub fn capture_target() -> Option<Target> {
        if crate::secure_input::is_enabled_now() {
            return None;
        }
        let field = ax::focused_element()?;
        if !field.is_editable() || field.is_secure() {
            return None;
        }
        let (start, len) = field.selected_range()?;
        let end = start.checked_add(len)?;
        let value: Vec<u16> = field.value()?.encode_utf16().collect();
        if value.len() > MAX_FIELD_UNITS || end > value.len() {
            return None;
        }
        Some(Target {
            field,
            prefix: value[..start].to_vec(),
            suffix: value[end..].to_vec(),
            selected: value[start..end].to_vec(),
        })
    }

    pub fn watch_paste(
        app: &AppHandle,
        target: Target,
        text: &str,
        trailing_space: bool,
        generation: u64,
        secs: u32,
    ) {
        let secs = secs.clamp(super::MIN_OBSERVE_SECS, super::MAX_OBSERVE_SECS);
        let app = app.clone();
        let mut pasted: Vec<u16> = text.encode_utf16().collect();
        if trailing_space {
            pasted.push(u16::from(b' '));
        }
        let spawned = std::thread::Builder::new()
            .name("auto-learn".into())
            .spawn(move || run(app, target, pasted, generation, secs));
        if let Err(e) = spawned {
            warn!("auto-learn: could not start observer: {e}");
        }
    }

    fn has_focus(field: &ax::Element) -> bool {
        ax::focused_element().is_some_and(|focused| focused.same_as(field))
    }

    fn read_value(field: &ax::Element) -> Option<Vec<u16>> {
        let value: Vec<u16> = field.value()?.encode_utf16().collect();
        (value.len() <= MAX_FIELD_UNITS).then_some(value)
    }

    fn run(app: AppHandle, target: Target, original: Vec<u16>, generation: u64, secs: u32) {
        if original == target.selected {
            return;
        }
        let current = || PASTE_GENERATION.load(Ordering::SeqCst) == generation;
        let region = |value: &[u16]| {
            edited_region(value, &target.prefix, &target.suffix).map(<[u16]>::to_vec)
        };
        let mut confirmed = false;
        for _ in 0..LOCATE_TRIES {
            if !current() || crate::secure_input::is_enabled_now() || !has_focus(&target.field) {
                return;
            }
            if let Some(value) = read_value(&target.field) {
                if region(&value).as_deref() == Some(original.as_slice()) {
                    confirmed = true;
                    break;
                }
            }
            std::thread::sleep(POLL);
        }
        if !confirmed {
            return;
        }

        // This pass-through listener is scoped to the observation. Discard
        // every event except an unmodified Enter or keypad Enter.
        let keys = KeyboardListener::new().ok();
        let mut last = original.clone();
        let deadline = Instant::now() + Duration::from_secs(u64::from(secs));
        loop {
            std::thread::sleep(POLL);
            if crate::secure_input::is_enabled_now() {
                return;
            }
            if !current() || !has_focus(&target.field) {
                break;
            }
            let Some(value) = read_value(&target.field) else {
                return;
            };
            let entered = keys.as_ref().is_some_and(|keys| {
                std::iter::from_fn(|| keys.try_recv()).any(|e| {
                    e.is_key_down
                        && e.modifiers == Modifiers::empty()
                        && matches!(e.key, Some(Key::Return | Key::KeypadEnter))
                })
            });
            if value.is_empty() && entered {
                // The app already submitted and cleared the field.
                break;
            }
            let Some(edited) = region(&value) else {
                // Changes outside the pasted range make its boundaries unreliable.
                return;
            };
            last = edited;
            if entered || Instant::now() >= deadline {
                break;
            }
        }

        if last != original {
            if let (Ok(pasted), Ok(edited)) =
                (String::from_utf16(&original), String::from_utf16(&last))
            {
                finish_observation(&app, pasted.trim_end(), edited.trim_end());
            }
        }
    }
}

// ------------------------------------------------------------------ commands

#[tauri::command]
#[specta::specta]
pub fn change_auto_learn_enabled_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    let _guard = DICTIONARY_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut settings = settings::get_settings(&app);
    settings.auto_learn_enabled = enabled;
    settings::write_settings(&app, settings);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_auto_learn_observe_secs_setting(app: AppHandle, secs: u32) -> Result<(), String> {
    let _guard = DICTIONARY_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut settings = settings::get_settings(&app);
    settings.auto_learn_observe_secs = secs.clamp(MIN_OBSERVE_SECS, MAX_OBSERVE_SECS);
    settings::write_settings(&app, settings);
    Ok(())
}

/// Adds a pending suggestion to the dictionary.
#[tauri::command]
#[specta::specta]
pub fn accept_pending_correction(app: AppHandle, from: String, to: String) -> Result<(), String> {
    let _guard = DICTIONARY_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut settings = settings::get_settings(&app);
    if settings
        .pending_corrections
        .iter()
        .any(|pending| pending.from == from && pending.to == to)
    {
        dictionary::learn(&mut settings, &from, &to, LearnSource::Manual, now());
        save(&app, settings);
    }
    Ok(())
}

/// Dismisses a pending suggestion; it won't be suggested again.
#[tauri::command]
#[specta::specta]
pub fn ignore_pending_correction(app: AppHandle, from: String, to: String) -> Result<(), String> {
    let _guard = DICTIONARY_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut settings = settings::get_settings(&app);
    dictionary::ignore(&mut settings, &from, &to);
    save(&app, settings);
    Ok(())
}

/// Removes a learned word from the dictionary.
#[tauri::command]
#[specta::specta]
pub fn forget_learned_word(app: AppHandle, word: String) -> Result<(), String> {
    let _guard = DICTIONARY_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut settings = settings::get_settings(&app);
    dictionary::forget(&mut settings, &word);
    save(&app, settings);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn end_to_end_candidates() {
        let found = candidates(
            "明天跟王小明約在台北，順便用 cloud code 寫報告",
            "明天跟汪曉明約在台北，順便用 Claude Code 寫報告",
        );
        let pairs: Vec<(&str, &str)> = found
            .iter()
            .map(|c| (c.from.as_str(), c.to.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![("王小明", "汪曉明"), ("cloud code", "Claude Code")]
        );
    }

    #[test]
    fn rewrite_yields_nothing() {
        assert!(candidates("我等一下再打給你", "好的，晚點聯絡").is_empty());
    }

    #[test]
    fn edited_region_needs_surroundings_intact() {
        let v = u("Hi 汪曉明 bye");
        assert_eq!(
            edited_region(&v, &u("Hi "), &u(" bye")),
            Some(&u("汪曉明")[..])
        );
        assert_eq!(edited_region(&v, &u("Hello "), &u(" bye")), None);
        assert_eq!(edited_region(&u(""), &u("Hi "), &u("")), None);
    }
}
