//! English text normalization, ported from OpenAloud.
//!
//! The G2P (`g2p.rs`) only knows words, so anything non-lexical ("1,234", "$5.99", "Chapter XIV", "Dr.")
//! must be rewritten as speakable words BEFORE synthesis or the model guesses
//! (and usually garbles). This module is a lightweight, English-only take on
//! the NVIDIA NeMo text-normalization categories, ordered so earlier passes
//! can't corrupt later ones:
//!
//!   1. Chapter-heading roman numerals ("Chapter XIV" → "Chapter fourteen")
//!   2. Currency  ($5.99 → "five dollars and ninety nine cents")
//!   3. Percent   (42% → "forty two percent")
//!   4. Ordinals  (3rd → "third")
//!   5. Years     (1984 → "nineteen eighty four", in year-like contexts)
//!   6. Decimals  (3.14 → "three point one four")
//!   7. Integers  (1,234 → "one thousand two hundred thirty four")
//!   8. Abbreviations ("Dr." → "Doctor", "St." → "Saint", …)
//!   9. Shout caps ("PART ONE" → "Part one") — see [`soften_shout_caps`]
//!
//! Everything is regex + pure functions: no allocs beyond the rewritten string,
//! no lookup tables big enough to matter, fully offline.

use regex::{Captures, Regex};
use std::sync::OnceLock;

// ── Number → words ──────────────────────────────────────────────────────────

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

/// Spell out a non-negative integer in words. Handles up to the quintillions,
/// which comfortably covers anything a book will throw at it.
fn int_to_words(mut n: u64) -> String {
    if n < 20 {
        return ONES[n as usize].to_string();
    }
    if n < 100 {
        let t = TENS[(n / 10) as usize];
        return if n % 10 == 0 {
            t.to_string()
        } else {
            format!("{} {}", t, ONES[(n % 10) as usize])
        };
    }
    if n < 1000 {
        let head = format!("{} hundred", ONES[(n / 100) as usize]);
        return if n % 100 == 0 {
            head
        } else {
            format!("{} {}", head, int_to_words(n % 100))
        };
    }
    // Thousands and up, largest scale first.
    const SCALES: [(u64, &str); 6] = [
        (1_000_000_000_000_000_000, "quintillion"),
        (1_000_000_000_000_000, "quadrillion"),
        (1_000_000_000_000, "trillion"),
        (1_000_000_000, "billion"),
        (1_000_000, "million"),
        (1_000, "thousand"),
    ];
    for (scale, name) in SCALES {
        if n >= scale {
            let head = format!("{} {}", int_to_words(n / scale), name);
            n %= scale;
            return if n == 0 {
                head
            } else {
                format!("{} {}", head, int_to_words(n))
            };
        }
    }
    unreachable!()
}

/// Ordinal words for an integer ("3" → "third").
fn int_to_ordinal_words(n: u64) -> String {
    let cardinal = int_to_words(n);
    // Rewrite only the FINAL word to its ordinal form.
    let mut parts: Vec<&str> = cardinal.rsplitn(2, ' ').collect();
    let last = parts[0];
    let ord = match last {
        "one" => "first".to_string(),
        "two" => "second".to_string(),
        "three" => "third".to_string(),
        "five" => "fifth".to_string(),
        "eight" => "eighth".to_string(),
        "nine" => "ninth".to_string(),
        "twelve" => "twelfth".to_string(),
        w if w.ends_with('y') => format!("{}ieth", &w[..w.len() - 1]),
        w => format!("{w}th"),
    };
    parts[0] = &ord;
    parts.reverse();
    parts.join(" ")
}

/// Speak a digit string one digit at a time ("07" → "oh seven" style, but we
/// use "zero" — clearer for narration than "oh").
fn digits_to_words(digits: &str) -> String {
    digits
        .chars()
        .filter_map(|c| c.to_digit(10))
        .map(|d| ONES[d as usize])
        .collect::<Vec<_>>()
        .join(" ")
}

/// Year reading: 1984 → "nineteen eighty four", 2007 → "two thousand seven",
/// 1900 → "nineteen hundred", 2020 → "twenty twenty".
fn year_to_words(y: u32) -> String {
    let (hi, lo) = (y / 100, y % 100);
    match (hi, lo) {
        (20, 0..=9) => format!(
            "two thousand {}",
            if lo == 0 {
                String::new()
            } else {
                int_to_words(lo as u64)
            }
        )
        .trim_end()
        .to_string(),
        (_, 0) => format!("{} hundred", int_to_words(hi as u64)),
        (_, 1..=9) => format!("{} oh {}", int_to_words(hi as u64), int_to_words(lo as u64)),
        _ => format!("{} {}", int_to_words(hi as u64), int_to_words(lo as u64)),
    }
}

// ── Roman numerals ──────────────────────────────────────────────────────────

/// Parse a roman numeral (strict-ish; enough for chapter headings I–MMMCMXCIX).
fn roman_to_int(s: &str) -> Option<u64> {
    let val = |c: char| -> Option<u64> {
        Some(match c.to_ascii_uppercase() {
            'I' => 1,
            'V' => 5,
            'X' => 10,
            'L' => 50,
            'C' => 100,
            'D' => 500,
            'M' => 1000,
            _ => return None,
        })
    };
    let mut total: i64 = 0;
    let chars: Vec<u64> = s.chars().map(val).collect::<Option<_>>()?;
    if chars.is_empty() {
        return None;
    }
    for i in 0..chars.len() {
        if i + 1 < chars.len() && chars[i] < chars[i + 1] {
            total -= chars[i] as i64;
        } else {
            total += chars[i] as i64;
        }
    }
    (total > 0).then_some(total as u64)
}

// ── Abbreviations ───────────────────────────────────────────────────────────

/// Title/place abbreviations expanded whenever followed by a period + word.
/// Kept deliberately small: only unambiguous, high-frequency book forms. ("St."
/// is genuinely ambiguous Saint/Street — Saint wins in fiction by a wide
/// margin, and a wrong "Saint Street" beats a spelled-out "ess tee".)
const DOTTED_ABBREVS: [(&str, &str); 12] = [
    ("Mr", "Mister"),
    ("Mrs", "Missus"),
    ("Ms", "Miz"),
    ("Dr", "Doctor"),
    ("Prof", "Professor"),
    ("St", "Saint"),
    ("Mt", "Mount"),
    ("Ft", "Fort"),
    ("Capt", "Captain"),
    ("Sgt", "Sergeant"),
    ("Lt", "Lieutenant"),
    ("Rev", "Reverend"),
];

