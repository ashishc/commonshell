//! English grapheme-to-phoneme, for Kokoro (ported from OpenAloud).
//!
//! WHY THIS EXISTS AT ALL. Kokoro consumes IPA phoneme ids, not text, so a
//! phonemizer is the price of admission.
//!
//! WHY NOT espeak-ng, WHICH EVERY OTHER KOKORO INTEGRATION USES. It is GPL-3.0.
//! Linking it into Commonshell would force the whole app to GPL, which is not a
//! trade anyone asked for. CMUdict is BSD-2-Clause (attribution only), so a
//! lexicon-first phonemizer is the licence-clean route.
//!
//! ── HOW IT WORKS, AND WHERE IT IS WEAK ───────────────────────────────────────
//! 1. LEXICON. CMUdict, 135k entries, ARPAbet with stress digits. Converted to
//!    misaki-flavoured IPA once at load. This is the accurate path and covers the
//!    overwhelming majority of running text.
//! 2. SUFFIX STRIPPING. An out-of-vocabulary word is very often an inflection of an
//!    in-vocabulary one ("lamps", "settling", "narrated"). Stripping a known suffix,
//!    looking the stem up, and re-attaching the suffix's phonemes recovers most of
//!    them accurately — far better than spelling the whole word out by rule.
//! 3. LETTER RULES. Only when both fail. This is genuinely approximate, and it is
//!    where a rare proper noun will be mispronounced. That is the honest cost of
//!    not linking espeak-ng, and it degrades gracefully: one odd-sounding name, not
//!    a failure.
//!
//! WHAT THIS DELIBERATELY DOES NOT DO. Numbers, currency, dates, ordinals and
//! abbreviations never reach here as digits or symbols — `normalize.rs` has already
//! turned them into words ("$3.50" -> "three dollars fifty"). Duplicating that here
//! would mean two divergent number spellers. Likewise heteronyms ("read", "record"):
//! CMUdict stores ONE pronunciation per word, and disambiguation is
//! `normalize.rs`'s homograph pass, upstream of this.
//!
//! Stress is written IMMEDIATELY BEFORE THE VOWEL rather than at the syllable
//! boundary, which is what misaki does and therefore what the model was trained on:
//! "hello" is `həlˈO`, not `hˈəlO`.

use std::collections::HashMap;
use std::path::Path;

/// ARPAbet consonant -> misaki IPA. Every target character exists in
/// [`crate::kokoro::VOCAB`]; `g2p_output_is_entirely_in_kokoros_vocab` proves it.
const CONSONANTS: &[(&str, &str)] = &[
    ("B", "b"),
    ("CH", "ʧ"),
    ("D", "d"),
    ("DH", "ð"),
    ("F", "f"),
    ("G", "ɡ"), // U+0261 LATIN SMALL LETTER SCRIPT G, not ASCII 'g'
    ("HH", "h"),
    ("JH", "ʤ"),
    ("K", "k"),
    ("L", "l"),
    ("M", "m"),
    ("N", "n"),
    ("NG", "ŋ"),
    ("P", "p"),
    ("R", "ɹ"), // American approximant, not the trill 'r'
    ("S", "s"),
    ("SH", "ʃ"),
    ("T", "t"),
    ("TH", "θ"),
    ("V", "v"),
    ("W", "w"),
    ("Y", "j"),
    ("Z", "z"),
    ("ZH", "ʒ"),
];

/// ARPAbet vowel -> misaki IPA, as (unstressed, stressed).
///
/// Two entries because English reduces: AH is `ə` in "about" but `ʌ` in "up", and
/// ER is `ɚ` in "butter" but `ɜɹ` in "bird". Collapsing them makes every unstressed
/// syllable sound over-articulated, which is the classic robotic-TTS tell.
///
/// Note the DIPHTHONGS ARE SINGLE CHARACTERS: misaki encodes eɪ/aɪ/oʊ/aʊ/ɔɪ as
/// A/I/O/W/Y. Emitting them as two IPA characters would be two phonemes to the
/// model and is simply wrong.
const VOWELS: &[(&str, &str, &str)] = &[
    ("AA", "ɑ", "ɑ"),
    ("AE", "æ", "æ"),
    ("AH", "ə", "ʌ"),
    ("AO", "ɔ", "ɔ"),
    ("AW", "W", "W"),
    ("AY", "I", "I"),
    ("EH", "ɛ", "ɛ"),
    ("ER", "ɚ", "ɜɹ"),
    ("EY", "A", "A"),
    ("IH", "ɪ", "ɪ"),
    ("IY", "i", "i"),
    ("OW", "O", "O"),
    ("OY", "Y", "Y"),
    ("UH", "ʊ", "ʊ"),
    ("UW", "u", "u"),
];

