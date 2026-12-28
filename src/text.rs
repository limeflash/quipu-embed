//! What the core reads in words: matching, sentences, direct requests and secrets.

use std::ops::Range;

use crate::Reason;

struct Word {
    /// Lowercase, with ё as е.
    text: String,
    start: usize,
    end: usize,
}

/// The runs of letters and digits, each with its place in the text.
fn words(text: &str) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut open = false;
    for (at, original) in text.char_indices() {
        for c in original.to_lowercase() {
            if !c.is_alphanumeric() {
                open = false;
                continue;
            }
            if !open {
                words.push(Word {
                    text: String::new(),
                    start: at,
                    end: at,
                });
                open = true;
            }
            if let Some(word) = words.last_mut() {
                word.text.push(if c == 'ё' { 'е' } else { c });
                word.end = at + original.len_utf8();
            }
        }
    }
    words
}

/// The text for matching: its words, lowercase, with single spaces between.
pub fn flatten(text: &str) -> String {
    let words: Vec<String> = words(text).into_iter().map(|word| word.text).collect();
    words.join(" ")
}

/// 64-bit FNV-1a in hex over the flattened text.
pub fn fingerprint(text: &str) -> String {
    let hash = flatten(text)
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    (0..16)
        .rev()
        .filter_map(|place| char::from_digit((hash >> (place * 4)) as u32 & 15, 16))
        .collect()
}

/// Runs of whitespace and control characters become one space.
pub fn one_line(text: &str) -> String {
    let parts: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|part| !part.is_empty())
        .collect();
    parts.join(" ")
}

/// The text of a note as it is kept, or why it cannot be one.
pub fn note_text(raw: &str, limit: usize) -> Result<String, Reason> {
    let text = one_line(raw);
    if text.is_empty() {
        Err("text")
    } else if text.chars().count() > limit {
        Err("long")
    } else if secret(&text) {
        Err("secret")
    } else {
        Ok(text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Asked {
    Remember,
    Forget,
}

impl Asked {
    pub fn name(self) -> &'static str {
        match self {
            Asked::Remember => "remember",
            Asked::Forget => "forget",
        }
    }
}

struct Sentence<'a> {
    span: Range<usize>,
    /// The direct request it starts with, and what is left of it without the request.
    request: Option<(Asked, &'a str)>,
}

/// A message of the person, cut into sentences.
pub struct Message<'a> {
    text: &'a str,
    sentences: Vec<Sentence<'a>>,
}

impl<'a> Message<'a> {
    pub fn new(text: &'a str) -> Message<'a> {
        let mut sentences = Vec::new();
        let mut start = 0;
        for (at, c) in text.char_indices() {
            let end = at + c.len_utf8();
            // The dot in "1.5" or "kino.example" ends nothing.
            let border = c == '\n'
                || matches!(c, '.' | '!' | '?' | '…')
                    && text[end..].chars().next().is_none_or(char::is_whitespace);
            if border || end == text.len() {
                sentences.push(Sentence {
                    span: start..end,
                    request: request(text[start..end].trim()),
                });
                start = end;
            }
        }
        Message { text, sentences }
    }

    /// The first direct request of the message.
    pub fn asked(&self) -> Option<Asked> {
        let request = self.sentences.iter().find_map(|sentence| sentence.request);
        request.map(|(asked, _)| asked)
    }

    pub fn has_request(&self, kind: Asked) -> bool {
        self.sentences
            .iter()
            .any(|sentence| sentence.request.is_some_and(|(asked, _)| asked == kind))
    }

    /// The first sentence that asks to remember: its number and the sentence without the request.
    pub fn to_remember(&self) -> Option<(usize, &'a str)> {
        self.sentences
            .iter()
            .enumerate()
            .find_map(|(number, sentence)| match sentence.request {
                Some((Asked::Remember, rest)) => Some((number, rest)),
                _ => None,
            })
    }

    /// Every place where the quote stands, as the numbers of its first and last sentence.
    pub fn find(&self, quote: &str) -> Vec<(usize, usize)> {
        let wanted = words(quote);
        if wanted.is_empty() {
            return Vec::new();
        }
        let sentence_at = |at: usize| {
            self.sentences
                .partition_point(|sentence| sentence.span.end <= at)
        };
        words(self.text)
            .windows(wanted.len())
            .filter(|window| {
                let mut pairs = window.iter().zip(&wanted);
                pairs.all(|(word, other)| word.text == other.text)
            })
            .map(|window| {
                let first = window[0].start;
                let last = window[window.len() - 1].start;
                (sentence_at(first), sentence_at(last))
            })
            .collect()
    }

    /// The whole sentences from `first` to `last`, so that a "not" before a quote is not lost.
    pub fn widened(&self, (first, last): (usize, usize)) -> &'a str {
        self.text[self.sentences[first].span.start..self.sentences[last].span.end].trim()
    }

    /// Whether one of these sentences asks to forget: nothing is added from it.
    pub fn asks_to_forget(&self, (first, last): (usize, usize)) -> bool {
        self.sentences[first..=last]
            .iter()
            .any(|sentence| matches!(sentence.request, Some((Asked::Forget, _))))
    }
}

/// The first word and what follows it.
fn first_word(text: &str) -> (&str, &str) {
    let text = text.trim_start_matches(|c: char| !c.is_alphanumeric());
    let end = text.find(|c: char| !c.is_alphanumeric());
    text.split_at(end.unwrap_or(text.len()))
}

/// A direct imperative at the start of a sentence that is not a question.
fn request(sentence: &str) -> Option<(Asked, &str)> {
    let mut closing = sentence.chars().rev().take_while(|c| !c.is_alphanumeric());
    if closing.any(|c| c == '?') {
        return None;
    }
    let (mut word, mut rest) = first_word(sentence);
    if matches!(flatten(word).as_str(), "please" | "пожалуйста") {
        (word, rest) = first_word(rest);
    }
    let asked = match flatten(word).as_str() {
        "remember" | "запомни" | "запомните" => Asked::Remember,
        "forget" | "забудь" | "забудьте" => Asked::Forget,
        _ => return None,
    };
    Some((asked, without_opening(rest)))
}

fn separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, ',' | ':' | ';' | '.' | '!' | '…' | '-' | '–' | '—')
}

