//! Deterministic meaning-preservation validator (master prompt §2.5).
//!
//! Aligns raw and cleaned word sequences (Myers diff) and classifies every
//! edit. Allowed: removing listed fillers and function-word stutters, and
//! sound-alike substitutions (probable recognition fixes). Everything else -
//! inserted words, deleted content, unrelated substitutions - is disallowed.
//! Protected tokens (numbers, emails, URLs, handles, code, vocabulary) must
//! survive verbatim.

use similar::{capture_diff_slices, Algorithm, DiffOp};
use sotto_api::{CleanupMode, ValidationReport};

use crate::rules::FILLERS;

fn normalize(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !(c.is_alphanumeric() || matches!(c, '@' | '#' | '$' | '%' | '&' | '+' | '/' | '_')))
                .to_lowercase()
                .replace('’', "'")
        })
        .filter(|w| !w.is_empty())
        .collect()
}

fn is_protected_token(word: &str) -> bool {
    word.chars().any(|c| c.is_ascii_digit())
        || word.contains('@')
        || word.contains("://")
        || word.starts_with("www.")
        || word.contains('_')
        || word.contains("::")
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn soundex(word: &str) -> Option<String> {
    let mut chars = word.chars().filter(|c| c.is_ascii_alphabetic()).map(|c| c.to_ascii_lowercase());
    let first = chars.next()?;
    let code = |c: char| match c {
        'b' | 'f' | 'p' | 'v' => Some('1'),
        'c' | 'g' | 'j' | 'k' | 'q' | 's' | 'x' | 'z' => Some('2'),
        'd' | 't' => Some('3'),
        'l' => Some('4'),
        'm' | 'n' => Some('5'),
        'r' => Some('6'),
        _ => None,
    };
    let mut out = String::from(first.to_ascii_uppercase());
    let mut last = code(first);
    for c in chars {
        let d = code(c);
        if d.is_some() && d != last {
            out.push(d.unwrap());
        }
        if c != 'h' && c != 'w' {
            last = d;
        }
        if out.len() == 4 {
            break;
        }
    }
    while out.len() < 4 {
        out.push('0');
    }
    Some(out)
}

/// Probable speech-recognition fix (homophone / near-spelling), not a rewording.
fn sound_alike(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if is_protected_token(a) || is_protected_token(b) {
        return false;
    }
    let short = a.chars().count().min(b.chars().count());
    (short >= 3 && levenshtein(a, b) <= 2) || (short >= 2 && soundex(a).is_some() && soundex(a) == soundex(b))
}

pub fn validate(raw: &str, cleaned: &str, mode: CleanupMode, protected_terms: &[String]) -> ValidationReport {
    let raw_words = normalize(raw);
    let clean_words = normalize(cleaned);
    let edits_allowed = mode != CleanupMode::Verbatim;

    let mut disallowed = 0u32;
    let mut removed_fillers = 0u32;
    let mut inserted = Vec::new();

    let deletion_ok = |idx: usize| -> bool {
        let w = &raw_words[idx];
        if !edits_allowed {
            return false;
        }
        if FILLERS.contains(&w.as_str()) {
            return true;
        }
        // stutter: identical to a neighbouring raw word
        (idx > 0 && raw_words[idx - 1] == *w) || raw_words.get(idx + 1) == Some(w)
    };

    for op in capture_diff_slices(Algorithm::Myers, &raw_words, &clean_words) {
        match op {
            DiffOp::Equal { .. } => {}
            DiffOp::Delete { old_index, old_len, .. } => {
                for i in old_index..old_index + old_len {
                    if deletion_ok(i) {
                        removed_fillers += u32::from(FILLERS.contains(&raw_words[i].as_str()));
                    } else {
                        disallowed += 1;
                    }
                }
            }
            DiffOp::Insert { new_index, new_len, .. } => {
                for w in &clean_words[new_index..new_index + new_len] {
                    disallowed += 1;
                    inserted.push(w.clone());
                }
            }
            DiffOp::Replace { old_index, old_len, new_index, new_len } => {
                let pairs = old_len.min(new_len);
                for k in 0..pairs {
                    let (a, b) = (&raw_words[old_index + k], &clean_words[new_index + k]);
                    if !(edits_allowed && sound_alike(a, b)) {
                        disallowed += 1;
                    }
                }
                for i in old_index + pairs..old_index + old_len {
                    if deletion_ok(i) {
                        removed_fillers += u32::from(FILLERS.contains(&raw_words[i].as_str()));
                    } else {
                        disallowed += 1;
                    }
                }
                for w in &clean_words[new_index + pairs..new_index + new_len] {
                    disallowed += 1;
                    inserted.push(w.clone());
                }
            }
        }
    }

    let mut missing = Vec::new();
    for token in raw.split_whitespace() {
        let core = token.trim_end_matches(['.', ',', '!', '?', ';', ':', ')', '"', '\'']);
        let core = core.trim_start_matches(['(', '"', '\'']);
        if is_protected_token(core) && !cleaned.contains(core) && !missing.iter().any(|m| m == core) {
            missing.push(core.to_string());
        }
    }
    for term in protected_terms {
        if !term.is_empty() && raw.contains(term.as_str()) && !cleaned.contains(term.as_str()) {
            missing.push(term.clone());
        }
    }

    let raw_count = raw_words.len() as u32;
    let expected = raw_count.saturating_sub(removed_fillers).max(1) as f64;
    let length_ratio = clean_words.len() as f64 / expected;
    let disallowed_ratio = if raw_count == 0 { f64::from(disallowed.min(1)) } else { disallowed as f64 / raw_count as f64 };
    let threshold = match mode {
        CleanupMode::Verbatim => 0.0,
        CleanupMode::Clean => 0.03,
        CleanupMode::Polished => 0.08,
    };

    let mut reasons = Vec::new();
    if !inserted.is_empty() {
        reasons.push(format!("inserted words: {}", inserted.join(", ")));
    }
    if disallowed_ratio > threshold {
        reasons.push(format!("{disallowed} disallowed edits ({:.1}% > {:.0}%)", disallowed_ratio * 100.0, threshold * 100.0));
    }
    if !missing.is_empty() {
        reasons.push(format!("protected tokens missing: {}", missing.join(", ")));
    }
    if raw_count >= 5 && !(0.7..=1.05).contains(&length_ratio) {
        reasons.push(format!("length ratio {length_ratio:.2} outside 0.70–1.05"));
    }

    let passed = reasons.is_empty();
    ValidationReport {
        passed,
        mode,
        raw_words: raw_count,
        cleaned_words: clean_words.len() as u32,
        removed_fillers,
        disallowed_ops: disallowed,
        disallowed_ratio,
        inserted_content_words: inserted,
        missing_protected: missing,
        length_ratio,
        decision: if passed { "accepted".into() } else { format!("rejected: {}", reasons.join("; ")) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(raw: &str, cleaned: &str, mode: CleanupMode) -> ValidationReport {
        validate(raw, cleaned, mode, &[])
    }

    #[test]
    fn accepts_form_only_changes() {
        let r = check("um so i think we should uh ship it", "So I think we should ship it.", CleanupMode::Clean);
        assert!(r.passed, "{r:?}");
        assert_eq!(r.removed_fillers, 2);
    }

    #[test]
    fn rejects_inserted_content() {
        let r = check("ship it on friday", "Definitely ship it on Friday.", CleanupMode::Polished);
        assert!(!r.passed);
        assert_eq!(r.inserted_content_words, vec!["definitely"]);
    }

    #[test]
    fn rejects_synonym_swaps_and_tone_changes() {
        let raw = "this plan is kind of crappy and we need to fix it before the launch next week";
        let r = check(raw, "This plan is somewhat poor and we need to fix it before the launch next week.", CleanupMode::Polished);
        assert!(!r.passed, "{r:?}");
    }

    #[test]
    fn rejects_dropped_content() {
        let r = check("we should not ship it today", "We should ship it today.", CleanupMode::Polished);
        assert!(!r.passed);
    }

    #[test]
    fn rejects_answering_the_question() {
        let r = check("what time is the meeting", "What time is the meeting? It is at 3 PM.", CleanupMode::Polished);
        assert!(!r.passed);
    }

    #[test]
    fn allows_sound_alike_recognition_fixes_outside_verbatim() {
        let raw = "their going to the store later today with all of the kids";
        let fixed = "They're going to the store later today with all of the kids.";
        assert!(check(raw, fixed, CleanupMode::Clean).passed);
        assert!(!check(raw, fixed, CleanupMode::Verbatim).passed);
    }

    #[test]
    fn protected_tokens_must_survive() {
        let r = check("call 555-0100 at 3pm", "Call 555-0199 at 3pm.", CleanupMode::Polished);
        assert!(!r.passed);
        assert_eq!(r.missing_protected, vec!["555-0100"]);
        let r = validate("ask Kowalczyk", "Ask Kowalski.", CleanupMode::Polished, &["Kowalczyk".into()]);
        assert!(r.missing_protected.contains(&"Kowalczyk".to_string()));
    }

    #[test]
    fn verbatim_rejects_filler_removal() {
        assert!(!check("um yes", "Yes.", CleanupMode::Verbatim).passed);
    }

    #[test]
    fn soundex_basics() {
        assert_eq!(soundex("Robert").as_deref(), Some("R163"));
        assert_eq!(soundex("Rupert").as_deref(), Some("R163"));
        assert_eq!(soundex("Tymczak").as_deref(), Some("T522"));
    }
}