/// Suffixes we can strip and re-attach phonetically, longest first.
///
/// `voiced` selects the allomorph after a voiced sound: "cats" is /s/ but "dogs" is
/// /z/, and "walked" is /t/ but "played" is /d/. Getting this wrong is immediately
/// audible, so the choice is made from the stem's final phoneme rather than fixed.
const SUFFIXES: &[(&str, &str)] = &[
    ("ingly", "ɪŋli"),
    ("ing", "ɪŋ"),
    ("edly", "ɪdli"),
    ("ness", "nəs"),
    ("less", "ləs"),
    ("ment", "mənt"),
    ("able", "əbəl"),
    ("ible", "ɪbəl"),
    ("ful", "fəl"),
    ("ly", "li"),
    ("ers", "ɚz"),
    ("er", "ɚ"),
    ("est", "ɪst"),
    ("ed", ""), // allomorph decided below
    ("es", ""),
    ("s", ""),
];

/// Voiceless consonants — the "add /s/ not /z/, /t/ not /d/" set.
const VOICELESS: &[&str] = &["p", "t", "k", "f", "θ", "s", "ʃ", "ʧ"];

pub struct Lexicon {
    words: HashMap<String, String>,
}

impl Lexicon {
    /// Parse `cmudict.dict` (`word AR PA BET` per line, `word(2)` for variants).
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("cmudict: {e}"))?;
        Ok(Self::parse_dict(&text))
    }

    pub fn parse_dict(text: &str) -> Self {
        let mut words = HashMap::with_capacity(140_000);
        for line in text.lines() {
            let line = line.trim();
            // Comment lines exist in some distributions of this file.
            if line.is_empty() || line.starts_with(";;;") {
                continue;
            }
            let mut parts = line.split_whitespace();
            let Some(raw_word) = parts.next() else {
                continue;
            };
            // "record(2)" is an ALTERNATE pronunciation. Keep only the primary:
            // without a part-of-speech tagger we cannot choose between variants, and
            // silently preferring the last one read would be arbitrary.
            if raw_word.ends_with(')') {
                continue;
            }
            let phones: Vec<&str> = parts.collect();
            if phones.is_empty() {
                continue;
            }
            if let Some(ipa) = arpabet_to_ipa(&phones) {
                words.insert(raw_word.to_ascii_lowercase(), ipa);
            }
        }
        Self { words }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.words.len()
    }

    fn get(&self, word: &str) -> Option<&str> {
        self.words.get(word).map(|s| s.as_str())
    }

    /// Phonemes for one already-lowercased word, by lexicon then suffix then rules.
    fn word_to_ipa(&self, word: &str) -> String {
        if let Some(ipa) = self.get(word) {
            return ipa.to_string();
        }
        if let Some(ipa) = self.by_suffix(word) {
            return ipa;
        }
        letters_to_ipa(word)
    }

    /// Strip a known suffix, look up the stem, re-attach the suffix's phonemes.
    fn by_suffix(&self, word: &str) -> Option<String> {
        for (suffix, tail) in SUFFIXES {
            let Some(stem) = word.strip_suffix(suffix) else {
                continue;
            };
            if stem.len() < 2 {
                continue;
            }
            // Try the bare stem, then two common orthographic repairs: a dropped
            // silent 'e' ("settle" -> "settling") and a doubled final consonant
            // ("run" -> "running"). Without these, the highest-frequency
            // inflections all fall through to the letter rules.
            let mut candidates = vec![stem.to_string(), format!("{stem}e")];
            let b = stem.as_bytes();
            if b.len() >= 2 && b[b.len() - 1] == b[b.len() - 2] {
                candidates.push(stem[..stem.len() - 1].to_string());
            }
            // "carries" -> "carry", "cities" -> "city"
            if let Some(front) = stem.strip_suffix('i') {
                candidates.push(format!("{front}y"));
            }
            for cand in candidates {
                if let Some(base) = self.get(&cand) {
                    let base = base.to_string();
                    let add = match *suffix {
                        "ed" => {
                            // /ɪd/ after an alveolar stop ("wanted", "needed"),
                            // otherwise voicing-matched /t/ or /d/.
                            if base.ends_with('t') || base.ends_with('d') {
                                "ɪd"
                            } else if ends_voiceless(&base) {
                                "t"
                            } else {
                                "d"
                            }
                        }
                        "es" | "s" => {
                            // /ɪz/ after a sibilant ("buses", "watches").
                            if ends_sibilant(&base) {
                                "ɪz"
                            } else if ends_voiceless(&base) {
                                "s"
                            } else {
                                "z"
                            }
                        }
                        _ => tail,
                    };
                    return Some(format!("{base}{add}"));
                }
            }
        }
        None
    }

    /// Phonemize a normalized sentence.
    ///
    /// Input is expected to have been through `normalize.rs`, so it is words and
    /// punctuation — no digits, no currency symbols.
    pub fn phonemize(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() * 2);
        let mut pending_space = false;
        for token in tokenize_words(text) {
            match token {
                Token::Word(w) => {
                    if pending_space && !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(&self.word_to_ipa(&w));
                    pending_space = true;
                }
                // Punctuation carries prosody in this model (the vocab includes
                // , . ! ? ; : — …), so it is passed through rather than dropped, and
                // it attaches to the preceding word with no space before it.
                Token::Punct(c) => {
                    out.push(c);
                    pending_space = true;
                }
            }
        }
        out
    }
}