/// Replace `from` with `to`, but only where `from` STARTS a word.
///
/// Used for [`PLAIN_ABBREVS`]. A plain `str::replace` matches mid-word, which is
/// how "est." inside "chest." turned into "chestablished". A match counts only if
/// the character before it is not alphanumeric (start-of-string counts), so
/// "est. 1900" expands while "chest." and "harvest." are left alone.
///
/// Case-insensitive on the FIRST character only, so "Est." matches too — the
/// abbreviations are all lowercase in the table but appear capitalized at the
/// start of a sentence.
fn replace_at_word_start(text: &str, from: &str, to: &str) -> String {
    if from.is_empty() {
        return text.to_string();
    }
    // Walk by CHARACTERS, not bytes. Slicing `&rest[..from.len()]` panics the
    // moment `from.len()` lands inside a multi-byte char — this text is
    // book prose and can contain any UTF-8 (a CJK run made it panic on
    // "as 静か and cold.").
    let chars: Vec<char> = text.chars().collect();
    let pat: Vec<char> = from.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        // The abbreviation must begin at a word start: the preceding character
        // must not be alphanumeric (start-of-text counts as a boundary).
        let at_word_start = i == 0 || !chars[i - 1].is_alphanumeric();
        let fits = i + pat.len() <= chars.len();
        // ASCII-case-insensitive so a sentence-initial "Est." matches the
        // lowercase table entry.
        let matches = fits
            && at_word_start
            && chars[i..i + pat.len()]
                .iter()
                .zip(pat.iter())
                .all(|(a, b)| a.eq_ignore_ascii_case(b));
        if matches {
            out.push_str(to);
            i += pat.len();
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// Standalone (dot-included) forms. Measurement and misc units after numbers are
/// handled inline in `normalize`; these are expanded by
/// [`replace_at_word_start`], which is what keeps "est." from firing inside
/// "chest." / "harvest." / "request.".
const PLAIN_ABBREVS: [(&str, &str); 6] = [
    ("etc.", "et cetera"),
    ("vs.", "versus"),
    ("approx.", "approximately"),
    ("dept.", "department"),
    ("govt.", "government"),
    ("est.", "established"),
];

// ── Shout caps ──────────────────────────────────────────────────────────────
//
// ALL-CAPS words are a pronunciation hazard for a char-level model: uppercase
// spellings are rare in its training text, so instead of the word it knows it
// guesses at the letter shapes. Reported as "ONE" being read "oh-nee" — and
// caps are exactly where books put their structure: headings ("PART ONE",
// "CHAPTER TWO: THE FALL") and shouted dialogue ("STOP!").
//
// Fix: hand the model the lowercase spelling it does know. The one class of
// caps that must SURVIVE is initialisms, where the letters are the
// pronunciation ("TV", "FBI"); those are separated structurally (an initialism
// has no vowel) plus a short list of the vowel-bearing ones. Anything still
// ambiguous is left exactly as it is today — a missed caps word sounds like it
// does now, a wrongly-softened initialism is a new mispronunciation.

/// Initialisms that contain a vowel, so the has-a-vowel test can't spot them.
/// Vowel-free ones ("TV", "BBC", "HTML", "RSVP") need no entry.
const KEEP_CAPS: &[&str] = &[
    "US", "USA", "USSR", "UK", "UN", "EU", "UAE", "FBI", "CIA", "NSA", "IRS", "FDA", "EPA", "FAA",
    "IBM", "MIT", "UCLA", "ATM", "USB", "URL", "FAQ", "DIY", "ID", "IQ", "OK", "AI", "SOS", "CEO",
    "CFO", "CTO", "MBA", "VIP", "MRI", "UFO", "IPO", "ICU", "EMT", "ABC", "NBA", "AOL", "IOU",
    "AM", "PM", "WWI", "WWII",
];

/// Two- and three-letter words that really do get shouted or set in a heading.
/// Below four letters a lone caps word is otherwise assumed to be an
/// initialism, which is what protects "US"/"ID"/"TV" — so the handful of short
/// words that matter for narration are listed instead.
const SOFTEN_SHORT: &[&str] = &[
    "ONE", "TWO", "SIX", "TEN", "NO", "YES", "GO", "OUT", "RUN", "END", "NOW", "WHY", "OFF", "ALL",
    "OLD", "NEW", "THE", "AND", "FOR",
];

/// A whole-word run of capitals, with the possessive/contraction tail attached
/// ("DON'T", "GOD'S"). The word boundaries keep mixed case out: "McDONALD" and
/// "MP3" never match, so only genuinely all-caps words are considered.
fn caps_word_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b[A-Z]{2,}(?:['\u{2019}][A-Z]+)?\b").unwrap())
}

/// Decide what one caps word becomes. `None` = leave it alone.
///
/// `in_run` marks a word whose neighbour is also caps (a heading or a shouted
/// phrase — strong evidence this is prose, not an acronym), which is what lets
/// short function words through: "PART ONE" and "GET OUT NOW" soften whole.
fn soften_caps_word(word: &str, in_run: bool, sentence_initial: bool) -> Option<String> {
    let letters: String = word.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    // A dotted abbreviation in caps ("DR." / "MRS.") gets the exact casing the
    // abbreviation pass below expects, so "DR. WATSON" still reads "Doctor".
    if let Some((abbrev, _)) = DOTTED_ABBREVS
        .iter()
        .find(|(a, _)| a.eq_ignore_ascii_case(&letters))
    {
        return Some((*abbrev).to_string());
    }
    let has_vowel = letters
        .chars()
        .any(|c| matches!(c, 'A' | 'E' | 'I' | 'O' | 'U' | 'Y'));
    if !has_vowel || KEEP_CAPS.contains(&letters.as_str()) {
        return None;
    }
    if !(in_run || letters.len() >= 4 || SOFTEN_SHORT.contains(&letters.as_str())) {
        return None;
    }
    let lower = word.to_lowercase();
    Some(if sentence_initial {
        let mut chars = lower.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => lower,
        }
    } else {
        lower
    })
}

/// True when only whitespace and opening punctuation separate `pos` from the
/// start of the text or the end of the previous sentence — the positions where
/// the softened word should keep a capital.
fn at_sentence_start(text: &str, pos: usize) -> bool {
    for ch in text[..pos].chars().rev() {
        if ch.is_whitespace()
            || matches!(ch, '"' | '\'' | '(' | '\u{201C}' | '\u{2018}' | '\u{2019}')
        {
            continue;
        }
        return matches!(ch, '.' | '!' | '?' | ':' | ';');
    }
    true
}

/// Rewrite ALL-CAPS words as the lowercase spellings the model pronounces.
/// Separate from `normalize` so tests can target it, but always invoked by it.
fn soften_shout_caps(text: &str) -> String {
    let spans: Vec<(usize, usize)> = caps_word_re()
        .find_iter(text)
        .map(|m| (m.start(), m.end()))
        .collect();
    if spans.is_empty() {
        return text.to_string();
    }
    // Two caps words belong to the same run when what sits between them is only
    // punctuation, spaces or digits: " ", ": " and " 5 " all keep the run
    // together ("PART ONE", "CHAPTER TWO: THE FALL", "RAN 5 MILES TODAY"), while
    // any lowercase word between them ends it — that is ordinary prose, where a
    // lone caps word is far more likely to be an acronym.
    let adjacent = |a: (usize, usize), b: (usize, usize)| {
        let gap = &text[a.1..b.0];
        gap.len() <= 6 && !gap.chars().any(|c| c.is_alphabetic())
    };
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for (i, &(start, end)) in spans.iter().enumerate() {
        let in_run = (i > 0 && adjacent(spans[i - 1], spans[i]))
            || (i + 1 < spans.len() && adjacent(spans[i], spans[i + 1]));
        out.push_str(&text[cursor..start]);
        let word = &text[start..end];
        match soften_caps_word(word, in_run, at_sentence_start(text, start)) {
            Some(softened) => out.push_str(&softened),
            None => out.push_str(word),
        }
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    out
}

// ── The pipeline ────────────────────────────────────────────────────────────

// ── Homograph disambiguation ────────────────────────────────────────────────
//
// A char-level model picks ONE pronunciation per spelling, so the losing sense
// of each homograph is always wrong. Strategy: detect the losing sense with
// HIGH-PRECISION context rules and respell it to an unambiguous form (a real
// word or phonetic spelling with the right sound). Rules err on the side of
// doing nothing — a missed homograph sounds like every TTS the user has heard;
// a wrong rewrite sounds broken.
//
// Each entry: (trigger regex on the surrounding context, replacement for the
// homograph capture group). Case is preserved for sentence-initial position.

struct HomographRule {
    re: Regex,
    /// Replacement template — `$p` prefix, `$s` suffix groups are re-inserted.
    replace_with: &'static str,
}

fn homograph_rules() -> &'static Vec<HomographRule> {
    static RULES: OnceLock<Vec<HomographRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        let rule = |pattern: &str, replace_with: &'static str| HomographRule {
            re: Regex::new(pattern).unwrap(),
            replace_with,
        };
        vec![
            // read (past/participle → /rɛd/ "red") after perfect auxiliaries.
            rule(
                r"(?i)\b(?P<p>ha[sd]|have|having|been|was|were)(?P<m>\s+(?:already|just|never|not|only|also)\s+|\s+)read\b",
                "${p}${m}red",
            ),
            // lead (metal → /lɛd/ "led") before metal-y nouns or after "made of".
            rule(
                r"(?i)\blead(?P<s>\s+(?:pipe|pipes|paint|poisoning|bullet|bullets|shot|weight|weights|shield|lined))\b",
                "led${s}",
            ),
            rule(r"(?i)\b(?P<p>made of|pound of|pounds of)\s+lead\b", "${p} led"),
            // tear (rip → /tɛər/ "tare") in phrasal-verb contexts.
            rule(
                r"(?i)\btear(?P<s>s?\s+(?:apart|up|down|off|open|into|through|at))\b",
                "tare${s}",
            ),
            // wind (verb → /waɪnd/ "wined") in wind-up/down phrasals and
            // "wind the <noun>" after an auxiliary/infinitive marker.
            rule(
                r"(?i)\b(?P<p>to|will|would|must|can|could|should|and then)\s+wind(?P<s>\s+(?:up|down|it|the|his|her|their|my|your))\b",
                "${p} wined${s}",
            ),
            // bow (→ /baʊ/, respelled with the real word "bough") for the
            // gesture and the ship's front.
            rule(r"(?i)\b(?P<p>take a|took a|takes a|taking a|with a)\s+bow\b", "${p} bough"),
            rule(r"(?i)\bbow(?P<s>\s+of\s+the\s+(?:ship|boat|vessel))\b", "bough${s}"),
            // bass (music → /beɪs/ "base") before music nouns.
            rule(
                r"(?i)\bbass(?P<s>\s+(?:guitar|guitars|player|players|line|lines|drum|drums|voice|voices|singer|note|notes|clef))\b",
                "base${s}",
            ),
        ]
    })
}

