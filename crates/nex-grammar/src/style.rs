//! Style rules of NotepadEX's own, beside Harper's, which are strong on
//! grammar and have little to say about wordiness: phrases that a word or
//! two could stand for, words that repeat what the next one says, fillers
//! and the passive voice.

use crate::{Fix, Issue, Rule};

/// The group of these rules in the settings.
const GROUP: &str = "Wordiness";
pub const WORDY: &str = "WordyPhrases";
pub const REDUNDANT: &str = "RedundantPhrases";
pub const FILLERS: &str = "FillerAdverbs";
pub const PASSIVE: &str = "PassiveVoice";

/// The rules, and whether they are on by default. The last two mark much
/// that is right in its place.
const RULES: &[(&str, &str, bool)] = &[
    (WORDY, "Wordy phrases (\"in order to\")", true),
    (REDUNDANT, "Redundant phrases (\"free gift\")", true),
    (FILLERS, "Filler adverbs (\"basically\")", false),
    (PASSIVE, "Passive voice (\"was written by\")", false),
];

pub fn rules() -> impl Iterator<Item = Rule> {
    RULES.iter().map(|(name, label, default)| Rule {
        name: name.to_string(),
        label: label.to_string(),
        group: GROUP.to_string(),
        default: *default,
    })
}

/// Phrases, and what says the same.
const WORDY_PHRASES: &[(&str, &[&str])] = &[
    ("a large number of", &["many"]),
    ("a majority of", &["most"]),
    ("a small number of", &["a few"]),
    ("all of the", &["all the"]),
    ("are able to", &["can"]),
    ("as a result of", &["because of"]),
    ("at the present time", &["now"]),
    ("at this point in time", &["now"]),
    ("by means of", &["by", "with"]),
    ("despite the fact that", &["although"]),
    ("due to the fact that", &["because"]),
    ("each and every", &["every", "each"]),
    ("first and foremost", &["first"]),
    ("for the purpose of", &["for", "to"]),
    ("for the reason that", &["because"]),
    ("give consideration to", &["consider"]),
    ("has the ability to", &["can"]),
    ("have the ability to", &["can"]),
    ("in close proximity to", &["near"]),
    ("in excess of", &["more than"]),
    ("in light of the fact that", &["because"]),
    ("in order to", &["to"]),
    ("in regards to", &["about"]),
    ("in spite of the fact that", &["although"]),
    ("in the absence of", &["without"]),
    ("in the event that", &["if"]),
    ("in the near future", &["soon"]),
    ("in the vicinity of", &["near"]),
    ("in view of the fact that", &["because"]),
    ("is able to", &["can"]),
    ("it is important to note that", &[]),
    ("it should be noted that", &[]),
    ("made a decision", &["decided"]),
    ("make a decision", &["decide"]),
    ("on a daily basis", &["daily", "every day"]),
    ("on a monthly basis", &["monthly", "every month"]),
    ("on a regular basis", &["regularly"]),
    ("on a weekly basis", &["weekly", "every week"]),
    ("prior to", &["before"]),
    ("subsequent to", &["after"]),
    ("take into consideration", &["consider"]),
    ("the majority of", &["most"]),
    ("until such time as", &["until"]),
    ("utilize", &["use"]),
    ("utilized", &["used"]),
    ("utilizes", &["uses"]),
    ("utilizing", &["using"]),
    ("whether or not", &["whether"]),
    ("with regard to", &["about"]),
    ("with regards to", &["about"]),
    ("with the exception of", &["except for"]),
];

/// Phrases of which a part says it all.
const REDUNDANT_PHRASES: &[(&str, &str)] = &[
    ("absolutely essential", "essential"),
    ("actual fact", "fact"),
    ("added bonus", "bonus"),
    ("advance planning", "planning"),
    ("advance warning", "warning"),
    ("basic fundamentals", "fundamentals"),
    ("brief summary", "summary"),
    ("collaborate together", "collaborate"),
    ("combine together", "combine"),
    ("completely finished", "finished"),
    ("end result", "result"),
    ("estimated at about", "estimated at"),
    ("exact same", "same"),
    ("few in number", "few"),
    ("final outcome", "outcome"),
    ("free gift", "gift"),
    ("free gifts", "gifts"),
    ("future plans", "plans"),
    ("general consensus", "consensus"),
    ("join together", "join"),
    ("may possibly", "may"),
    ("merge together", "merge"),
    ("might possibly", "might"),
    ("new innovation", "innovation"),
    ("new innovations", "innovations"),
    ("past experience", "experience"),
    ("past history", "history"),
    ("period of time", "period"),
    ("personal opinion", "opinion"),
    ("postpone until later", "postpone"),
    ("reason is because", "reason is that"),
    ("refer back", "refer"),
    ("repeat again", "repeat"),
    ("return back", "return"),
    ("revert back", "revert"),
    ("small in size", "small"),
    ("large in size", "large"),
    ("still remains", "remains"),
    ("true fact", "fact"),
    ("true facts", "facts"),
    ("unexpected surprise", "surprise"),
];

const FILLER_ADVERBS: &[&str] = &[
    "actually",
    "basically",
    "essentially",
    "honestly",
    "literally",
    "obviously",
    "really",
    "simply",
];

const FORMS_OF_BE: &[&str] = &["am", "are", "be", "been", "being", "is", "was", "were"];