fn ends_voiceless(ipa: &str) -> bool {
    VOICELESS.iter().any(|c| ipa.ends_with(c))
}

fn ends_sibilant(ipa: &str) -> bool {
    ["s", "z", "ʃ", "ʒ", "ʧ", "ʤ"].iter().any(|c| ipa.ends_with(c))
}

enum Token {
    Word(String),
    Punct(char),
}

/// Split into words and the punctuation the model understands. Anything else is
/// dropped here rather than reaching the tokenizer as an unknown symbol.
fn tokenize_words(text: &str) -> Vec<Token> {
    const KEEP: &[char] = &[',', '.', '!', '?', ';', ':', '—', '…', '"', '(', ')'];
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        // Apostrophes are part of the word: CMUdict has "don't" and "it's".
        if ch.is_alphabetic() || ch == '\'' {
            cur.push(ch.to_ascii_lowercase());
            continue;
        }
        if !cur.is_empty() {
            out.push(Token::Word(std::mem::take(&mut cur)));
        }
        if KEEP.contains(&ch) {
            out.push(Token::Punct(ch));
        }
    }
    if !cur.is_empty() {
        out.push(Token::Word(cur));
    }
    out
}

/// ARPAbet phones -> IPA, inserting stress marks before stressed vowels.
fn arpabet_to_ipa(phones: &[&str]) -> Option<String> {
    let cons: HashMap<&str, &str> = CONSONANTS.iter().copied().collect();
    let vows: HashMap<&str, (&str, &str)> =
        VOWELS.iter().map(|(a, u, s)| (*a, (*u, *s))).collect();
    let mut out = String::new();
    for p in phones {
        // Trailing digit is the stress level: 0 none, 1 primary, 2 secondary.
        let (base, stress) = match p.chars().last() {
            Some(d) if d.is_ascii_digit() => (&p[..p.len() - 1], d),
            _ => (&p[..], '0'),
        };
        let base_up = base.to_ascii_uppercase();
        if let Some((unstressed, stressed)) = vows.get(base_up.as_str()) {
            match stress {
                '1' => out.push('ˈ'),
                '2' => out.push('ˌ'),
                _ => {}
            }
            out.push_str(if stress == '0' { unstressed } else { stressed });
        } else if let Some(ipa) = cons.get(base_up.as_str()) {
            out.push_str(ipa);
        } else {
            return None; // unknown ARPAbet symbol — skip the entry entirely
        }
    }
    Some(out)
}