/// Apply the homograph respelling rules. Separate from `normalize` so tests can
/// target it, but always invoked by it.
fn disambiguate_homographs(text: &str) -> String {
    let mut t = text.to_string();
    for rule in homograph_rules() {
        t = rule.re.replace_all(&t, rule.replace_with).to_string();
    }
    t
}

struct Res {
    chapter_roman: Regex,
    name_roman: Regex,
    time: Regex,
    year_range: Regex,
    decade: Regex,
    apostrophe_decade: Regex,
    currency: Regex,
    percent: Regex,
    measure: Regex,
    ordinal: Regex,
    year: Regex,
    num_range: Regex,
    mixed_fraction: Regex,
    fraction: Regex,
    decimal: Regex,
    integer: Regex,
    dotted_abbrev: Regex,
}

/// Royal/papal given names whose trailing roman numeral reads as an ORDINAL
/// ("Henry VIII" → "Henry the eighth"). Any other capitalized word + roman
/// reads as a CARDINAL ("World War II" → "World War two", "Rocky II" →
/// "Rocky two") — the convention NeMo's roman tagger implements with a
/// names whitelist. High-frequency book monarchs/popes only.
const ORDINAL_ROMAN_NAMES: [&str; 24] = [
    "Henry", "Louis", "George", "Edward", "Charles", "James", "William", "Elizabeth", "Mary",
    "Napoleon", "Richard", "Philip", "Frederick", "Catherine", "Alexander", "Nicholas", "Ivan",
    "Peter", "Leo", "Pius", "Gregory", "Urban", "Innocent", "Ramses",
];

fn res() -> &'static Res {
    static RES: OnceLock<Res> = OnceLock::new();
    RES.get_or_init(|| Res {
        // "Chapter XIV", "Part III", "Book II", "Volume IX", "Act V" — the roman
        // part must be ≥2 chars OR I/V/X alone (avoid eating the pronoun "I" is
        // handled by requiring the heading keyword before it).
        chapter_roman: Regex::new(
            r"\b(Chapter|CHAPTER|Part|PART|Book|BOOK|Volume|VOLUME|Act|ACT|Section|SECTION)\s+([IVXLCDM]+)\b",
        )
        .unwrap(),
        // Proper noun + roman numeral II–XXXIX ("Henry VIII", "World War II").
        // Deliberately EXCLUDES a bare "I": "Sarah I said" is dialogue, not
        // Elizabeth I — the pronoun collision outweighs the rare regnal I.
        name_roman: Regex::new(
            r"\b([A-Z][a-z]+)\s+(X{0,3}(?:IX|IV|V?I{1,3}|X))\b",
        )
        .unwrap(),
        // 3:30, 12:05 pm, 11:15:30 — hour 1-12 or 0-23, minutes 00-59.
        time: Regex::new(
            r"\b([01]?\d|2[0-3]):([0-5]\d)(?::[0-5]\d)?(\s*(?:[ap]\.?m\.?|[AP]\.?M\.?))?\b",
        )
        .unwrap(),
        // Year ranges: 1914-1918, 1914–18 (en dash or hyphen, optional 2-digit end).
        year_range: Regex::new(r"\b(1[0-9]{3}|20[0-9]{2})\s*[-\u{2013}]\s*((?:1[0-9]|20)?[0-9]{2})\b").unwrap(),
        // Decades: 1990s, the 1800s.
        decade: Regex::new(r"\b(1[0-9]|20)([0-9]0)s\b").unwrap(),
        // '90s / ’90s / 90s (bare only after "the").
        apostrophe_decade: Regex::new(r"['\u{2019}]([2-9]0)s\b|\bthe\s+([2-9]0)s\b").unwrap(),
        // $5, $5.99, £10, €3.50 — optional thousands separators.
        currency: Regex::new(r"([$£€])(\d{1,3}(?:,\d{3})*|\d+)(?:\.(\d{2}))?").unwrap(),
        percent: Regex::new(r"\b(\d{1,3}(?:,\d{3})*|\d+)%").unwrap(),
        // Number + unit abbreviation. Only UNAMBIGUOUS units — "m", "in", "s"
        // are real words and stay untouched. °F/°C with optional decimal.
        measure: Regex::new(
            r"(?x)\b(\d+(?:\.\d+)?)\s*
              (°F|°C|km/h|mph|km|mi|kg|mg|lbs|lb|oz|ft|yd|cm|mm|ml|kb|mb|gb)\b",
        )
        .unwrap(),
        ordinal: Regex::new(r"\b(\d+)(st|nd|rd|th)\b").unwrap(),
        // A 4-digit 1000–2099 number reads as a year when it stands alone (not
        // adjacent to more digits/commas/periods-with-digits).
        year: Regex::new(r"\b(1[0-9]{3}|20[0-9]{2})\b").unwrap(),
        // Generic numeric range AFTER year passes: "pages 10-20" → "10 to 20".
        num_range: Regex::new(r"\b(\d+)\s*[-\u{2013}]\s*(\d+)\b").unwrap(),
        // "2 1/2 hours" → mixed number.
        mixed_fraction: Regex::new(r"\b(\d+)\s+(\d+)/(\d+)\b").unwrap(),
        // 1/2, 3/4 … and the common unicode vulgar fractions.
        fraction: Regex::new(r"\b(\d+)/(\d+)\b|([½⅓⅔¼¾])").unwrap(),
        decimal: Regex::new(r"\b(\d+)\.(\d+)\b").unwrap(),
        integer: Regex::new(r"\b\d{1,3}(?:,\d{3})+\b|\b\d+\b").unwrap(),
        dotted_abbrev: Regex::new(
            r"\b(Mr|Mrs|Ms|Dr|Prof|St|Mt|Ft|Capt|Sgt|Lt|Rev)\.\s",
        )
        .unwrap(),
    })
}

