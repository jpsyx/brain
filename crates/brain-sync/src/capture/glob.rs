//! rclone-style exclude patterns matched against workspace-relative paths
//! (plan unit M2.1), written by hand.
//!
//! A leading `/` anchors at the root; without it the pattern matches at any
//! depth. A trailing `/` or `/**` matches a directory and its contents. `**/`
//! matches zero or more directories, `**` any characters, `*` any characters
//! except `/`, `?` one character except `/`. `{a,b}` (not nested) and
//! `[...]` (`!` or `^` negates) are supported. A pattern that matches an
//! ancestor directory matches everything below it.

use std::iter::Peekable;
use std::str::Chars;

/// More `{}` expansions than this is refused.
const MAX_ALTERNATIVES: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Char(char),
    /// `*`
    Star,
    /// `**`
    Globstar,
    /// `**/`
    Dirs,
    /// `?`
    One,
    /// `[...]`
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

/// A compiled pattern.
#[derive(Clone, Debug)]
pub(crate) struct Pattern {
    /// One token list per expansion of the `{}` groups.
    alternatives: Vec<Vec<Token>>,
    anchored: bool,
    directory_only: bool,
}

/// Compiles `pattern`, or says why it is refused.
pub(crate) fn compile(pattern: &str) -> Result<Pattern, String> {
    let (anchored, rest) = pattern
        .strip_prefix('/')
        .map_or((false, pattern), |rest| (true, rest));
    let (directory_only, body) = rest
        .strip_suffix("/**")
        .or_else(|| rest.strip_suffix('/'))
        .map_or((false, rest), |body| (true, body));
    if body.is_empty() {
        return Err(format!("the pattern {pattern:?} names no path"));
    }
    let alternatives = parse(body).map_err(|why| format!("the pattern {pattern:?}: {why}"))?;
    Ok(Pattern {
        alternatives,
        anchored,
        directory_only,
    })
}

impl Pattern {
    /// True when the pattern excludes `path`, a directory when `is_directory`.
    pub fn matches(&self, path: &[char], is_directory: bool) -> bool {
        ((!self.directory_only || is_directory) && self.whole(path))
            || slashes(path).any(|index| self.whole(&path[..index]))
    }

    fn whole(&self, path: &[char]) -> bool {
        self.alternatives.iter().any(|tokens| {
            here(tokens, path)
                || (!self.anchored && slashes(path).any(|index| here(tokens, &path[index + 1..])))
        })
    }
}

fn slashes(path: &[char]) -> impl Iterator<Item = usize> + '_ {
    path.iter()
        .enumerate()
        .filter(|(_, ch)| **ch == '/')
        .map(|(index, _)| index)
}

fn parse(body: &str) -> Result<Vec<Vec<Token>>, String> {
    let mut alternatives = vec![Vec::new()];
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                let options = group(&mut chars)?;
                let mut next = Vec::new();
                for prefix in &alternatives {
                    for option in &options {
                        let mut tokens: Vec<Token> = prefix.clone();
                        tokens.extend(option.iter().cloned());
                        next.push(tokens);
                    }
                }
                if next.len() > MAX_ALTERNATIVES {
                    return Err("too many {} alternatives".to_owned());
                }
                alternatives = next;
            }
            '}' => return Err("an unmatched }".to_owned()),
            ch => {
                let token = token(ch, &mut chars)?;
                for tokens in &mut alternatives {
                    tokens.push(token.clone());
                }
            }
        }
    }
    Ok(alternatives)
}

/// The options of a `{}` group whose `{` was just read.
fn group(chars: &mut Peekable<Chars<'_>>) -> Result<Vec<Vec<Token>>, String> {
    let mut options = vec![Vec::new()];
    loop {
        match chars.next() {
            None => return Err("an unclosed {".to_owned()),
            Some('}') => return Ok(options),
            Some(',') => options.push(Vec::new()),
            Some('{') => return Err("nested {} groups are not supported".to_owned()),
            Some(ch) => {
                let token = token(ch, chars)?;
                if let Some(option) = options.last_mut() {
                    option.push(token);
                }
            }
        }
    }
}

fn token(ch: char, chars: &mut Peekable<Chars<'_>>) -> Result<Token, String> {
    Ok(match ch {
        '*' if chars.peek() == Some(&'*') => {
            chars.next();
            if chars.peek() == Some(&'/') {
                chars.next();
                Token::Dirs
            } else {
                Token::Globstar
            }
        }
        '*' => Token::Star,
        '?' => Token::One,
        '[' => class(chars)?,
        '\\' => return Err("escapes are not supported".to_owned()),
        ch => Token::Char(ch),
    })
}

