//! Hunspell-compatible spell checking for the editor.
//!
//! The dictionary engine is [`spellbook`]; this module owns the pure parts:
//! decoding `.aff`/`.dic` files, tokenizing prose, skipping Markdown syntax,
//! and wrapping a dictionary with per-vault custom words. Filesystem discovery
//! and reads live in `painit-platform`, so everything here is testable
//! headlessly.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::RwLock;

use encoding_rs::{
    BIG5, EUC_JP, EUC_KR, Encoding, GB18030, ISO_8859_2, ISO_8859_3, ISO_8859_4, ISO_8859_5,
    ISO_8859_6, ISO_8859_7, ISO_8859_8, ISO_8859_10, ISO_8859_13, ISO_8859_14, ISO_8859_15,
    ISO_8859_16, KOI8_R, KOI8_U, SHIFT_JIS, UTF_8, WINDOWS_874, WINDOWS_1250, WINDOWS_1251,
    WINDOWS_1252, WINDOWS_1253, WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257,
    WINDOWS_1258,
};
use thiserror::Error;

/// One Hunspell dictionary available to the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictionaryInfo {
    /// Dictionary stem, such as `en_US`.
    pub id: String,
    /// Human-readable name, such as `English (United States)`.
    pub name: String,
}

/// The raw `.aff` and `.dic` bytes of one dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictionaryFiles {
    /// Contents of the `.aff` file.
    pub aff: Vec<u8>,
    /// Contents of the `.dic` file.
    pub dic: Vec<u8>,
}

/// Why a dictionary could not be loaded.
#[derive(Debug, Error)]
pub enum SpellcheckError {
    /// The `.aff` or `.dic` file is malformed.
    #[error("the dictionary could not be parsed: {0}")]
    Parse(String),
    /// No dictionary was supplied.
    #[error("no dictionary was supplied")]
    Empty,
}

/// A word found in prose, with its byte range in the scanned text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word<'a> {
    /// Byte range of the word.
    pub range: Range<usize>,
    /// The word as written.
    pub text: &'a str,
}

/// A misspelled word and its byte range in the source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Misspelling {
    /// The word as written.
    pub word: String,
    /// Byte range of the word in the source text.
    pub range: Range<usize>,
}

/// A loaded Hunspell dictionary plus the user's custom words.
pub struct SpellChecker {
    dictionaries: Vec<spellbook::Dictionary>,
    custom: RwLock<HashSet<String>>,
}

impl std::fmt::Debug for SpellChecker {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SpellChecker")
            .field("dictionaries", &self.dictionaries.len())
            .field(
                "custom_words",
                &self.custom.read().map_or(0, |custom| custom.len()),
            )
            .finish()
    }
}

impl SpellChecker {
    /// Builds a checker from one decoded `.aff` and `.dic` pair.
    ///
    /// # Errors
    ///
    /// Returns [`SpellcheckError::Parse`] when `spellbook` rejects the files.
    pub fn from_sources(
        aff: &str,
        dic: &str,
        custom_words: &[String],
    ) -> Result<Self, SpellcheckError> {
        let dictionary = spellbook::Dictionary::new(aff, dic)
            .map_err(|error| SpellcheckError::Parse(error.to_string()))?;
        Ok(Self {
            dictionaries: vec![dictionary],
            custom: RwLock::new(normalize_custom_words(custom_words)),
        })
    }

    /// Builds a checker from one or more raw dictionary file pairs.
    ///
    /// # Errors
    ///
    /// Returns [`SpellcheckError::Empty`] when `files` is empty and
    /// [`SpellcheckError::Parse`] when any dictionary is malformed.
    pub fn from_files(
        files: &[DictionaryFiles],
        custom_words: &[String],
    ) -> Result<Self, SpellcheckError> {
        if files.is_empty() {
            return Err(SpellcheckError::Empty);
        }
        let mut dictionaries = Vec::with_capacity(files.len());
        for file in files {
            let (aff, dic) = decode_dictionary(&file.aff, &file.dic);
            let dictionary = spellbook::Dictionary::new(&aff, &dic)
                .map_err(|error| SpellcheckError::Parse(error.to_string()))?;
            dictionaries.push(dictionary);
        }
        Ok(Self {
            dictionaries,
            custom: RwLock::new(normalize_custom_words(custom_words)),
        })
    }