/// Fraction denominator word ("2" → "half", "4" → "quarter", n → ordinal).
fn denominator_word(d: u64, plural: bool) -> String {
    let base = match d {
        2 => "half".to_string(),
        4 => "quarter".to_string(),
        _ => int_to_ordinal_words(d),
    };
    if plural {
        if base == "half" {
            "halves".to_string()
        } else {
            format!("{base}s")
        }
    } else {
        base
    }
}

/// Time reading: (3, 30) → "three thirty"; (3, 05) → "three oh five";
/// (3, 00) → "three o'clock" (bare) or just "three" before am/pm.
fn time_to_words(h: u32, m: u32, meridiem: Option<&str>) -> String {
    let hour = int_to_words(h.max(1).min(23) as u64);
    let minutes = match m {
        0 => String::new(),
        1..=9 => format!(" oh {}", int_to_words(m as u64)),
        _ => format!(" {}", int_to_words(m as u64)),
    };
    match meridiem {
        // "a m"/"p m" as separated letters: a char-level model reads "am"/"pm"
        // as the words "am"/"pm" otherwise.
        Some(mer) => {
            let mer = if mer.to_ascii_lowercase().starts_with('a') { "a m" } else { "p m" };
            format!("{hour}{minutes} {mer}")
        }
        None if m == 0 => format!("{hour} o'clock"),
        None => format!("{hour}{minutes}"),
    }
}

/// Unit abbreviation → spoken words, pluralized by the count.
fn unit_words(unit: &str, singular: bool) -> String {
    let (one, many) = match unit {
        "°F" => ("degree Fahrenheit", "degrees Fahrenheit"),
        "°C" => ("degree Celsius", "degrees Celsius"),
        "km/h" => ("kilometer per hour", "kilometers per hour"),
        "mph" => ("mile per hour", "miles per hour"),
        "km" => ("kilometer", "kilometers"),
        "mi" => ("mile", "miles"),
        "kg" => ("kilogram", "kilograms"),
        "mg" => ("milligram", "milligrams"),
        "lb" | "lbs" => ("pound", "pounds"),
        "oz" => ("ounce", "ounces"),
        "ft" => ("foot", "feet"),
        "yd" => ("yard", "yards"),
        "cm" => ("centimeter", "centimeters"),
        "mm" => ("millimeter", "millimeters"),
        "ml" => ("milliliter", "milliliters"),
        "kb" => ("kilobyte", "kilobytes"),
        "mb" => ("megabyte", "megabytes"),
        "gb" => ("gigabyte", "gigabytes"),
        other => return other.to_string(),
    };
    if singular { one.to_string() } else { many.to_string() }
}

