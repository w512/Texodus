use regex::RegexBuilder;
use std::ops::Range;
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
pub(crate) fn expression(query: &str, o: Options) -> Result<regex::Regex, String> {
    let pattern = if o.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let build = |pattern: &str| {
        RegexBuilder::new(pattern)
            .case_insensitive(!o.case_sensitive)
            .multi_line(true)
            .size_limit(2 * 1024 * 1024)
            .build()
            .map_err(|e| e.to_string())
    };
    // Check the query on its own first, so that errors do not show the wrapper.
    let regex = build(&pattern)?;
    if o.whole_word {
        // Inside the pattern, boundaries let the engine try other alternatives.
        build(&format!(r"\b{{start-half}}(?:{pattern})\b{{end-half}}"))
    } else {
        Ok(regex)
    }
}
/// Finds the places of a query in separate pieces of text.
pub struct Matcher(regex::Regex);
impl Matcher {
    pub fn new(query: &str, options: Options) -> Option<Self> {
        (!query.is_empty())
            .then(|| expression(query, options).ok())
            .flatten()
            .map(Self)
    }
    pub fn ranges(&self, text: &str) -> Vec<Range<usize>> {
        self.0.find_iter(text).map(|m| m.range()).collect()
    }
}
/// The match to use first when none is selected: at `start` or after it, wrapping around.
pub fn at_or_after(matches: &[Match], start: usize) -> Option<usize> {
    let ix = matches.partition_point(|m| m.range.start < start);
    (!matches.is_empty()).then(|| ix % matches.len())
}
/// The neighbour of the current selection, which may itself be a match.
pub fn beside(matches: &[Match], selection: &Range<usize>, back: bool) -> Option<usize> {
    let ix = at_or_after(matches, selection.start)?;
    let count = matches.len();
    Some(if back {
        (ix + count - 1) % count
    } else if !selection.is_empty() && matches[ix].range == *selection {
        (ix + 1) % count
    } else {
        ix
    })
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
