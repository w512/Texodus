use regex::{Regex, RegexBuilder};
use std::ops::Range;
use std::sync::LazyLock;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
}
#[derive(Clone, Debug)]
pub struct Match {
    pub range: Range<usize>,
    pub replacement: String,
}
pub struct Found {
    pub matches: Vec<Match>,
    pub limited: bool,
}
fn expression(query: &str, o: Options) -> Result<regex::Regex, String> {
    let pattern = if o.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!o.case_sensitive)
        .multi_line(true)
        .size_limit(2 * 1024 * 1024)
        .build()
        .map_err(|e| e.to_string())
}
fn accepted(s: &str, r: &Range<usize>, whole: bool) -> bool {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\w$").unwrap());
    let word = |c: char| WORD.is_match(c.encode_utf8(&mut [0; 4]));
    !whole
        || (!s[..r.start].chars().next_back().is_some_and(word)
            && !s[r.end..].chars().next().is_some_and(word))
}
pub fn find(s: &str, q: &str, o: Options, replacement: &str) -> Result<Found, String> {
    let mut matches = vec![];
    let mut limited = false;
    if q.is_empty() {
        return Ok(Found { matches, limited });
    }
    let regex = expression(q, o)?;
    for c in regex.captures_iter(s) {
        let r = c.get(0).unwrap().range();
        if !accepted(s, &r, o.whole_word) {
            continue;
        }
        if matches.len() == 10000 {
            limited = true;
            break;
        }
        let mut text = String::new();
        if o.regex {
            c.expand(replacement, &mut text)
        } else {
            text.push_str(replacement)
        }
        matches.push(Match {
            range: r,
            replacement: text,
        });
    }
    Ok(Found { matches, limited })
}
pub fn replace_all(
    s: &str,
    q: &str,
    o: Options,
    replacement: &str,
) -> Result<(String, usize), String> {
    if q.is_empty() {
        return Ok((s.into(), 0));
    }
    let regex = expression(q, o)?;
    let mut output = String::with_capacity(s.len());
    let mut last = 0;
    let mut count = 0;
    for caps in regex.captures_iter(s) {
        let range = caps.get(0).unwrap().range();
        if !accepted(s, &range, o.whole_word) {
            continue;
        }
        output.push_str(&s[last..range.start]);
        if o.regex {
            caps.expand(replacement, &mut output)
        } else {
            output.push_str(replacement)
        }
        if output.len() > 20 * 1024 * 1024 {
            return Err("Replacement exceeds 20 MiB".into());
        }
        last = range.end;
        count += 1;
    }
    output.push_str(&s[last..]);
    if output.len() > 20 * 1024 * 1024 {
        return Err("Replacement exceeds 20 MiB".into());
    }
    Ok((output, count))
}