/// Normalize one sentence/clause of book text into fully speakable words.
/// Idempotent and cheap enough to run on every synthesis call.
///
/// Pass order mirrors NeMo's semiotic-class taxonomy (roman → time → date
/// forms → money → measure → ordinal → fraction → decimal → cardinal →
/// abbreviations): specific classes run before general ones so a "1914-1918"
/// range is consumed as years before the plain-integer pass could eat it.
pub fn normalize(text: &str) -> String {
    let re = res();
    let mut t = text.to_string();

    // 1. Chapter-heading roman numerals.
    t = re
        .chapter_roman
        .replace_all(&t, |c: &Captures| match roman_to_int(&c[2]) {
            Some(n) => format!("{} {}", &c[1], int_to_words(n)),
            None => c[0].to_string(),
        })
        .to_string();

    // 1b. Name + roman numeral: monarchs read as ordinals ("Henry the
    //     eighth"), everything else as cardinals ("World War two"). A bare
    //     "I" or "X" after ANY capitalized word is almost always the pronoun
    //     ("Then I left") or a letter — only multi-char numerals qualify,
    //     except after a known regnal name ("Elizabeth I" stays rare enough
    //     that the pronoun reading costs more than it saves).
    t = re
        .name_roman
        .replace_all(&t, |c: &Captures| {
            let roman = &c[2];
            if roman.len() < 2 {
                return c[0].to_string();
            }
            match roman_to_int(roman) {
                Some(n) if n <= 39 => {
                    if ORDINAL_ROMAN_NAMES.contains(&&c[1]) {
                        format!("{} the {}", &c[1], int_to_ordinal_words(n))
                    } else {
                        format!("{} {}", &c[1], int_to_words(n))
                    }
                }
                _ => c[0].to_string(),
            }
        })
        .to_string();

    // 1c. Shout caps ("PART ONE" → "Part one"). AFTER the roman passes, whose
    //     patterns need "CHAPTER" and "XIV" still capitalized, and BEFORE
    //     everything else, so the later passes see the casing their tables
    //     expect ("DR. WATSON" → "Dr. Watson" → "Doctor Watson").
    t = soften_shout_caps(&t);

    // 2a. Times ("3:30 pm" → "three thirty p m") — before decimals so the
    //     colon form is consumed whole.
    t = re
        .time
        .replace_all(&t, |c: &Captures| {
            let h: u32 = c[1].parse().unwrap_or(0);
            let m: u32 = c[2].parse().unwrap_or(0);
            time_to_words(h, m, c.get(3).map(|s| s.as_str().trim()))
        })
        .to_string();

    // 2b. Year ranges ("1914-1918", "1914–18") — before the single-year pass.
    t = re
        .year_range
        .replace_all(&t, |c: &Captures| {
            let start: u32 = c[1].parse().unwrap_or(0);
            let end_raw = &c[2];
            // Two-digit end inherits the start's century: 1914–18 → 1918.
            let end: u32 = if end_raw.len() == 2 {
                (start / 100) * 100 + end_raw.parse::<u32>().unwrap_or(0)
            } else {
                end_raw.parse().unwrap_or(0)
            };
            if end > start && end - start < 200 {
                format!("{} to {}", year_to_words(start), year_to_words(end))
            } else {
                c[0].to_string()
            }
        })
        .to_string();

    // 2c. Decades: "the 1990s" → "the nineteen nineties", "'90s" → "nineties".
    t = re
        .decade
        .replace_all(&t, |c: &Captures| {
            let century: u32 = c[1].parse().unwrap_or(0);
            let dec: u32 = c[2].parse().unwrap_or(0);
            let dec_word = TENS[(dec / 10) as usize];
            if dec == 0 {
                // 1900s: ambiguous decade/century — read as "nineteen hundreds".
                format!("{} hundreds", int_to_words(century as u64))
            } else {
                format!("{} {}ies", int_to_words(century as u64), &dec_word[..dec_word.len() - 1])
            }
        })
        .to_string();
    t = re
        .apostrophe_decade
        .replace_all(&t, |c: &Captures| {
            let dec: u32 = c
                .get(1)
                .or_else(|| c.get(2))
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(0);
            let word = TENS[(dec / 10) as usize];
            let spoken = format!("{}ies", &word[..word.len() - 1]);
            if c.get(2).is_some() {
                format!("the {spoken}")
            } else {
                spoken
            }
        })
        .to_string();

    // 3. Currency (before integer/decimal so "$5.99" isn't read "five point
    //    nine nine dollars").
    t = re
        .currency
        .replace_all(&t, |c: &Captures| {
            let unit = match &c[1] {
                "$" => ("dollar", "cent"),
                "£" => ("pound", "penny"),
                _ => ("euro", "cent"),
            };
            let whole: u64 = c[2].replace(',', "").parse().unwrap_or(0);
            let mut out = format!(
                "{} {}{}",
                int_to_words(whole),
                unit.0,
                if whole == 1 { "" } else { "s" }
            );
            if let Some(cents) = c.get(3) {
                let cents: u64 = cents.as_str().parse().unwrap_or(0);
                if cents > 0 {
                    let cent_word = if unit.1 == "penny" {
                        if cents == 1 {
                            "penny".into()
                        } else {
                            "pence".to_string()
                        }
                    } else {
                        format!("cent{}", if cents == 1 { "" } else { "s" })
                    };
                    out = format!("{} and {} {}", out, int_to_words(cents), cent_word);
                }
            }
            out
        })
        .to_string();

    // 4. Percent.
    t = re
        .percent
        .replace_all(&t, |c: &Captures| {
            let n: u64 = c[1].replace(',', "").parse().unwrap_or(0);
            format!("{} percent", int_to_words(n))
        })
        .to_string();

    // 4b. Measures ("5 km" → "five kilometers") — number+unit consumed
    //     together so the unit pluralizes correctly.
    t = re
        .measure
        .replace_all(&t, |c: &Captures| {
            let num = &c[1];
            let singular = num == "1";
            let spoken_num = if let Some((w, f)) = num.split_once('.') {
                format!(
                    "{} point {}",
                    int_to_words(w.parse().unwrap_or(0)),
                    digits_to_words(f)
                )
            } else {
                int_to_words(num.parse().unwrap_or(0))
            };
            format!("{spoken_num} {}", unit_words(&c[2], singular))
        })
        .to_string();

    // 5. Ordinals.
    t = re
        .ordinal
        .replace_all(&t, |c: &Captures| {
            let n: u64 = c[1].parse().unwrap_or(0);
            // Guard: "3rd" only counts when the suffix matches English rules
            // loosely; mismatched pairs like "2th" still read better as ordinal.
            format!("{}", int_to_ordinal_words(n))
        })
        .to_string();

    // 6. Years (after ordinals/currency so those forms are already words).
    t = re
        .year
        .replace_all(&t, |c: &Captures| {
            let y: u32 = c[1].parse().unwrap_or(0);
            year_to_words(y)
        })
        .to_string();

    // 6b. Remaining numeric ranges ("pages 10-20" → "ten to twenty").
    t = re
        .num_range
        .replace_all(&t, |c: &Captures| {
            let a: u64 = c[1].parse().unwrap_or(0);
            let b: u64 = c[2].parse().unwrap_or(0);
            if b > a {
                format!("{} to {}", int_to_words(a), int_to_words(b))
            } else {
                // "20-3" is a score/hyphenation, not a range — leave digits to
                // the integer pass and keep the dash as a pause.
                c[0].to_string()
            }
        })
        .to_string();

    // 6c. Fractions: "2 1/2" → "two and a half", "3/4" → "three quarters",
    //     unicode vulgar fractions.
    t = re
        .mixed_fraction
        .replace_all(&t, |c: &Captures| {
            let whole: u64 = c[1].parse().unwrap_or(0);
            let n: u64 = c[2].parse().unwrap_or(0);
            let d: u64 = c[3].parse().unwrap_or(1);
            if d < 2 || d > 100 || n == 0 {
                return c[0].to_string();
            }
            let frac = if n == 1 {
                format!("a {}", denominator_word(d, false))
            } else {
                format!("{} {}", int_to_words(n), denominator_word(d, true))
            };
            format!("{} and {}", int_to_words(whole), frac)
        })
        .to_string();
    t = re
        .fraction
        .replace_all(&t, |c: &Captures| {
            if let Some(vulgar) = c.get(3) {
                return match vulgar.as_str() {
                    "½" => "one half",
                    "⅓" => "one third",
                    "⅔" => "two thirds",
                    "¼" => "one quarter",
                    _ => "three quarters",
                }
                .to_string();
            }
            let n: u64 = c[1].parse().unwrap_or(0);
            let d: u64 = c[2].parse().unwrap_or(1);
            // Only small, plausible fractions: "24/7" idiom and dates like
            // 9/11 must NOT become "twenty four sevenths".
            if d < 2 || d > 16 || n == 0 || n >= d {
                return c[0].to_string();
            }
            if n == 1 {
                format!("one {}", denominator_word(d, false))
            } else {
                format!("{} {}", int_to_words(n), denominator_word(d, true))
            }
        })
        .to_string();

    // 7. Decimals.
    t = re
        .decimal
        .replace_all(&t, |c: &Captures| {
            let whole: u64 = c[1].parse().unwrap_or(0);
            format!("{} point {}", int_to_words(whole), digits_to_words(&c[2]))
        })
        .to_string();

    // 8. Remaining integers (incl. comma-grouped).
    t = re
        .integer
        .replace_all(&t, |c: &Captures| {
            let n: u64 = c[0].replace(',', "").parse().unwrap_or(0);
            int_to_words(n)
        })
        .to_string();

    // 9. Homographs (before abbreviations — rules match plain book prose).
    t = disambiguate_homographs(&t);

    // 10. Abbreviations.
    t = re
        .dotted_abbrev
        .replace_all(&t, |c: &Captures| {
            let full = DOTTED_ABBREVS
                .iter()
                .find(|(a, _)| *a == &c[1])
                .map(|(_, f)| *f)
                .unwrap_or(&c[1]);
            format!("{full} ")
        })
        .to_string();
    // WORD-BOUNDARY replacement, not a bare substring replace.
    //
    // This was `t.replace(from, to)`, which matched INSIDE ordinary words: "est."
    // fired on the tail of "chest.", so "against my chest." was spoken as
    // "chestablished" (the reported bug). It hit 11 common words — chest, request,
    // honest, modest, harvest, interest, forest, guest, nearest, largest, suggest —
    // so any sentence ending in one of those was mispronounced. The doc comment on
    // PLAIN_ABBREVS already claimed these were "word-boundary replacements"; the
    // code just never did it.
    //
    // The abbreviation must start at a word boundary. Its own trailing '.' ends
    // it, so only the LEADING edge needs guarding.
    for (from, to) in PLAIN_ABBREVS {
        t = replace_at_word_start(&t, from, to);
    }

    // 11. Speakability guard — LAST, so every earlier pass gets the raw symbols
    //     it matches on (°C, %, £ and friends are consumed above).
    t = speakable_only(&t);

    t
}