    /// Whether `word` is spelled correctly in any loaded dictionary or the
    /// custom word list.
    #[must_use]
    pub fn check(&self, word: &str) -> bool {
        if word.is_empty() {
            return true;
        }
        if let Ok(custom) = self.custom.read()
            && !custom.is_empty()
        {
            let lower = word.to_lowercase();
            if custom.contains(&lower) {
                return true;
            }
        }
        self.dictionaries
            .iter()
            .any(|dictionary| dictionary.check(word))
    }

    /// Returns up to `limit` suggestions for `word`, deduplicated across
    /// dictionaries.
    ///
    /// N-gram suggestions are disabled so opening the context menu stays
    /// responsive; edit-distance suggestions are enough for the menu.
    #[must_use]
    pub fn suggest(&self, word: &str, limit: usize) -> Vec<String> {
        if limit == 0 || word.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for dictionary in &self.dictionaries {
            let mut suggestions = Vec::new();
            dictionary
                .suggester()
                .with_ngram_suggestions(false)
                .suggest(word, &mut suggestions);
            for suggestion in suggestions {
                if suggestion != word && !out.contains(&suggestion) {
                    out.push(suggestion);
                    if out.len() >= limit {
                        return out;
                    }
                }
            }
        }
        out
    }

    /// Adds a word to the in-memory custom word list.
    ///
    /// Returns whether the word was new. The caller persists it to the vault
    /// settings; this only makes it take effect immediately.
    pub fn add_word(&self, word: &str) -> bool {
        let normalized = word.trim().to_lowercase();
        if normalized.is_empty() {
            return false;
        }
        self.custom
            .write()
            .is_ok_and(|mut custom| custom.insert(normalized))
    }

    /// The custom words currently in effect, lowercased.
    #[must_use]
    pub fn custom_words(&self) -> Vec<String> {
        self.custom
            .read()
            .map(|custom| custom.iter().cloned().collect())
            .unwrap_or_default()
    }
}

/// Normalizes custom words for case-insensitive lookup.
fn normalize_custom_words(words: &[String]) -> HashSet<String> {
    words
        .iter()
        .map(|word| word.trim().to_lowercase())
        .filter(|word| !word.is_empty())
        .collect()
}

/// Decodes a Hunspell `.aff`/`.dic` pair to UTF-8.
///
/// The `.aff` file declares its encoding with `SET`; unknown or missing
/// declarations are read as UTF-8 and fall back to Windows-1252 when the
/// bytes are not valid UTF-8.
#[must_use]
pub fn decode_dictionary(aff: &[u8], dic: &[u8]) -> (String, String) {
    let declared = declared_encoding(aff);
    let encoding = declared.unwrap_or(UTF_8);
    if encoding == UTF_8 {
        let aff = decode_utf8_or_latin1(aff);
        let dic = decode_utf8_or_latin1(dic);
        return (aff, dic);
    }
    let aff = encoding.decode(aff).0.into_owned();
    let dic = encoding.decode(dic).0.into_owned();
    (aff, dic)
}

/// Reads the `SET` directive from the first lines of an `.aff` file.
fn declared_encoding(aff: &[u8]) -> Option<&'static Encoding> {
    let head = aff.get(..aff.len().min(4096)).unwrap_or(aff);
    for line in head.split(|byte| *byte == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(rest) = line.strip_prefix(b"SET ") else {
            continue;
        };
        let label = String::from_utf8_lossy(rest).trim().to_ascii_uppercase();
        if let Some(encoding) = encoding_for_label(&label) {
            return Some(encoding);
        }
    }
    None
}