/// Participles without "-ed".
const PARTICIPLES: &[&str] = &[
    "begun",
    "bought",
    "broken",
    "brought",
    "built",
    "caught",
    "chosen",
    "cut",
    "done",
    "drawn",
    "driven",
    "eaten",
    "felt",
    "forgotten",
    "found",
    "given",
    "heard",
    "held",
    "hidden",
    "kept",
    "known",
    "led",
    "left",
    "lost",
    "made",
    "meant",
    "met",
    "paid",
    "put",
    "read",
    "run",
    "said",
    "seen",
    "sent",
    "set",
    "shown",
    "sold",
    "spent",
    "spoken",
    "stolen",
    "taken",
    "taught",
    "thought",
    "thrown",
    "told",
    "understood",
    "won",
    "worn",
    "written",
];

/// Words in "-ed" that are not participles, or mostly tell what something
/// is like.
const NOT_PASSIVE: &[&str] = &[
    "bed",
    "embed",
    "excited",
    "indeed",
    "interested",
    "need",
    "pleased",
    "red",
    "seed",
    "speed",
    "supposed",
    "tired",
    "used",
    "worried",
];

struct Word {
    start: usize,
    end: usize,
    lower: String,
    /// Only spaces, or one end of a line, between it and the word before.
    follows: bool,
}

/// The words of a text, but for `code` in Markdown.
fn words(text: &[char]) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut follows = false;
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        if c == '`' {
            let close = text[i + 1..].iter().position(|c| *c == '`');
            i += close.map_or(1, |n| n + 2);
            follows = false;
        } else if c.is_alphabetic() {
            let start = i;
            while i < text.len()
                && (text[i].is_alphanumeric() || matches!(text[i], '\'' | '’' | '-' | '_'))
            {
                i += 1;
            }
            out.push(Word {
                start,
                end: i,
                lower: text[start..i]
                    .iter()
                    .flat_map(|c| c.to_lowercase())
                    .collect(),
                follows,
            });
            follows = true;
        } else {
            follows &= c.is_whitespace();
            i += 1;
        }
    }
    out
}

/// The end of `phrase` at word `at`: the index after its last word.
fn phrase_at(words: &[Word], at: usize, phrase: &str) -> Option<usize> {
    let mut i = at;
    for part in phrase.split(' ') {
        let w = words.get(i)?;
        if w.lower != part || (i > at && !w.follows) {
            return None;
        }
        i += 1;
    }
    Some(i)
}

/// What the rules `on` say about `text`.
pub fn check(text: &[char], on: impl Fn(&str) -> bool) -> Vec<Issue> {
    let on: Vec<bool> = RULES.iter().map(|r| on(r.0)).collect();
    let mut out = Vec::new();
    if !on.contains(&true) {
        return out;
    }
    let words = words(text);
    let mut i = 0;
    while i < words.len() {
        let found = on[0]
            .then(|| wordy(&words, i))
            .flatten()
            .or_else(|| on[1].then(|| redundant(&words, i)).flatten())
            .or_else(|| on[2].then(|| filler(&words, i)).flatten())
            .or_else(|| on[3].then(|| passive(&words, i)).flatten());
        let Some((rule, end, message, instead)) = found else {
            i += 1;
            continue;
        };
        let (a, b) = (words[i].start, words[end - 1].end);
        let capital = text[a].is_uppercase();
        let fixes = instead
            .into_iter()
            .map(|t| {
                let text = if capital {
                    capitalized(t)
                } else {
                    t.to_string()
                };
                Fix {
                    start: a,
                    end: b,
                    label: text.clone(),
                    text,
                }
            })
            .collect();
        out.push(Issue {
            start: a,
            end: b,
            rule: rule.to_string(),
            style: true,
            message,
            fixes,
        });
        i = end;
    }
    out
}

/// The rule, the index after the last word, the message and what to write
/// instead.
type Found = (&'static str, usize, String, Vec<&'static str>);

fn wordy(words: &[Word], at: usize) -> Option<Found> {
    let (end, (phrase, instead)) = WORDY_PHRASES
        .iter()
        .filter_map(|p| Some((phrase_at(words, at, p.0)?, p)))
        .max_by_key(|(end, _)| *end)?;
    let message = match instead.first() {
        Some(short) => format!("\"{phrase}\" is wordy: \"{short}\" says the same."),
        None => format!("The sentence can do without \"{phrase}\"."),
    };
    Some((WORDY, end, message, instead.to_vec()))
}

fn redundant(words: &[Word], at: usize) -> Option<Found> {
    let (end, (phrase, short)) = REDUNDANT_PHRASES
        .iter()
        .filter_map(|p| Some((phrase_at(words, at, p.0)?, p)))
        .max_by_key(|(end, _)| *end)?;
    let message = format!("\"{phrase}\" says the same thing twice: \"{short}\" is enough.");
    Some((REDUNDANT, end, message, vec![short]))
}

fn filler(words: &[Word], at: usize) -> Option<Found> {
    let word = words[at].lower.as_str();
    FILLER_ADVERBS.contains(&word).then(|| {
        let message = format!("\"{word}\" often adds nothing. Try the sentence without it.");
        (FILLERS, at + 1, message, Vec::new())
    })
}

fn passive(words: &[Word], at: usize) -> Option<Found> {
    if !FORMS_OF_BE.contains(&words[at].lower.as_str()) {
        return None;
    }
    let mut end = at + 1;
    // "was quickly read", "is not known"
    while words
        .get(end)
        .is_some_and(|w| w.follows && (w.lower.ends_with("ly") || w.lower == "not"))
    {
        end += 1;
    }
    let w = words.get(end).filter(|w| w.follows)?;
    let word = w.lower.as_str();
    let participle = PARTICIPLES.contains(&word)
        || word.len() > 4 && word.ends_with("ed") && !NOT_PASSIVE.contains(&word);
    participle.then(|| {
        let message =
            "This is in the passive voice. Saying who does it is often clearer.".to_string();
        (PASSIVE, end + 1, message, Vec::new())
    })
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}