/// Symbols that survive normalization but SHOULD be spoken as words.
/// Kept deliberately short: only marks a narrator would actually voice.
const SPOKEN_SYMBOLS: &[(char, &str)] = &[
    ('&', " and "),
    ('+', " plus "),
    ('=', " equals "),
    ('×', " times "),
    ('÷', " divided by "),
    ('±', " plus or minus "),
    ('°', " degrees "),
    ('%', " percent "),
    ('@', " at "),
    ('#', " number "),
    ('©', " copyright "),
    ('®', " registered "),
    ('™', " trademark "),
    ('§', " section "),
    ('¶', " paragraph "),
    ('†', " dagger "),
    ('½', " one half "),
    ('¼', " one quarter "),
    ('¾', " three quarters "),
    ('→', " to "),
    ('•', ", "),
];

/// Strip or convert anything the model cannot pronounce.
///
/// THE BUG THIS FIXES: the SentencePiece tokenizer has byte fallback, so it
/// never emits UNK — every exotic character is encoded as raw bytes and the model
/// dutifully tries to VOCALIZE them. That is heard as bursts of garbled noise
/// mid-sentence. Measured against clean prose, symbol-laden text inflated
/// synthesis duration substantially (CJK +35% per word, "3 × 4 ± 5" +123%),
/// i.e. the model was generating seconds of audio for characters that should
/// have been silent or spoken as words.
///
/// Three tiers:
///   • Symbols a narrator would voice become words (see `SPOKEN_SYMBOLS`).
///   • Latin letters with diacritics are folded to their base letter, so
///     "café"/"naïve" read correctly instead of byte-by-byte.
///   • Everything else outside speakable ASCII (CJK, Cyrillic, Greek, emoji,
///     box-drawing, currency signs we don't handle) is DROPPED. Silence is the
///     right rendering for a glyph this engine cannot say — an English TTS voice
///     mangling 日本語 helps nobody.
fn speakable_only(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        // Fast path: plain speakable ASCII (letters, digits, space, punctuation
        // the model uses prosodically).
        if ch.is_ascii_alphanumeric()
            || matches!(
                ch,
                ' ' | '\t' | '\n' | '.' | ',' | '!' | '?' | ';' | ':' | '\'' | '"' | '-' | '(' | ')'
            )
        {
            out.push(ch);
            continue;
        }
        if let Some((_, word)) = SPOKEN_SYMBOLS.iter().find(|(c, _)| *c == ch) {
            out.push_str(word);
            continue;
        }
        // Typographic punctuation → ASCII equivalents the model handles well.
        match ch {
            '\u{2018}' | '\u{2019}' => out.push('\''),
            '\u{201C}' | '\u{201D}' => out.push('"'),
            // EM/EN DASH -> COMMA, not hyphen.
            //
            // A dash between words is a CLAUSE BOUNDARY ("industrious—painstaking",
            // "labour—but besides this"), and the model pauses at commas but treats
            // a hyphen as a word-joiner and renders straight through it. Folding
            // dashes to '-' therefore ERASED every dash boundary: reported as "most
            // voices wait a long time after the first or second comma", because a
            // dash-joined region became one unbroken run, so the only pauses left
            // were the author's commas — which then had to carry the whole
            // sentence, several seconds apart. Measured on the reported sentence,
            // one chunk ran 8.27 s of speech with no internal boundary at all.
            //
            // A comma is the right target because it is exactly the prosody a dash
            // marks here: a break with a continuation contour, not a full stop.
            //
            // The MINUS sign keeps folding to '-': it is arithmetic ("5 − 3"), not
            // punctuation, and the number passes above have already consumed the
            // ranges where a dash means "to" ("1914–18", "10–20").
            // A space after the comma so the following word is a separate token —
            // "labour,but" would otherwise be one word to the tokenizer and to the
            // phrasing pass. Runs of spaces are collapsed at the end of `normalize`.
            '\u{2013}' | '\u{2014}' => out.push_str(", "),
            '\u{2212}' => out.push('-'),
            '\u{2026}' => out.push_str("..."),
            '\u{00A0}' | '\u{2007}' | '\u{202F}' | '\u{2009}' => out.push(' '),
            '/' | '\\' | '*' | '_' | '~' | '|' | '<' | '>' | '[' | ']' | '{' | '}' | '^' | '`'
            | '$' => out.push(' '),
            _ => {
                if let Some(base) = fold_diacritic(ch) {
                    out.push(base);
                } else if !ch.is_ascii() {
                    // Unpronounceable by this engine — drop it.
                    out.push(' ');
                } else {
                    out.push(ch);
                }
            }
        }
    }
    // Collapse the whitespace the substitutions introduced.
    let mut collapsed = String::with_capacity(out.len());
    let mut prev_space = false;
    for ch in out.chars() {
        let is_space = ch == ' ';
        if is_space && prev_space {
            continue;
        }
        prev_space = is_space;
        collapsed.push(ch);
    }
    // Tidy space before punctuation created by symbol expansion.
    for p in [".", ",", "!", "?", ";", ":"] {
        collapsed = collapsed.replace(&format!(" {p}"), p);
    }
    collapsed.trim().to_string()
}