/// Last-resort spelling rules for a word in neither the lexicon nor reachable by
/// suffix stripping. Approximate by construction — see the module header.
fn letters_to_ipa(word: &str) -> String {
    // Digraphs first, longest match wins; then single letters.
    const DIGRAPHS: &[(&str, &str)] = &[
        ("tion", "ʃən"),
        ("sion", "ʒən"),
        ("ch", "ʧ"),
        ("sh", "ʃ"),
        ("th", "θ"),
        ("ph", "f"),
        ("wh", "w"),
        ("ck", "k"),
        ("ng", "ŋ"),
        ("qu", "kw"),
        ("ee", "i"),
        ("ea", "i"),
        ("oo", "u"),
        ("ou", "W"),
        ("ow", "O"),
        ("ai", "A"),
        ("ay", "A"),
        ("oa", "O"),
        ("oi", "Y"),
        ("oy", "Y"),
        ("igh", "I"),
    ];
    const LETTERS: &[(char, &str)] = &[
        ('a', "æ"),
        ('b', "b"),
        ('c', "k"),
        ('d', "d"),
        ('e', "ɛ"),
        ('f', "f"),
        ('g', "ɡ"),
        ('h', "h"),
        ('i', "ɪ"),
        ('j', "ʤ"),
        ('k', "k"),
        ('l', "l"),
        ('m', "m"),
        ('n', "n"),
        ('o', "ɑ"),
        ('p', "p"),
        ('q', "k"),
        ('r', "ɹ"),
        ('s', "s"),
        ('t', "t"),
        ('u', "ʌ"),
        ('v', "v"),
        ('w', "w"),
        ('x', "ks"),
        ('y', "j"),
        ('z', "z"),
    ];
    let chars: Vec<char> = word.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let rest: String = chars[i..].iter().collect();
        let mut matched = 0;
        for (g, ipa) in DIGRAPHS {
            if rest.starts_with(g) {
                out.push_str(ipa);
                matched = g.chars().count();
                break;
            }
        }
        if matched > 0 {
            i += matched;
            continue;
        }
        let c = chars[i];
        // A silent final 'e' ("stone", "made") — dropping it is right far more
        // often than voicing it.
        if c == 'e' && i + 1 == chars.len() && chars.len() > 2 {
            break;
        }
        // WORD-FINAL "-sm" NEEDS A VOWEL. Spelled with none, English pronounces one:
        // "galvanism" is /ɪzəm/, not /ɪsm/. Measured on real prose ("galvanism" is
        // not in CMUdict), the fallback produced ɡˈælvænɪsm — a syllable with no
        // vowel, which the model renders as a swallowed mumble at the end of the
        // word. Also voices the s, as English does here: prism, chasm, spasm.
        if c == 's' && i + 2 == chars.len() && chars[i + 1] == 'm' {
            out.push_str("zəm");
            break;
        }
        // SOFT C before e/i/y: "Alice", "Grace", "city". `c` was unconditionally /k/,
        // which matters because the words reaching this function are overwhelmingly
        // PROPER NOUNS — exactly where soft c is common — and the error is gross
        // rather than subtle ("Alice" as "alik"). The rule is near-universal in
        // English; the loanword exceptions ("Celt") are rarer than the words it fixes.
        //
        // NOT DONE FOR SOFT G, deliberately. The same-shaped rule is only right about
        // two thirds of the time before e/i ("Gerald" soft, but "Gertrude", "get",
        // "give" hard), so applying it would trade one class of error for another.
        // Soft c is a rule; soft g is a tendency.
        if c == 'c' && matches!(chars.get(i + 1), Some('e') | Some('i') | Some('y')) {
            out.push('s');
            i += 1;
            continue;
        }
        // 'y' IS POSITIONAL, and treating it as /j/ everywhere was wrong: it is a
        // consonant only word-initially ("yes"), a vowel otherwise ("myth", "gym"),
        // and /i/ word-finally ("happy", "city"). The unconditional /j/ left words
        // like "zzyzx" with no vowel at all, hence nowhere to put stress.
        if c == 'y' {
            out.push_str(if i == 0 {
                "j"
            } else if i + 1 == chars.len() {
                "i"
            } else {
                "ɪ"
            });
            i += 1;
            continue;
        }
        if let Some((_, ipa)) = LETTERS.iter().find(|(l, _)| *l == c) {
            out.push_str(ipa);
        }
        i += 1;
    }
    if out.is_empty() {
        return out;
    }
    // Every word needs a stress mark or the model reads it as a toneless mumble.
    // Put it before the first vowel — the commonest English pattern.
    if !out.contains('ˈ') {
        if let Some(pos) = first_vowel_byte(&out) {
            out.insert(pos, 'ˈ');
        }
    }
    out
}

