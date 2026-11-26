//! Deterministic cleanup rules. They only ever change form: punctuation,
//! capitalization, spacing, and (Clean/Polished) unambiguous filler sounds
//! and function-word stutters. Words that can carry tone or emphasis
//! ("like", "ah", "very very", "no no no") are never touched here.

use sotto_api::CleanupMode;

/// Filler sounds that never carry meaning.
pub const FILLERS: &[&str] = &["um", "umm", "uh", "uhh", "uhm", "erm", "er"];

/// Function words whose immediate repetition is a stutter, not emphasis.
const STUTTER_WORDS: &[&str] = &[
    "i", "a", "an", "the", "to", "and", "of", "in", "on", "at", "it", "we", "you", "he", "she",
    "they", "my", "our", "your", "for", "with", "but", "so", "if",
];

#[derive(Debug, Clone)]
struct Token {
    lead: String,
    core: String,
    trail: String,
}

impl Token {
    fn parse(raw: &str) -> Token {
        let chars: Vec<char> = raw.chars().collect();
        let is_core = |c: &char| c.is_alphanumeric() || matches!(c, '@' | '#' | '$' | '%' | '&' | '+' | '/' | '_' | '~' | '*');
        let start = chars.iter().position(is_core).unwrap_or(chars.len());
        let end = chars.iter().rposition(is_core).map(|p| p + 1).unwrap_or(start);
        Token {
            lead: chars[..start].iter().collect(),
            core: chars[start..end.max(start)].iter().collect(),
            trail: chars[end.max(start)..].iter().collect(),
        }
    }

    fn lower(&self) -> String {
        self.core.to_lowercase()
    }

    fn render(&self) -> String {
        format!("{}{}{}", self.lead, self.core, self.trail)
    }
}

fn is_filler(word: &str) -> bool {
    FILLERS.contains(&word)
}

fn ends_sentence(trail: &str) -> bool {
    trail.contains(['.', '?', '!'])
}

/// Apply the rule pass for `mode`.
pub fn apply_rules(raw: &str, mode: CleanupMode) -> String {
    let mut tokens: Vec<Token> = raw.split_whitespace().map(Token::parse).collect();

    // Attach punctuation-only tokens (" ," " .") to the previous word.
    let mut merged: Vec<Token> = Vec::with_capacity(tokens.len());
    for t in tokens.drain(..) {
        if t.core.is_empty() {
            if let Some(prev) = merged.last_mut() {
                prev.trail.push_str(&t.lead);
                prev.trail.push_str(&t.trail);
            }
            continue;
        }
        merged.push(t);
    }
    let mut tokens = merged;

    if mode != CleanupMode::Verbatim {
        tokens = remove_fillers(tokens);
        tokens = remove_stutters(tokens);
    }

    for t in &mut tokens {
        t.trail = collapse_punct(&t.trail);
        // A dangling hyphen/dash left by a stutter ("I- I") is not content.
        if t.trail == "-" || t.trail == "—" {
            t.trail.clear();
        }
        match t.lower().as_str() {
            "i" | "i'm" | "i've" | "i'll" | "i'd" | "i’m" | "i’ve" | "i’ll" | "i’d" => {
                let mut c = t.core.chars();
                if let Some(first) = c.next() {
                    t.core = first.to_uppercase().chain(c).collect();
                }
            }
            _ => {}
        }
    }

    // Leading punctuation at the very start (", so") is an artifact.
    if let Some(first) = tokens.first_mut() {
        first.lead = first.lead.trim_start_matches([',', ';', ':', '.']).to_string();
    }

    // Sentence-initial capitalization.
    let mut capitalize_next = true;
    for t in &mut tokens {
        if capitalize_next {
            let mut c = t.core.chars();
            if let Some(first) = c.next() {
                if first.is_lowercase() && !t.core.contains(['@', '/', '_']) {
                    t.core = first.to_uppercase().chain(c).collect();
                }
            }
        }
        capitalize_next = ends_sentence(&t.trail);
    }

    let mut out = tokens.iter().map(Token::render).collect::<Vec<_>>().join(" ");
    if out.chars().last().is_some_and(|c| c.is_alphanumeric()) {
        out.push('.');
    }
    out
}

fn remove_fillers(tokens: Vec<Token>) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::with_capacity(tokens.len());
    for t in tokens {
        if !is_filler(&t.lower()) {
            out.push(t);
            continue;
        }
        // Keep sentence-ending punctuation the filler carried ("…think, um.").
        if ends_sentence(&t.trail) {
            if let Some(prev) = out.last_mut() {
                let end: String = t.trail.chars().filter(|c| matches!(c, '.' | '?' | '!')).collect();
                prev.trail = prev.trail.trim_end_matches([',', ';', ':']).to_string();
                if !ends_sentence(&prev.trail) {
                    prev.trail.push_str(&end);
                }
            }
        }
    }
    out
}

fn remove_stutters(tokens: Vec<Token>) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::with_capacity(tokens.len());
    for (i, t) in tokens.iter().enumerate() {
        if let Some(next) = tokens.get(i + 1) {
            let w = t.lower();
            let joined_by_dash_or_nothing = t.trail.is_empty() || t.trail == "-" || t.trail == "—";
            if w == next.lower() && STUTTER_WORDS.contains(&w.as_str()) && joined_by_dash_or_nothing {
                continue;
            }
        }
        out.push(t.clone());
    }
    out
}

fn collapse_punct(trail: &str) -> String {
    let mut out = String::with_capacity(trail.len());
    let mut last: Option<char> = None;
    for c in trail.chars() {
        if matches!(c, ',' | ';' | ':') && last.is_some_and(|l| matches!(l, ',' | ';' | ':' | '.' | '?' | '!')) {
            continue;
        }
        if Some(c) == last && matches!(c, ',' | '.' | '?' | '!') && c != '.' {
            continue;
        }
        out.push(c);
        last = Some(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_only_formats() {
        assert_eq!(apply_rules("hello world . how are you ?", CleanupMode::Verbatim), "Hello world. How are you?");
        assert_eq!(apply_rules("um, yes", CleanupMode::Verbatim), "Um, yes.");
    }

    #[test]
    fn filler_carrying_sentence_end_moves_it() {
        assert_eq!(apply_rules("I think, um. Next point", CleanupMode::Clean), "I think. Next point.");
    }

    #[test]
    fn grammatical_repeats_are_kept() {
        assert_eq!(apply_rules("he had had enough", CleanupMode::Clean), "He had had enough.");
        assert_eq!(apply_rules("I said that that was fine", CleanupMode::Clean), "I said that that was fine.");
    }

    #[test]
    fn collapses_duplicate_punctuation_but_keeps_ellipses() {
        assert_eq!(apply_rules("wait,, what?? well...", CleanupMode::Clean), "Wait, what? Well...");
    }

    #[test]
    fn does_not_capitalize_emails_or_paths() {
        assert_eq!(apply_rules("ok. jo@example.com works", CleanupMode::Clean), "Ok. jo@example.com works.");
    }
}