/// Maps a Hunspell `SET` label to an `encoding_rs` encoding.
fn encoding_for_label(label: &str) -> Option<&'static Encoding> {
    let normalized = label.replace(['-', '_'], "");
    let encoding = match normalized.as_str() {
        "UTF8" => UTF_8,
        "ISO88591" | "LATIN1" => WINDOWS_1252,
        "ISO88592" => ISO_8859_2,
        "ISO88593" => ISO_8859_3,
        "ISO88594" => ISO_8859_4,
        "ISO88595" => ISO_8859_5,
        "ISO88596" => ISO_8859_6,
        "ISO88597" => ISO_8859_7,
        "ISO88598" => ISO_8859_8,
        "ISO88599" => WINDOWS_1254,
        "ISO885910" => ISO_8859_10,
        "ISO885911" => WINDOWS_874,
        "ISO885912" => WINDOWS_1252,
        "ISO885913" => ISO_8859_13,
        "ISO885914" => ISO_8859_14,
        "ISO885915" => ISO_8859_15,
        "ISO885916" => ISO_8859_16,
        "KOI8R" => KOI8_R,
        "KOI8U" => KOI8_U,
        "CP1250" | "WINDOWS1250" => WINDOWS_1250,
        "CP1251" | "WINDOWS1251" => WINDOWS_1251,
        "CP1252" | "WINDOWS1252" => WINDOWS_1252,
        "CP1253" | "WINDOWS1253" => WINDOWS_1253,
        "CP1254" | "WINDOWS1254" => WINDOWS_1254,
        "CP1255" | "WINDOWS1255" => WINDOWS_1255,
        "CP1256" | "WINDOWS1256" => WINDOWS_1256,
        "CP1257" | "WINDOWS1257" => WINDOWS_1257,
        "CP1258" | "WINDOWS1258" => WINDOWS_1258,
        "SHIFTJIS" | "SJIS" => SHIFT_JIS,
        "EUCJP" => EUC_JP,
        "GBK" | "GB2312" => GB18030,
        "GB18030" => GB18030,
        "BIG5" => BIG5,
        "EUCKR" => EUC_KR,
        _ => return None,
    };
    Some(encoding)
}

/// Decodes UTF-8, falling back to Windows-1252 for legacy dictionaries.
fn decode_utf8_or_latin1(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

/// Returns the words of `text` that are worth spell checking.
///
/// A word is a run of Unicode letters, with apostrophes allowed inside it.
/// Single-letter words, words touching digits, and words inside URLs are
/// skipped.
#[must_use]
pub fn words(text: &str) -> Vec<Word<'_>> {
    let mut out = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, character)) = chars.next() {
        if !character.is_alphabetic() {
            continue;
        }
        let mut end = start + character.len_utf8();
        while let Some(&(index, next)) = chars.peek() {
            if next.is_alphabetic() {
                end = index + next.len_utf8();
                chars.next();
                continue;
            }
            if matches!(next, '\'' | '\u{2019}')
                && text
                    .get(index + next.len_utf8()..)
                    .and_then(|rest| rest.chars().next())
                    .is_some_and(char::is_alphabetic)
            {
                end = index + next.len_utf8();
                chars.next();
                continue;
            }
            break;
        }
        let word = text.get(start..end).unwrap_or_default();
        if word.chars().count() < 2 {
            continue;
        }
        if touches_digit(text, start, end) || looks_like_url_word(text, start..end) {
            continue;
        }
        out.push(Word {
            range: start..end,
            text: word,
        });
    }
    out
}

/// Whether the character just before or after a word is a digit.
fn touches_digit(text: &str, start: usize, end: usize) -> bool {
    let before = text
        .get(..start)
        .and_then(|prefix| prefix.chars().next_back());
    let after = text.get(end..).and_then(|rest| rest.chars().next());
    before.is_some_and(|character| character.is_ascii_digit())
        || after.is_some_and(|character| character.is_ascii_digit())
}

/// Whether the token around a word looks like a URL or email address.
fn looks_like_url_word(text: &str, range: Range<usize>) -> bool {
    let mut start = range.start;
    let mut end = range.end;
    while let Some(character) = text
        .get(..start)
        .and_then(|prefix| prefix.chars().next_back())
        && is_url_character(character)
    {
        start -= character.len_utf8();
    }
    while let Some(character) = text.get(end..).and_then(|rest| rest.chars().next())
        && is_url_character(character)
    {
        end += character.len_utf8();
    }
    let token = text.get(start..end).unwrap_or_default();
    token.contains("://")
        || token.starts_with("www.")
        || (token.contains('@') && token.contains('.'))
}