/// A `[...]` class whose `[` was just read.
fn class(chars: &mut Peekable<Chars<'_>>) -> Result<Token, String> {
    let negated = chars.next_if(|ch| *ch == '!' || *ch == '^').is_some();
    let mut ranges = Vec::new();
    loop {
        let ch = match chars.next() {
            None => return Err("an unclosed [".to_owned()),
            Some(']') if !ranges.is_empty() => {
                return Ok(Token::Class { negated, ranges });
            }
            Some('/' | '\\') => return Err("a / or \\ inside []".to_owned()),
            Some(ch) => ch,
        };
        let mut lookahead = chars.clone();
        if lookahead.next() == Some('-') && lookahead.peek().is_some_and(|end| *end != ']') {
            chars.next();
            let end = chars.next().unwrap_or(ch);
            if end < ch {
                return Err(format!("the range {ch}-{end} is reversed"));
            }
            ranges.push((ch, end));
        } else {
            ranges.push((ch, ch));
        }
    }
}

/// True when `tokens` match all of `text`.
fn here(tokens: &[Token], text: &[char]) -> bool {
    let Some((first, rest)) = tokens.split_first() else {
        return text.is_empty();
    };
    match first {
        Token::Char(ch) => text.first() == Some(ch) && here(rest, &text[1..]),
        Token::One => text.first().is_some_and(|ch| *ch != '/') && here(rest, &text[1..]),
        Token::Class { negated, ranges } => {
            text.first().is_some_and(|ch| {
                *ch != '/'
                    && ranges.iter().any(|(low, high)| (*low..=*high).contains(ch)) != *negated
            }) && here(rest, &text[1..])
        }
        Token::Star => {
            for skip in 0..=text.len() {
                if here(rest, &text[skip..]) {
                    return true;
                }
                if text.get(skip) == Some(&'/') {
                    return false;
                }
            }
            false
        }
        Token::Globstar => (0..=text.len()).any(|skip| here(rest, &text[skip..])),
        Token::Dirs => {
            here(rest, text) || slashes(text).any(|index| here(rest, &text[index + 1..]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn excludes(pattern: &str, path: &str) -> bool {
        let chars: Vec<char> = path.chars().collect();
        compile(pattern).unwrap().matches(&chars, false)
    }

    fn excludes_dir(pattern: &str, path: &str) -> bool {
        let chars: Vec<char> = path.chars().collect();
        compile(pattern).unwrap().matches(&chars, true)
    }

    #[test]
    fn patterns_match_like_rclone() {
        for (pattern, path, expected) in [
            (".git/**", ".git/config", true),
            (".git/**", "a/.git/config", true),
            (".git/**", "a/.gitignore", false),
            ("/x/**", "x/a", true),
            ("/x/**", "a/x/a", false),
            ("*.pyc", "a.pyc", true),
            ("*.pyc", "deep/er/a.pyc", true),
            ("*.pyc", "a.pyc.md", false),
            ("node_modules/**", "a/node_modules/b/c", true),
            ("*(conflict *)*", "a (conflict mac 2026).md", true),
            ("*(conflict *)*", "dir/a (conflict mac 2026).md", true),
            ("*(conflict *)*", "a conflict.md", false),
            ("{a,b}.md", "a.md", true),
            ("{a,b}.md", "b.md", true),
            ("{a,b}.md", "c.md", false),
            ("[ab].md", "a.md", true),
            ("[ab].md", "c.md", false),
            ("[!ab].md", "c.md", true),
            ("[a-c]?.log", "b1.log", true),
            ("*.{tmp,bak}", "x/y.bak", true),
            ("**/private/**", "private/one", true),
            ("**/private/**", "a/private/two", true),
            ("/tasks/**", "nested/tasks/note.md", false),
            ("a/*.md", "a/b.md", true),
            ("a/*.md", "a/b/c.md", false),
            ("a/**.md", "a/b/c.md", true),
            ("?.md", "/.md", false),
            ("notes", "notes/inside.md", true),
        ] {
            assert_eq!(excludes(pattern, path), expected, "{pattern} on {path}");
        }
    }

    #[test]
    fn a_trailing_slash_matches_directories_and_their_contents() {
        for suffix in ["/", "/**"] {
            for anchored in [false, true] {
                let pattern = format!("{}private{suffix}", if anchored { "/" } else { "" });
                assert!(!excludes(&pattern, "private"));
                assert!(excludes_dir(&pattern, "private"));
                assert!(excludes(&pattern, "private/note"));
                assert!(!excludes(&pattern, "nested/private"));
                assert_eq!(excludes_dir(&pattern, "nested/private"), !anchored);
                assert_eq!(excludes(&pattern, "nested/private/note"), !anchored);
                assert!(!excludes(&pattern, "private-other/note"));
            }
        }
    }

    #[test]
    fn invalid_patterns_are_refused() {
        for pattern in [
            "", "/", "{a,b", "a}", "{a,{b}}", "[ab", "[]", "a\\b", "[a/b]", "[z-a]",
        ] {
            assert!(compile(pattern).is_err(), "{pattern:?}");
        }
    }
}
