//! Heuristics extracting series / volume / chapter from a file name.

/// Result of parsing a file stem.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParsedName {
    /// Detected series name, if any text remains besides numbering.
    pub series: Option<String>,
    /// Human friendly title (cleaned stem).
    pub title: String,
    pub volume: Option<f32>,
    /// Chapter or issue number.
    pub chapter: Option<f32>,
}

use regex::Regex;
use std::sync::LazyLock;

const NUM: &str = r"(\d+(?:\.\d+)?)\b";

static BRACKETS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[[^\]]*\]|\([^)]*\)|\{[^}]*\}").unwrap());
static VOLUME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)(?:^|[\s\-])(?:volume|vol\.?|tome|v|t)\s*{NUM}"
    ))
    .unwrap()
});
static CHAPTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)(?:^|[\s\-])(?:chapter|chap\.?|ch\.?|c|#)\s*{NUM}"
    ))
    .unwrap()
});
static TRAILING_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)(\d+(?:\.\d+)?)\s*$").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

fn clean(stem: &str) -> String {
    let s = stem.replace('_', " ");
    let s = BRACKETS.replace_all(&s, " ");
    SPACES.replace_all(s.trim(), " ").into_owned()
}

fn trim_separators(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '.' | ',' | ':'))
}

/// Parse a file stem (name without extension).
pub fn parse(stem: &str) -> ParsedName {
    let title = clean(stem);
    let num = |c: regex::Captures| c[1].parse::<f32>().ok();

    let vol_match = VOLUME.captures(&title);
    let chap_match = CHAPTER.captures(&title);
    let volume = vol_match.as_ref().and_then(|c| c[1].parse::<f32>().ok());
    let mut chapter = chap_match.as_ref().and_then(|c| c[1].parse::<f32>().ok());

    let mut cut = [vol_match, chap_match]
        .into_iter()
        .flatten()
        .map(|c| c.get(0).unwrap().start())
        .min();

    if cut.is_none() {
        if let Some(c) = TRAILING_NUMBER.captures(&title) {
            cut = Some(c.get(0).unwrap().start());
            chapter = num(c);
        }
    }

    let series = cut
        .map(|i| trim_separators(&title[..i]))
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    ParsedName {
        series,
        title,
        volume,
        chapter,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> (Option<&str>, Option<f32>, Option<f32>) {
        let r = parse(s);
        // leak is fine in tests, keeps the assertion table readable
        let series: Option<&str> = r.series.map(|s| &*Box::leak(s.into_boxed_str()));
        (series, r.volume, r.chapter)
    }

    #[test]
    fn manga_volume_and_chapter() {
        assert_eq!(
            p("One Piece v012 c1050"),
            (Some("One Piece"), Some(12.0), Some(1050.0))
        );
    }

    #[test]
    fn explicit_volume_markers() {
        assert_eq!(
            p("One Piece - Vol. 03"),
            (Some("One Piece"), Some(3.0), None)
        );
        assert_eq!(p("Berserk Volume 41"), (Some("Berserk"), Some(41.0), None));
        assert_eq!(p("Akira T02"), (Some("Akira"), Some(2.0), None));
        assert_eq!(p("Blame! Tome 4"), (Some("Blame!"), Some(4.0), None));
    }

    #[test]
    fn strips_group_tags_and_years() {
        assert_eq!(
            p("[Group] Naruto - c700 [en]"),
            (Some("Naruto"), None, Some(700.0))
        );
        assert_eq!(
            p("Batman 001 (2016) (digital)"),
            (Some("Batman"), None, Some(1.0))
        );
        assert_eq!(p("Saga #12"), (Some("Saga"), None, Some(12.0)));
    }

    #[test]
    fn decimal_chapters() {
        assert_eq!(
            p("Chainsaw Man c097.5"),
            (Some("Chainsaw Man"), None, Some(97.5))
        );
    }

    #[test]
    fn numbering_only() {
        assert_eq!(p("Vol. 03"), (None, Some(3.0), None));
        assert_eq!(p("Chapter 5"), (None, None, Some(5.0)));
    }

    #[test]
    fn plain_title() {
        let r = parse("The Hobbit");
        assert_eq!(r.series, None);
        assert_eq!(r.title, "The Hobbit");
        assert_eq!(r.volume, None);
    }

    #[test]
    fn underscores_become_spaces() {
        assert_eq!(p("Dragon_Ball_v01"), (Some("Dragon Ball"), Some(1.0), None));
    }
}