fn is_url_character(character: char) -> bool {
    character.is_ascii_alphanumeric()
        || matches!(
            character,
            '.' | '_'
                | '~'
                | ':'
                | '/'
                | '?'
                | '#'
                | '@'
                | '!'
                | '$'
                | '&'
                | '\''
                | '('
                | ')'
                | '*'
                | '+'
                | ','
                | ';'
                | '='
                | '%'
                | '-'
        )
}

/// Finds the words of `text` that are misspelled and not inside `skip`.
#[must_use]
pub fn misspellings(text: &str, checker: &SpellChecker, skip: &[Range<usize>]) -> Vec<Misspelling> {
    words(text)
        .into_iter()
        .filter(|word| !overlaps_any(&word.range, skip))
        .filter(|word| !checker.check(word.text))
        .map(|word| Misspelling {
            word: word.text.to_owned(),
            range: word.range,
        })
        .collect()
}

/// Whether `range` overlaps any range in `ranges`.
fn overlaps_any(range: &Range<usize>, ranges: &[Range<usize>]) -> bool {
    ranges
        .iter()
        .any(|other| range.start < other.end && other.start < range.end)
}

/// Byte ranges of Markdown syntax that should not be spell checked.
///
/// This is for Source mode, where the raw Markdown is displayed. Live Preview
/// hides most of these markers and uses the preview styles instead.
#[must_use]
pub fn markdown_skip_ranges(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let rest = text.get(index..).unwrap_or_default();
        let Some(character) = rest.chars().next() else {
            break;
        };
        let next = index + character.len_utf8();
        match character {
            '`' => {
                let run = rest
                    .chars()
                    .take_while(|character| *character == '`')
                    .count();
                let marker = "`".repeat(run);
                if let Some(close) = rest.get(run..).and_then(|body| body.find(&marker)) {
                    let end = index + run + close + run;
                    ranges.push(index..end);
                    index = end;
                } else {
                    index = next;
                }
            }
            '$' => {
                let double = rest.starts_with("$$");
                let marker = if double { "$$" } else { "$" };
                let body_start = index + marker.len();
                if let Some(body) = text.get(body_start..)
                    && let Some(close) = find_math_close(body, marker)
                {
                    let end = body_start + close + marker.len();
                    ranges.push(index..end);
                    index = end;
                } else {
                    index = next;
                }
            }
            '<' => {
                if let Some(close) = rest.find('>') {
                    let inner = rest.get(1..close).unwrap_or_default();
                    let looks_like_tag = inner
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!'));
                    if looks_like_tag && !inner.contains('\n') {
                        let end = index + close + 1;
                        ranges.push(index..end);
                        index = end;
                        continue;
                    }
                }
                index = next;
            }
            '[' => {
                if rest.starts_with("[[")
                    && let Some(close) = rest.get(2..).and_then(|body| body.find("]]"))
                {
                    let end = index + 2 + close + 2;
                    ranges.push(index..end);
                    index = end;
                    continue;
                }
                index = next;
            }
            ']' => {
                if rest.starts_with("](")
                    && let Some(close) = find_paren_close(rest.get(2..).unwrap_or_default())
                {
                    let end = index + 2 + close + 1;
                    ranges.push(index..end);
                    index = end;
                    continue;
                }
                index = next;
            }
            '%' => {
                if rest.starts_with("%%")
                    && let Some(close) = rest.get(2..).and_then(|body| body.find("%%"))
                {
                    let end = index + 2 + close + 2;
                    ranges.push(index..end);
                    index = end;
                    continue;
                }
                index = next;
            }
            '#' => {
                let preceded_by_boundary = text
                    .get(..index)
                    .and_then(|prefix| prefix.chars().next_back())
                    .is_none_or(|previous| {
                        previous.is_whitespace() || previous.is_ascii_punctuation()
                    });
                let tag_len: usize = rest
                    .chars()
                    .skip(1)
                    .take_while(|character| {
                        character.is_alphanumeric() || matches!(character, '_' | '-' | '/')
                    })
                    .map(char::len_utf8)
                    .sum();
                if preceded_by_boundary && tag_len > 0 {
                    let end = index + 1 + tag_len;
                    ranges.push(index..end);
                    index = end;
                    continue;
                }
                index = next;
            }
            'h' if rest.starts_with("http://") || rest.starts_with("https://") => {
                let end = url_end(text, index);
                ranges.push(index..end);
                index = end;
            }
            'w' if rest.starts_with("www.") => {
                let end = url_end(text, index);
                ranges.push(index..end);
                index = end;
            }
            _ => index = next,
        }
    }
    ranges
}

