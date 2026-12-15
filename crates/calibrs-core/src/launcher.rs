//! Open books in external applications (see `Config::reader_kind` for the built-in reader).

use crate::config::Config;
use crate::model::Format;
use crate::{Error, Result};
use std::path::Path;
use std::process::{Command, Stdio};

/// Split a command template into program + args, substituting `{}` with
/// `path` (or appending it). Supports simple double/single quotes.
pub fn build_command(template: &str, path: &Path) -> Option<(String, Vec<String>)> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut in_word = false;
    for c in template.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => {
                quote = Some(c);
                in_word = true;
            }
            (None, c) if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            (_, c) => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    if words.first().is_none_or(|w| w.is_empty()) {
        return None;
    }
    let path = path.to_string_lossy();
    let mut substituted = false;
    let mut words: Vec<String> = words
        .into_iter()
        .map(|w| {
            if w.contains("{}") {
                substituted = true;
                w.replace("{}", &path)
            } else {
                w
            }
        })
        .collect();
    if !substituted {
        words.push(path.into_owned());
    }
    let program = words.remove(0);
    Some((program, words))
}

/// Open a book with the configured reader for its format, or the system default.
pub fn open_book(path: &Path, config: &Config) -> Result<()> {
    if !path.exists() {
        return Err(Error::NotFound);
    }
    let template = Format::from_path(path)
        .and_then(|f| config.readers.get(f.as_str()))
        .filter(|t| !t.trim().is_empty());
    match template.and_then(|t| build_command(t, path)) {
        Some((program, args)) => {
            Command::new(program)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            Ok(())
        }
        None => Ok(open::that_detached(path)?),
    }
}

/// Open a web link (from inside a book) in the default browser.
pub fn open_link(url: &str) -> Result<()> {
    Ok(open::that_detached(url)?)
}

/// Open the folder containing `path` in the file manager.
pub fn reveal(path: &Path) -> Result<()> {
    let dir = if path.is_dir() {
        path
    } else {
        path.parent().ok_or(Error::NotFound)?
    };
    Ok(open::that_detached(dir)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(t: &str) -> (String, Vec<String>) {
        build_command(t, Path::new("/books/My Book.cbz")).unwrap()
    }

    #[test]
    fn empty_template_is_none() {
        assert_eq!(build_command("   ", Path::new("/a")), None);
    }

    #[test]
    fn appends_path_without_placeholder() {
        assert_eq!(
            cmd("mcomix"),
            ("mcomix".into(), vec!["/books/My Book.cbz".into()])
        );
    }

    #[test]
    fn substitutes_placeholder_and_handles_quotes() {
        assert_eq!(
            cmd("flatpak run 'org.x.Reader' --file={} -f"),
            (
                "flatpak".into(),
                vec![
                    "run".into(),
                    "org.x.Reader".into(),
                    "--file=/books/My Book.cbz".into(),
                    "-f".into()
                ]
            )
        );
    }
}