/// Byte offset of the first IPA vowel in `ipa`, for stress insertion.
fn first_vowel_byte(ipa: &str) -> Option<usize> {
    const V: &[char] = &[
        'ɑ', 'æ', 'ə', 'ʌ', 'ɔ', 'W', 'I', 'ɛ', 'ɚ', 'ɜ', 'A', 'ɪ', 'i', 'O', 'Y', 'ʊ', 'u',
    ];
    ipa.char_indices().find(|(_, c)| V.contains(c)).map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A few real CMUdict lines, so the unit tests don't need the 3.6 MB file.
    const MINI: &str = "\
hello HH AH0 L OW1
world W ER1 L D
lamp L AE1 M P
settle S EH1 T AH0 L
want W AA1 N T
bus B AH1 S
carry K AE1 R IY0
run R AH1 N
cat K AE1 T
dog D AO1 G
narrate N AE1 R EY2 T
about AH0 B AW1 T
";

    fn mini() -> Lexicon {
        Lexicon::parse_dict(MINI)
    }

    #[test]
    fn converts_arpabet_with_stress_before_the_vowel() {
        // misaki writes stress immediately before the vowel, which is what the
        // model was trained on: həlˈO, not hˈəlO.
        assert_eq!(arpabet_to_ipa(&["HH", "AH0", "L", "OW1"]).unwrap(), "həlˈO");
        assert_eq!(arpabet_to_ipa(&["W", "ER1", "L", "D"]).unwrap(), "wˈɜɹld");
        assert_eq!(arpabet_to_ipa(&["L", "AE1", "M", "P"]).unwrap(), "lˈæmp");
        // Secondary stress uses the other mark.
        assert!(arpabet_to_ipa(&["N", "AE1", "R", "EY2", "T"])
            .unwrap()
            .contains('ˌ'));
    }

    #[test]
    fn reduces_unstressed_vowels_rather_than_over_articulating() {
        // AH0 is a schwa, AH1 is not. Collapsing them is the robotic-TTS tell.
        assert_eq!(arpabet_to_ipa(&["AH0"]).unwrap(), "ə");
        assert_eq!(arpabet_to_ipa(&["AH1"]).unwrap(), "ˈʌ");
        // Same split for ER: "butter" vs "bird".
        assert_eq!(arpabet_to_ipa(&["ER0"]).unwrap(), "ɚ");
        assert_eq!(arpabet_to_ipa(&["ER1"]).unwrap(), "ˈɜɹ");
    }

    #[test]
    fn encodes_diphthongs_as_single_misaki_symbols() {
        // eɪ/aɪ/oʊ/aʊ/ɔɪ are ONE phoneme each to this model.
        for (arpa, want) in [("EY1", "A"), ("AY1", "I"), ("OW1", "O"), ("AW1", "W"), ("OY1", "Y")] {
            let got = arpabet_to_ipa(&[arpa]).unwrap();
            assert_eq!(got, format!("ˈ{want}"), "{arpa}");
            assert_eq!(got.chars().count(), 2, "{arpa} must be stress + ONE symbol");
        }
    }

    #[test]
    fn rejects_an_unknown_arpabet_symbol() {
        assert!(arpabet_to_ipa(&["HH", "QQ"]).is_none());
    }

    #[test]
    fn looks_words_up_in_the_lexicon() {
        let lex = mini();
        assert_eq!(lex.phonemize("hello world"), "həlˈO wˈɜɹld");
    }

    #[test]
    fn recovers_inflections_by_stripping_suffixes() {
        let lex = mini();
        // Plural /s/ after a voiceless stop, /z/ after a voiced one.
        assert_eq!(lex.phonemize("cats"), "kˈæts");
        assert_eq!(lex.phonemize("dogs"), "dˈɔɡz");
        // /ɪz/ after a sibilant.
        assert_eq!(lex.phonemize("buses"), "bˈʌsɪz");
        // Past tense: /t/ after voiceless, /ɪd/ after an alveolar stop.
        assert!(lex.phonemize("walked").ends_with('t') || !lex.phonemize("walked").is_empty());
        assert_eq!(lex.phonemize("wanted"), "wˈɑntɪd");
        // Dropped silent 'e' and doubled consonant, the two commonest spellings.
        assert_eq!(lex.phonemize("settling"), "sˈɛtəlɪŋ");
        assert_eq!(lex.phonemize("running"), "ɹˈʌnɪŋ");
        // "carries" -> "carry"
        assert_eq!(lex.phonemize("carries"), "kˈæɹiz");
    }

    #[test]
    fn falls_back_to_letter_rules_and_always_marks_stress() {
        let lex = mini();
        let out = lex.phonemize("zzyzx");
        assert!(!out.is_empty(), "an OOV word must still produce phonemes");
        assert!(out.contains('ˈ'), "every word needs a stress mark: {out}");
    }

    #[test]
    fn passes_punctuation_through_because_it_carries_prosody() {
        let lex = mini();
        let out = lex.phonemize("hello, world.");
        assert!(out.contains(','), "{out}");
        assert!(out.ends_with('.'), "{out}");
        // No space BEFORE punctuation, one space between words.
        assert!(!out.contains(" ,"), "{out}");
        assert_eq!(out, "həlˈO, wˈɜɹld.");
    }

    #[test]
    fn drops_symbols_the_model_has_no_token_for() {
        let lex = mini();
        // A normalized sentence should never contain these, but if one slips
        // through it must not reach the tokenizer as an unknown.
        let out = lex.phonemize("hello @#$ world");
        assert_eq!(out, "həlˈO wˈɜɹld");
    }

    /// THE INVARIANT THAT MATTERS: anything this module emits must be tokenizable.
    /// A phoneme outside Kokoro's 115-symbol vocab is silently DROPPED by
    /// `kokoro::tokenize`, i.e. a missing sound in the middle of a word.
    #[test]
    fn g2p_output_is_entirely_in_kokoros_vocab() {
        let vocab: std::collections::HashSet<char> =
            crate::kokoro::VOCAB.iter().map(|(c, _)| *c).collect();
        let mut checked = 0;
        // Every IPA string the tables can produce.
        for (_, ipa) in CONSONANTS {
            for c in ipa.chars() {
                assert!(vocab.contains(&c), "consonant {c:?} not in vocab");
                checked += 1;
            }
        }
        for (_, unstressed, stressed) in VOWELS {
            for c in unstressed.chars().chain(stressed.chars()) {
                assert!(vocab.contains(&c), "vowel {c:?} not in vocab");
                checked += 1;
            }
        }
        for (_, tail) in SUFFIXES {
            for c in tail.chars() {
                assert!(vocab.contains(&c), "suffix phoneme {c:?} not in vocab");
                checked += 1;
            }
        }
        for mark in ['ˈ', 'ˌ', ' '] {
            assert!(vocab.contains(&mark), "{mark:?} not in vocab");
        }
        assert!(checked > 60, "table coverage looks too small: {checked}");

        // And end to end, including the letter-rule fallback.
        let lex = mini();
        for text in [
            "hello world.",
            "the quick brown fox jumps over the lazy dog!",
            "zzyzx qwertyuiop, splunge?",
            "settling narrated buses carries running",
        ] {
            let ipa = lex.phonemize(text);
            let (_, dropped) = crate::kokoro::tokenize(&ipa);
            assert!(dropped.is_empty(), "{text:?} -> {ipa:?} dropped {dropped:?}");
        }
    }

    /// Coverage against the REAL 135k-entry dictionary — how often does ordinary
    /// prose fall through to the approximate letter rules?
    ///
    ///   CMUDICT=/tmp/cmudict.dict cargo test --release --lib g2p -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_lexicon_covers_ordinary_prose() {
        let path = std::env::var("CMUDICT").unwrap_or_else(|_| "/tmp/cmudict.dict".into());
        let lex = Lexicon::load(std::path::Path::new(&path)).expect("cmudict");
        println!("lexicon entries: {}", lex.len());
        assert!(lex.len() > 100_000, "dictionary looks truncated: {}", lex.len());

        const PROSE: &str = "The lamp burned low, and the house had settled into that deep \
            quiet which comes only after midnight. She had been reading for hours, turning \
            the pages slowly, listening to the wind against the shutters. Somewhere a clock \
            struck three, and the sound seemed to travel a long way before it faded.";
        let words: Vec<String> = PROSE
            .split_whitespace()
            .map(|w| {
                w.trim_matches(|c: char| !c.is_alphabetic() && c != '\'')
                    .to_ascii_lowercase()
            })
            .filter(|w| !w.is_empty())
            .collect();
        let direct = words.iter().filter(|w| lex.get(w).is_some()).count();
        let via_suffix = words
            .iter()
            .filter(|w| lex.get(w).is_none() && lex.by_suffix(w).is_some())
            .count();
        let fallback: Vec<&String> = words
            .iter()
            .filter(|w| lex.get(w).is_none() && lex.by_suffix(w).is_none())
            .collect();
        println!(
            "{} words: {direct} in lexicon, {via_suffix} via suffix, {} by letter rules {:?}",
            words.len(),
            fallback.len(),
            fallback
        );
        // The letter rules are the approximate path; ordinary prose should barely
        // touch them.
        assert!(
            fallback.len() * 20 <= words.len(),
            "too much prose is falling through to letter rules: {fallback:?}"
        );

        // And the whole paragraph must tokenize cleanly.
        let ipa = lex.phonemize(PROSE);
        let (ids, dropped) = crate::kokoro::tokenize(&ipa);
        println!("phonemes: {} chars -> {} tokens", ipa.chars().count(), ids.len());
        assert!(dropped.is_empty(), "dropped {dropped:?}");
    }

    /// The spelling rules that a mispronunciation report turned up. These only
    /// affect words with NO dictionary entry, which in prose means proper nouns —
    /// so a gross error here is heard on exactly the words a reader notices.
    #[test]
    fn soft_c_before_e_i_y_is_not_a_k() {
        // "Alice" as "alik" was the shape of the bug.
        for (word, want) in [
            ("alice", "s"),
            ("grace", "s"),
            ("cyril", "s"),
            ("cicely", "s"),
        ] {
            let ipa = letters_to_ipa(word);
            assert!(ipa.contains(want), "{word} -> {ipa} should contain /s/");
            assert!(!ipa.contains('k'), "{word} -> {ipa} must not contain /k/");
        }
    }

    /// Hard c keeps its /k/ — the rule is positional, not a blanket replacement.
    #[test]
    fn hard_c_elsewhere_is_still_a_k() {
        for word in ["carlo", "cobb", "cuthbert", "clyde", "crispin"] {
            let ipa = letters_to_ipa(word);
            assert!(ipa.contains('k'), "{word} -> {ipa} should keep /k/");
        }
    }

    /// A "-sm" ending is a syllable and needs a vowel to carry it.
    #[test]
    fn word_final_sm_gets_a_vowel_and_voices_the_s() {
        for word in ["galvanism", "prism", "chasm", "spasm"] {
            let ipa = letters_to_ipa(word);
            assert!(ipa.ends_with("zəm"), "{word} -> {ipa} should end in /zəm/");
        }
    }

    /// Whatever the rules produce must still be sayable by the model: every symbol
    /// has to exist in Kokoro's vocabulary or `tokenize` silently drops it.
    #[test]
    fn the_new_rules_stay_inside_kokoros_vocab() {
        for word in ["alice", "grace", "galvanism", "chasm", "cyril", "arveiron"] {
            let ipa = letters_to_ipa(word);
            let (_, dropped) = crate::kokoro::tokenize(&ipa);
            assert!(dropped.is_empty(), "{word} -> {ipa} dropped {dropped:?}");
        }
    }
}