/// Finds the closing `$` or `$$` of inline math, rejecting currency.
fn find_math_close(body: &str, marker: &str) -> Option<usize> {
    let mut search = 0;
    while let Some(found) = body.get(search..).and_then(|rest| rest.find(marker)) {
        let at = search + found;
        let before = body.get(..at).and_then(|prefix| prefix.chars().next_back());
        if before != Some('\\') {
            let content = body.get(..at).unwrap_or_default();
            if !content.is_empty()
                && !content.starts_with(char::is_whitespace)
                && !content.ends_with(char::is_whitespace)
            {
                return Some(at);
            }
        }
        search = at + marker.len();
    }
    None
}

/// Finds the closing `)` of a Markdown link target, allowing nested parens.
fn find_paren_close(body: &str) -> Option<usize> {
    let mut depth = 0_usize;
    for (index, character) in body.char_indices() {
        match character {
            '(' => depth = depth.saturating_add(1),
            ')' if depth == 0 => return Some(index),
            ')' => depth = depth.saturating_sub(1),
            '\n' => return None,
            _ => {}
        }
    }
    None
}

/// The end of a bare URL starting at `start`.
fn url_end(text: &str, start: usize) -> usize {
    let mut end = start;
    for (offset, character) in text.get(start..).unwrap_or_default().char_indices() {
        if character.is_whitespace() || matches!(character, ')' | ']' | '>' | '"' | '\'') {
            break;
        }
        end = start + offset + character.len_utf8();
    }
    end
}

/// A human-readable name for a dictionary id such as `en_US`.
#[must_use]
pub fn dictionary_name(id: &str) -> String {
    let normalized = id.replace('-', "_");
    let mut parts = normalized.split('_');
    let language = parts.next().unwrap_or_default();
    let region = parts.next();
    let Some(language_name) = language_name(language) else {
        return id.to_owned();
    };
    match region.and_then(region_name) {
        Some(region_name) => format!("{language_name} ({region_name})"),
        None => language_name.to_owned(),
    }
}

fn language_name(code: &str) -> Option<&'static str> {
    Some(match code.to_ascii_lowercase().as_str() {
        "af" => "Afrikaans",
        "sq" => "Albanian",
        "ar" => "Arabic",
        "hy" => "Armenian",
        "az" => "Azerbaijani",
        "eu" => "Basque",
        "be" => "Belarusian",
        "bn" => "Bengali",
        "bs" => "Bosnian",
        "bg" => "Bulgarian",
        "my" => "Burmese",
        "ca" => "Catalan",
        "zh" => "Chinese",
        "hr" => "Croatian",
        "cs" => "Czech",
        "da" => "Danish",
        "nl" => "Dutch",
        "en" => "English",
        "eo" => "Esperanto",
        "et" => "Estonian",
        "fo" => "Faroese",
        "fi" => "Finnish",
        "fr" => "French",
        "gl" => "Galician",
        "ka" => "Georgian",
        "de" => "German",
        "el" => "Greek",
        "gu" => "Gujarati",
        "he" => "Hebrew",
        "hi" => "Hindi",
        "hu" => "Hungarian",
        "is" => "Icelandic",
        "id" => "Indonesian",
        "ga" => "Irish",
        "it" => "Italian",
        "ja" => "Japanese",
        "kn" => "Kannada",
        "kk" => "Kazakh",
        "km" => "Khmer",
        "ko" => "Korean",
        "lo" => "Lao",
        "lv" => "Latvian",
        "lt" => "Lithuanian",
        "lb" => "Luxembourgish",
        "mk" => "Macedonian",
        "ms" => "Malay",
        "ml" => "Malayalam",
        "mt" => "Maltese",
        "mr" => "Marathi",
        "mn" => "Mongolian",
        "ne" => "Nepali",
        "nb" | "no" => "Norwegian Bokmål",
        "nn" => "Norwegian Nynorsk",
        "fa" => "Persian",
        "pl" => "Polish",
        "pt" => "Portuguese",
        "pa" => "Punjabi",
        "ro" => "Romanian",
        "ru" => "Russian",
        "sr" => "Serbian",
        "si" => "Sinhala",
        "sk" => "Slovak",
        "sl" => "Slovenian",
        "es" => "Spanish",
        "sw" => "Swahili",
        "sv" => "Swedish",
        "ta" => "Tamil",
        "te" => "Telugu",
        "th" => "Thai",
        "tr" => "Turkish",
        "uk" => "Ukrainian",
        "ur" => "Urdu",
        "uz" => "Uzbek",
        "vi" => "Vietnamese",
        "cy" => "Welsh",
        _ => return None,
    })
}