/// Fold a Latin letter with a diacritic to its base ASCII letter, so accented
/// words read as words. Returns `None` for anything that isn't Latin-with-accent.
fn fold_diacritic(ch: char) -> Option<char> {
    const TABLE: &[(&str, char)] = &[
        ("àáâãäåāăą", 'a'),
        ("çćĉċč", 'c'),
        ("èéêëēĕėęě", 'e'),
        ("ìíîïĩīĭįı", 'i'),
        ("ñńņňŉ", 'n'),
        ("òóôõöøōŏő", 'o'),
        ("ùúûüũūŭůűų", 'u'),
        ("ýÿŷ", 'y'),
        ("šśşŝ", 's'),
        ("žźżž", 'z'),
        ("ğĝģġ", 'g'),
        ("ďđ", 'd'),
        ("ťţ", 't'),
        ("ŕřŗ", 'r'),
        ("ľĺļł", 'l'),
    ];
    let lower = ch.to_lowercase().next()?;
    for (set, base) in TABLE {
        if set.chars().any(|c| c == lower) {
            return Some(if ch.is_uppercase() {
                base.to_ascii_uppercase()
            } else {
                *base
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers() {
        assert_eq!(int_to_words(0), "zero");
        assert_eq!(int_to_words(21), "twenty one");
        assert_eq!(int_to_words(105), "one hundred five");
        assert_eq!(int_to_words(1234), "one thousand two hundred thirty four");
        assert_eq!(int_to_words(1_000_000), "one million");
    }

    #[test]
    fn ordinals() {
        assert_eq!(int_to_ordinal_words(1), "first");
        assert_eq!(int_to_ordinal_words(3), "third");
        assert_eq!(int_to_ordinal_words(20), "twentieth");
        assert_eq!(int_to_ordinal_words(21), "twenty first");
        assert_eq!(normalize("the 3rd time"), "the third time");
    }

    #[test]
    fn years() {
        assert_eq!(year_to_words(1984), "nineteen eighty four");
        assert_eq!(year_to_words(2007), "two thousand seven");
        assert_eq!(year_to_words(1900), "nineteen hundred");
        assert_eq!(year_to_words(2020), "twenty twenty");
        assert_eq!(year_to_words(1805), "eighteen oh five");
        assert_eq!(normalize("born in 1984."), "born in nineteen eighty four.");
    }

    #[test]
    fn currency() {
        assert_eq!(
            normalize("It cost $5.99 then."),
            "It cost five dollars and ninety nine cents then."
        );
        assert_eq!(normalize("a £1 coin"), "a one pound coin");
        assert_eq!(
            normalize("worth $1,000,000 easily"),
            "worth one million dollars easily"
        );
    }

    #[test]
    fn percent_and_decimal() {
        assert_eq!(normalize("42% done"), "forty two percent done");
        assert_eq!(normalize("pi is 3.14"), "pi is three point one four");
    }

    #[test]
    fn comma_grouped_integers() {
        assert_eq!(
            normalize("about 1,234 pages"),
            "about one thousand two hundred thirty four pages"
        );
    }

    #[test]
    fn chapter_romans() {
        assert_eq!(normalize("Chapter XIV"), "Chapter fourteen");
        assert_eq!(normalize("Part III begins"), "Part three begins");
        // A bare pronoun "I" must survive.
        assert_eq!(normalize("Then I left."), "Then I left.");
    }

    #[test]
    fn abbreviations() {
        assert_eq!(normalize("Dr. Watson smiled."), "Doctor Watson smiled.");
        assert_eq!(
            normalize("Mr. Darcy and Mrs. Bennet"),
            "Mister Darcy and Missus Bennet"
        );
        assert_eq!(
            normalize("cats, dogs, etc. and more"),
            "cats, dogs, et cetera and more"
        );
    }

    #[test]
    fn plain_text_untouched() {
        let s = "A quiet morning, nothing unusual at all.";
        assert_eq!(normalize(s), s);
    }

    /// THE "weird noise for symbols" GUARD. SentencePiece has byte fallback, so
    /// exotic characters never become UNK — the model vocalizes their raw bytes as
    /// garbled noise. Anything unpronounceable must be gone before synthesis.
    #[test]
    fn unspeakable_symbols_are_removed() {
        // CJK, Cyrillic, Greek, emoji, box-drawing: dropped entirely.
        for (input, banned) in [
            ("The room was 静か and cold.", '静'),
            ("A door, дверь, opened.", 'д'),
            ("The α particle moved.", 'α'),
            ("Nice work 🎉 today.", '🎉'),
            ("A ┌ box ┐ here.", '┌'),
        ] {
            let out = normalize(input);
            assert!(
                !out.contains(banned),
                "{banned:?} should be stripped from {out:?}"
            );
            assert!(out.is_ascii(), "output must be speakable ASCII: {out:?}");
        }
    }

    /// Symbols a narrator WOULD voice must become words, not vanish.
    #[test]
    fn spoken_symbols_become_words() {
        assert!(normalize("Tom & Jerry").contains("and"));
        assert!(normalize("3 + 4").contains("plus"));
        assert!(normalize("x = y").contains("equals"));
        assert!(normalize("© 2026").contains("copyright"));
        assert!(normalize("See § 12").contains("section"));
        assert!(normalize("Half: ½ cup").contains("one half"));
    }

    /// Accented Latin words must READ, not be dropped or spelled byte-wise.
    #[test]
    fn accents_fold_to_base_letters() {
        assert_eq!(normalize("café"), "cafe");
        assert_eq!(normalize("naïve"), "naive");
        assert_eq!(normalize("Zoë"), "Zoe");
        assert_eq!(normalize("Señor"), "Senor");
        // A whole accented phrase stays intelligible.
        let out = normalize("The café near Málaga was fantastic.");
        assert_eq!(out, "The cafe near Malaga was fantastic.");
    }

    /// Typographic punctuation must map to forms the model renders prosodically,
    /// and must NOT be dropped (that would lose the pause).
    #[test]
    fn typographic_punctuation_is_preserved_as_ascii() {
        assert_eq!(normalize("\u{201C}Stop,\u{201D} she said."), "\"Stop,\" she said.");
        assert_eq!(normalize("it\u{2019}s fine"), "it's fine");
        // EM DASH BECOMES A COMMA, not a hyphen.
        //
        // This assertion previously required a hyphen, justified as "a clause break
        // the gap logic recognizes" — which was false. Nothing recognized it: the
        // model reads straight through a hyphen (it joins compounds), so every dash
        // boundary was silently erased and dash-joined clauses ran together. A comma
        // is what actually produces the pause the dash marks.
        assert_eq!(normalize("wait\u{2014}no"), "wait, no");
        // A MINUS sign is arithmetic, not punctuation, so it still folds to '-'.
        assert!(normalize("5 \u{2212} 3 apples").contains('-'));
        assert!(normalize("well\u{2026}").contains("..."));
    }

    /// Units and measures are consumed BEFORE the sanitizer, so the degree sign
    /// and percent still read as full words rather than the generic fallbacks.
    #[test]
    fn units_still_win_over_the_generic_symbol_pass() {
        assert_eq!(
            normalize("it was 98.6\u{00B0}F outside"),
            "it was ninety eight point six degrees Fahrenheit outside"
        );
    }

    #[test]
    fn monarch_romans_are_ordinals() {
        assert_eq!(normalize("Henry VIII had six wives."), "Henry the eighth had six wives.");
        assert_eq!(normalize("under Elizabeth II"), "under Elizabeth the second");
        assert_eq!(normalize("Pope Leo XIII wrote"), "Pope Leo the thirteenth wrote");
    }

    #[test]
    fn non_monarch_romans_are_cardinals() {
        assert_eq!(normalize("during World War II"), "during World War two");
        assert_eq!(normalize("Rocky III was louder"), "Rocky three was louder");
        // Bare "I" is never touched ("Sarah I said" is dialogue).
        assert_eq!(normalize("Sarah I said nothing."), "Sarah I said nothing.");
    }

    #[test]
    fn times() {
        assert_eq!(normalize("at 3:30 pm sharp"), "at three thirty p m sharp");
        assert_eq!(normalize("It was 12:05."), "It was twelve oh five.");
        assert_eq!(normalize("the 9:00 train"), "the nine o'clock train");
    }

    #[test]
    fn year_ranges_and_decades() {
        assert_eq!(
            normalize("the war of 1914-1918 ended"),
            "the war of nineteen fourteen to nineteen eighteen ended"
        );
        assert_eq!(
            normalize("from 1914\u{2013}18,"),
            "from nineteen fourteen to nineteen eighteen,"
        );
        assert_eq!(normalize("in the 1990s music"), "in the nineteen nineties music");
        assert_eq!(normalize("back in the '80s"), "back in the eighties");
        assert_eq!(normalize("the 1800s were long"), "the eighteen hundreds were long");
    }

    #[test]
    fn measures() {
        assert_eq!(normalize("ran 5 km today"), "ran five kilometers today");
        assert_eq!(normalize("it was 98.6°F outside"), "it was ninety eight point six degrees Fahrenheit outside");
        assert_eq!(normalize("add 1 kg of flour"), "add one kilogram of flour");
        // Ambiguous unit-words untouched: "5 in" / "3 m".
        assert_eq!(normalize("5 in the morning"), "five in the morning");
    }

    #[test]
    fn fractions_and_ranges() {
        assert_eq!(normalize("waited 2 1/2 hours"), "waited two and a half hours");
        assert_eq!(normalize("about 3/4 done"), "about three quarters done");
        assert_eq!(normalize("added ½ cup"), "added one half cup");
        assert_eq!(normalize("pages 10-20 cover it"), "pages ten to twenty cover it");
        // 24/7 idiom and improper fractions stay numeric words, not fractions.
        assert!(!normalize("open 24/7 now").contains("sevenths"));
    }

    /// REGRESSION: "ONE" was spoken "oh-nee".
    ///
    /// Uppercase spellings are rare in the model's training text, so an all-caps
    /// word came out as a guess at its letter shapes. Books put their headings
    /// and their shouting in caps, so this hit the first line of many chapters.
    #[test]
    fn shout_caps_read_as_words() {
        assert_eq!(normalize("PART ONE"), "Part one");
        assert_eq!(normalize("CHAPTER TWO"), "Chapter two");
        assert_eq!(normalize("PART ONE: THE FALL"), "Part one: The fall");
        assert_eq!(normalize("THE END"), "The end");
        assert_eq!(normalize("\"STOP!\" she cried."), "\"Stop!\" she cried.");
        assert_eq!(normalize("I said NEVER again."), "I said never again.");
        assert_eq!(normalize("GET OUT NOW!"), "Get out now!");
        assert_eq!(normalize("DON'T MOVE."), "Don't move.");
    }

    /// ...while initialisms keep their capitals: there the letters ARE the
    /// pronunciation, so softening them would be a NEW mispronunciation.
    #[test]
    fn initialisms_keep_their_capitals() {
        for s in [
            "He watched TV all evening.",
            "The FBI arrived first.",
            "She flew to the USA.",
            "A BBC broadcast at noon.",
            "His ID was missing.",
            "The CIA denied it.",
        ] {
            assert_eq!(normalize(s), s, "initialism softened in {s:?}");
        }
    }

    /// The caps pass must not disturb the passes around it: romans still resolve
    /// (they run first), and the later tables still see their expected casing.
    #[test]
    fn shout_caps_cooperates_with_the_other_passes() {
        assert_eq!(normalize("CHAPTER XIV"), "Chapter fourteen");
        assert_eq!(normalize("PART III BEGINS"), "Part three begins");
        assert_eq!(normalize("DR. WATSON smiled."), "Doctor Watson smiled.");
        assert_eq!(normalize("ST. PAUL waited."), "Saint Paul waited.");
        assert_eq!(normalize("HE RAN 5 MILES TODAY"), "He ran five miles today");
        // Idempotent: normalizing already-normalized text changes nothing.
        let once = normalize("PART ONE: THE FALL");
        assert_eq!(normalize(&once), once);
    }

    #[test]
    fn homograph_read_past_tense() {
        assert_eq!(
            disambiguate_homographs("She had read the letter twice."),
            "She had red the letter twice."
        );
        assert_eq!(
            disambiguate_homographs("I have already read it."),
            "I have already red it."
        );
        // Present tense untouched.
        assert_eq!(
            disambiguate_homographs("I like to read at night."),
            "I like to read at night."
        );
    }

    #[test]
    fn homograph_lead_metal() {
        assert_eq!(
            disambiguate_homographs("a lead pipe in the study"),
            "a led pipe in the study"
        );
        // The verb "lead" untouched.
        assert_eq!(
            disambiguate_homographs("He will lead the team."),
            "He will lead the team."
        );
    }

    #[test]
    fn homograph_tear_wind_bow_bass() {
        assert_eq!(
            disambiguate_homographs("Don't tear up the note."),
            "Don't tare up the note."
        );
        assert_eq!(
            disambiguate_homographs("He began to wind up the clock."),
            "He began to wined up the clock."
        );
        assert_eq!(
            disambiguate_homographs("She took a bow."),
            "She took a bough."
        );
        assert_eq!(
            disambiguate_homographs("The bass player waited."),
            "The base player waited."
        );
        // Weather "wind" and crying "tears" untouched.
        assert_eq!(
            disambiguate_homographs("The wind howled; tears fell."),
            "The wind howled; tears fell."
        );
    }
}

#[cfg(test)]
mod abbrev_word_boundary {
    use super::*;

    /// REGRESSION: "chest." was spoken as "chestablished".
    ///
    /// PLAIN_ABBREVS was applied with a bare `str::replace`, so "est." matched
    /// inside ordinary words. It corrupted 11 common ones — any sentence ending in
    /// chest, request, honest, modest, harvest, interest, forest, guest, nearest,
    /// largest or suggest was mispronounced.
    #[test]
    fn abbreviations_do_not_fire_inside_words() {
        for w in [
            "chest", "request", "honest", "modest", "harvest", "interest", "forest",
            "guest", "nearest", "largest", "suggest",
        ] {
            let input = format!("against my {w}.");
            let out = normalize(&input);
            assert!(
                out.contains(w) && !out.contains("established"),
                "{input:?} was corrupted to {out:?}"
            );
        }
        assert_eq!(normalize("the department."), "the department.");
        assert!(!normalize("a tempest.").contains("et cetera"));
    }

    /// ...while a REAL abbreviation still expands, including sentence-initial.
    #[test]
    fn real_abbreviations_still_expand() {
        assert!(normalize("the company was est. in 1900").contains("established"));
        assert!(normalize("Est. 1897").contains("established"));
        assert!(normalize("cats, dogs, etc.").contains("et cetera"));
        assert!(normalize("Real vs. fake").contains("versus"));
        assert!(normalize("the govt. said").contains("government"));
    }
}

#[cfg(test)]
mod quote_probe {
    use super::*;
    /// Reported: weird noise when a straight double quote is present.
    #[test]
    fn show_quote_handling() {
        let cases: &[&str] = &[
            "\"Stop,\" she said.",
            "He said \"hello\" and left.",
            "She whispered, \"Don't.\"",
            "A lone \" quote.",
            "\"\"",
            "He said \"\" nothing.",
            "The 6\" pipe.",
            "It is 5'9\" tall.",
            "\"Open the door,\" he said, \"before it's too late.\"",
        ];
        for c in cases {
            println!("IN  {:?}\nOUT {:?}\n", c, normalize(c));
        }
    }
}