/// ", что я люблю драмы." becomes "я люблю драмы".
fn without_opening(rest: &str) -> &str {
    let mut rest = rest.trim_start_matches(separator);
    for opening in [["please", "пожалуйста"], ["that", "что"]] {
        let (word, after) = first_word(rest);
        // Not "that's" and not "что-то".
        let alone = after
            .chars()
            .next()
            .is_none_or(|c| c != '-' && separator(c));
        if alone && rest.starts_with(word) && opening.contains(&flatten(word).as_str()) {
            rest = after.trim_start_matches(separator);
        }
    }
    rest.trim_end_matches(separator)
}

/// Whether the text looks like a key, a password or a card number.
pub fn secret(text: &str) -> bool {
    text.contains("-----BEGIN") || has_key(text) || has_password(text) || has_card(text)
}

fn key_character(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

/// A known key: the prefix at the start of a word, in its own case, with a long enough tail.
fn has_key(text: &str) -> bool {
    const PREFIXES: [(&str, usize); 5] = [
        ("sk-", 16),
        ("ghp_", 16),
        ("github_pat_", 20),
        ("AKIA", 12),
        ("AIza", 20),
    ];
    let long = |tail: &str, least| tail.chars().take_while(|c| key_character(*c)).count() >= least;
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .any(|word| {
            let word = word.trim_matches(['-', '_', '.']);
            let known = PREFIXES.iter().any(|(prefix, least)| {
                word.strip_prefix(prefix)
                    .is_some_and(|tail| long(tail, *least))
            });
            // Slack: xoxb-, xoxp- and the like.
            let slack = word.strip_prefix("xox").is_some_and(|tail| {
                let mut tail = tail.chars();
                tail.next().is_some_and(|c| c.is_ascii_lowercase())
                    && tail.next() == Some('-')
                    && long(tail.as_str(), 10)
            });
            // A JSON Web Token: three parts, the first one an encoded `{"`.
            let web_token = word.starts_with("eyJ")
                && word.split('.').count() == 3
                && word
                    .split('.')
                    .all(|part| !part.is_empty() && part.chars().all(key_character));
            known || slack || web_token
        })
}

/// The word for a password, a key, a token or a PIN, in any of its forms.
fn names_a_secret(word: &str) -> bool {
    const ENGLISH: [&str; 5] = ["password", "passcode", "key", "token", "pin"];
    // Stems with their endings: a bare prefix would take "пинг-понг" for a PIN.
    const RUSSIAN: [(&str, &str); 5] = [
        ("парол", "ь я ю ем е и ей ям ями ях"),
        ("ключ", "а у ом ем е и ей ам ами ах"),
        ("токен", "а у ом е ы ов ам ами ах"),
        ("пин", "а у ом е ы ов"),
        ("пинкод", "а у ом е ы ов"),
    ];
    let word = flatten(word);
    ENGLISH.contains(&word.as_str())
        || RUSSIAN.iter().any(|(stem, endings)| {
            word.strip_prefix(stem).is_some_and(|ending| {
                // Some stems are words by themselves.
                ending.is_empty() || endings.split(' ').any(|known| known == ending)
            })
        })
}

/// A long run of letters and digits, or a secret's name followed closely by something with a digit.
fn has_password(text: &str) -> bool {
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let has_digit = |word: &&str| word.chars().any(|c| c.is_ascii_digit());
    words.iter().enumerate().any(|(at, word)| {
        let mixed =
            word.chars().count() >= 20 && has_digit(word) && word.chars().any(char::is_alphabetic);
        mixed || names_a_secret(word) && words[at + 1..].iter().take(3).any(has_digit)
    })
}

/// 13 to 19 digits, spaces and dashes allowed, that pass the Luhn check.
fn has_card(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_digit() || c == ' ' || c == '-'))
        .any(|run| {
            let digits: Vec<u32> = run.chars().filter_map(|c| c.to_digit(10)).collect();
            let sum: u32 = digits
                .iter()
                .rev()
                .enumerate()
                .map(|(place, digit)| match place % 2 {
                    0 => *digit,
                    _ if *digit > 4 => digit * 2 - 9,
                    _ => digit * 2,
                })
                .sum();
            (13..=19).contains(&digits.len()) && sum.is_multiple_of(10)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widened(message: &str, quote: &str) -> Option<String> {
        let message = Message::new(message);
        let place = message.find(quote).first().copied()?;
        Some(message.widened(place).to_owned())
    }

    fn requested(sentence: &str) -> Option<(Asked, String)> {
        let request = request(sentence)?;
        Some((request.0, request.1.to_owned()))
    }

    #[test]
    fn matching_ignores_case_punctuation_and_yo() {
        assert_eq!(flatten(" Ёж —  любит\nКИНО! "), "еж любит кино");
        assert_eq!(fingerprint("Ёж, любит кино"), fingerprint("еж любит КИНО!"));
        assert_eq!(fingerprint(""), "cbf29ce484222325");
        assert_eq!(fingerprint("a"), "af63dc4c8601ec8c");
    }

    #[test]
    fn a_quote_matches_whole_words_and_takes_whole_sentences() {
        let message = "Нет, я не люблю кино. Но читаю книги!";
        assert_eq!(widened(message, "кино").unwrap(), "Нет, я не люблю кино.");
        assert_eq!(widened(message, "люблю кино, но читаю").unwrap(), message);
        assert_eq!(widened("Кинотеатр рядом", "кино"), None);
        assert_eq!(widened(message, "!?"), None);
        assert_eq!(
            widened("İstanbul films", "İstanbul").unwrap(),
            "İstanbul films"
        );
    }

    #[test]
    fn a_dot_inside_a_word_or_a_number_ends_no_sentence() {
        let message = "Фильмы длиннее 1.5 часов я не смотрю. Сайт kino.example мне нравится";
        assert_eq!(
            widened(message, "часов").unwrap(),
            "Фильмы длиннее 1.5 часов я не смотрю."
        );
        assert_eq!(
            widened(message, "нравится").unwrap(),
            "Сайт kino.example мне нравится"
        );
    }

    #[test]
    fn direct_requests_in_two_languages() {
        for (sentence, asked, rest) in [
            (
                "Remember that I read poetry.",
                Asked::Remember,
                "I read poetry",
            ),
            ("please, remember: no horror", Asked::Remember, "no horror"),
            (
                "Запомни, что я люблю драмы!",
                Asked::Remember,
                "я люблю драмы",
            ),
            ("Пожалуйста, запомните книги", Asked::Remember, "книги"),
            (
                "Запомни, пожалуйста, что сервер в кладовке",
                Asked::Remember,
                "сервер в кладовке",
            ),
            ("(Remember, books!", Asked::Remember, "books"),
            (
                "Remember: that's my rule",
                Asked::Remember,
                "that's my rule",
            ),
            (
                "Запомни что-нибудь весёлое",
                Asked::Remember,
                "что-нибудь весёлое",
            ),
            ("Забудь про комедии.", Asked::Forget, "про комедии"),
            ("Please forget that.", Asked::Forget, ""),
            ("забудьте про сервер", Asked::Forget, "про сервер"),
        ] {
            let expected = Some((asked, rest.to_owned()));
            assert_eq!(requested(sentence), expected, "{sentence}");
        }
        for sentence in [
            "Remember that film?",
            "Remember that film?!",
            "Помнишь тот фильм",
            "Запомнил я это",
            "Не забудь про пятницу",
            "I remember it",
            "",
        ] {
            assert_eq!(requested(sentence), None, "{sentence}");
        }
    }

    #[test]
    fn secrets_are_seen() {
        for text in [
            "sk-exampleexample1234",
            "Мой: ghp_exampleexample1234",
            "github_pat_exampleexample_example1",
            "AKIAEXAMPLEKEY12",
            "xoxb-1234-abcdef",
            "AIzaExampleExampleExample",
            "eyJabc.def.ghi.",
            "-----BEGIN PRIVATE KEY-----",
            "a1b2c3d4e5f6g7h8i9j0",
            "password abc123",
            "пароль от роутера qwerty1",
            "ключи 4821",
            "токена abc9",
            "пин-код 1234",
            "пинкода 1234",
            "My PIN is 1234",
            "4111 1111 1111 1111",
            "карта 4111-1111-1111-1111.",
        ] {
            assert!(secret(text), "{text}");
        }
    }

    #[test]
    fn ordinary_notes_pass() {
        for text in [
            "Likes films set in Slovakia",
            "Prefers risk-free board games",
            "Watches films with Faiza",
            "Takes a ski-jumping-and-skating-broadcast",
            "Обсуждает task-трекеры",
            "Says akiaexamplekey1234 as a joke",
            "Akiane-Kramarik-style paintings",
            "sk-short",
            "eyJabc.example",
            "Играет в пинг-понг 2 раза в неделю",
            "Считает ключевыми первые 10 минут",
            "Gives new people 200 GB a month",
            "Watches films under 90 minutes",
            "4111 1111 1111 1112",
        ] {
            assert!(!secret(text), "{text}");
        }
    }

    #[test]
    fn a_note_text_is_one_line_within_the_limit() {
        assert_eq!(
            note_text(" Любит\r\n\tкино \u{0}", 20).unwrap(),
            "Любит кино"
        );
        assert_eq!(note_text(" \n ", 20), Err("text"));
        assert_eq!(note_text("Кино", 4).unwrap(), "Кино");
        assert_eq!(note_text("Кино!", 4), Err("long"));
        assert_eq!(note_text("пароль abc123", 400), Err("secret"));
    }
}