fn region_name(code: &str) -> Option<&'static str> {
    Some(match code.to_ascii_uppercase().as_str() {
        "AR" => "Argentina",
        "AU" => "Australia",
        "AT" => "Austria",
        "BD" => "Bangladesh",
        "BY" => "Belarus",
        "BE" => "Belgium",
        "BA" => "Bosnia and Herzegovina",
        "BR" => "Brazil",
        "BG" => "Bulgaria",
        "CA" => "Canada",
        "CN" => "China",
        "HR" => "Croatia",
        "CZ" => "Czechia",
        "DK" => "Denmark",
        "EE" => "Estonia",
        "FI" => "Finland",
        "FR" => "France",
        "GE" => "Georgia",
        "DE" => "Germany",
        "GR" => "Greece",
        "HU" => "Hungary",
        "IS" => "Iceland",
        "IN" => "India",
        "ID" => "Indonesia",
        "IR" => "Iran",
        "IE" => "Ireland",
        "IL" => "Israel",
        "IT" => "Italy",
        "JP" => "Japan",
        "KZ" => "Kazakhstan",
        "KR" => "South Korea",
        "LV" => "Latvia",
        "LT" => "Lithuania",
        "LU" => "Luxembourg",
        "MY" => "Malaysia",
        "MT" => "Malta",
        "MX" => "Mexico",
        "MN" => "Mongolia",
        "NP" => "Nepal",
        "NL" => "Netherlands",
        "NZ" => "New Zealand",
        "MK" => "North Macedonia",
        "NO" => "Norway",
        "PK" => "Pakistan",
        "PL" => "Poland",
        "PT" => "Portugal",
        "RO" => "Romania",
        "RU" => "Russia",
        "SA" => "Saudi Arabia",
        "RS" => "Serbia",
        "SK" => "Slovakia",
        "SI" => "Slovenia",
        "ZA" => "South Africa",
        "ES" => "Spain",
        "LK" => "Sri Lanka",
        "SE" => "Sweden",
        "CH" => "Switzerland",
        "TW" => "Taiwan",
        "TH" => "Thailand",
        "TR" => "Türkiye",
        "UA" => "Ukraine",
        "GB" => "United Kingdom",
        "US" => "United States",
        "UZ" => "Uzbekistan",
        "VN" => "Vietnam",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        DictionaryFiles, SpellChecker, decode_dictionary, dictionary_name, markdown_skip_ranges,
        misspellings, words,
    };

    const AFF: &str = "SET UTF-8\nTRY esianrtolcdugmphbyfvkwz\nSFX S Y 1\nSFX S 0 s .\n";
    const DIC: &str = "3\nword/S\nhello\nworld\n";

    fn checker() -> SpellChecker {
        SpellChecker::from_sources(AFF, DIC, &[]).unwrap()
    }

    #[test]
    fn a_dictionary_checks_words_and_suggests_corrections() {
        let checker = checker();
        assert!(checker.check("word"));
        assert!(checker.check("words"));
        assert!(checker.check("hello"));
        assert!(!checker.check("wrods"));
        let suggestions = checker.suggest("wrods", 5);
        assert!(suggestions.contains(&"words".to_owned()), "{suggestions:?}");
    }

    #[test]
    fn custom_words_are_case_insensitive_and_immediate() {
        let checker = SpellChecker::from_sources(AFF, DIC, &["GitHub".to_owned()]).unwrap();
        assert!(checker.check("github"));
        assert!(checker.check("GitHub"));
        assert!(!checker.check("gitlab"));
        assert!(checker.add_word("GitLab"));
        assert!(checker.check("gitlab"));
        assert!(!checker.add_word("gitlab"));
    }

    #[test]
    fn words_keep_apostrophes_and_skip_digits_and_urls() {
        let text = "Don't stop, it's 3D and mp3 at https://example.com/a_b.";
        let found: Vec<&str> = words(text).into_iter().map(|word| word.text).collect();
        assert_eq!(found, ["Don't", "stop", "it's", "and", "at"]);
    }

    #[test]
    fn words_skip_single_letters_and_unicode_letters_work() {
        let found: Vec<&str> = words("a I über Straße")
            .into_iter()
            .map(|w| w.text)
            .collect();
        assert_eq!(found, ["über", "Straße"]);
    }

    #[test]
    fn misspellings_report_source_ranges() {
        let checker = checker();
        let text = "hello wrods world";
        let found = misspellings(text, &checker, &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].word, "wrods");
        assert_eq!(&text[found[0].range.clone()], "wrods");
    }

    #[test]
    fn markdown_skip_ranges_cover_code_math_links_tags_and_urls() {
        let text =
            "`code` $x + y$ [label](https://example.com) [[Note|alias]] #tag %%comment%% <span>";
        let skip = markdown_skip_ranges(text);
        let skipped = |needle: &str| {
            let start = text.find(needle).unwrap();
            skip.iter()
                .any(|range| range.start <= start && start < range.end)
        };
        assert!(skipped("code"));
        assert!(skipped("x + y"));
        assert!(skipped("https://example.com"));
        assert!(skipped("Note|alias"));
        assert!(skipped("#tag"));
        assert!(skipped("comment"));
        assert!(skipped("<span>"));
        assert!(!skipped("label"));
    }

    #[test]
    fn currency_is_not_treated_as_math() {
        let text = "It costs $5 and $10 today";
        let skip = markdown_skip_ranges(text);
        assert!(skip.is_empty(), "{skip:?}");
    }

    #[test]
    fn legacy_dictionaries_are_decoded_from_their_declared_encoding() {
        let aff = b"SET ISO8859-1\nSFX S Y 1\nSFX S 0 s .\n";
        let dic = b"2\ncaf\xe9\nna\xefve\n";
        let (aff, dic) = decode_dictionary(aff, dic);
        assert!(aff.starts_with("SET ISO8859-1"));
        assert!(dic.contains("café"));
        assert!(dic.contains("naïve"));
    }

    #[test]
    fn invalid_utf8_falls_back_to_windows_1252() {
        let aff = b"SET UTF-8\nSFX S Y 1\nSFX S 0 s .\n";
        let dic = b"1\ncaf\xe9\n";
        let (_, dic) = decode_dictionary(aff, dic);
        assert!(dic.contains("café"));
    }

    #[test]
    fn dictionary_files_build_a_checker() {
        let files = [DictionaryFiles {
            aff: AFF.as_bytes().to_vec(),
            dic: DIC.as_bytes().to_vec(),
        }];
        let checker = SpellChecker::from_files(&files, &[]).unwrap();
        assert!(checker.check("hello"));
    }

    #[test]
    fn dictionary_names_are_friendly_and_fall_back_to_the_id() {
        assert_eq!(dictionary_name("en_US"), "English (United States)");
        assert_eq!(dictionary_name("de_DE"), "German (Germany)");
        assert_eq!(dictionary_name("fr"), "French");
        assert_eq!(dictionary_name("xx_YY"), "xx_YY");
    }
}
