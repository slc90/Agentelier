use crate::projection::Entry;
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::{borrow::Cow, ops::Range};
use url::Url;

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "brp", derive(serde::Serialize, schemars::JsonSchema))]
pub(super) struct Source {
    pub title: String,
    pub url: String,
}

pub(super) fn format_links(entry: &mut Entry) {
    if entry.annotations.is_empty() && !entry.text.contains('\u{e200}') {
        return;
    }
    let Some(line) = &mut entry.line else {
        return;
    };
    let raw = entry.text.as_ref();
    let mut protected = Vec::new();
    let mut links = Vec::new();
    let options = Options::ENABLE_TABLES | Options::ENABLE_MATH | Options::ENABLE_STRIKETHROUGH;
    for (event, range) in Parser::new_ext(raw, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) => links.push((range, dest_url)),
            Event::Start(Tag::CodeBlock(_) | Tag::Image { .. } | Tag::HtmlBlock)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::Code(_) => protected.push(range),
            _ => {}
        }
    }
    // Keep offsets in the original text until all annotated links have been emitted.
    let hidden = citation_markers(raw, &protected, !line.terminal);
    let append = |output: &mut String, span: Range<usize>| {
        let mut start = span.start;
        for marker in hidden.iter().filter(|marker| overlaps(marker, &span)) {
            if start < marker.start {
                output.push_str(&raw[start..marker.start]);
            }
            start = start.max(marker.end);
        }
        if start < span.end {
            output.push_str(&raw[start..span.end]);
        }
    };
    let mut output = String::with_capacity(raw.len());
    let mut consumed = 0;
    let mut emitted = std::collections::HashSet::new();
    for citation in &entry.annotations {
        let range = &citation.range;
        if range.end < consumed || protected.iter().any(|item| overlaps(item, range)) {
            continue;
        }
        let Ok(url) = Url::parse(citation.url) else {
            continue;
        };
        let Some(host) = url.host_str() else {
            continue;
        };
        if !matches!(url.scheme(), "https" | "http")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            continue;
        }
        let mut replace = range.end..range.end;
        if let Some((link, destination)) = links.iter().find(|(link, _)| overlaps(link, range)) {
            if Url::parse(destination).as_ref() != Ok(&url) || link.start < consumed {
                continue;
            }
            replace = link.clone();
            if link.start > range.start
                && link.end < range.end
                && raw[range.start..link.start].trim() == "("
                && raw[link.end..range.end].trim() == ")"
            {
                replace = range.start..range.end;
            }
        }
        if replace.start < consumed {
            continue;
        }
        let number = match line
            .citations
            .iter()
            .position(|site| site.url == url.as_str())
        {
            Some(index) => index + 1,
            None => {
                let title = citation
                    .title
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                line.citations.push(Source {
                    title: if title.is_empty() {
                        host.to_owned()
                    } else {
                        title
                    },
                    url: url.to_string(),
                });
                line.citations.len()
            }
        };
        if !emitted.insert((replace.end, number)) {
            continue;
        }
        let title = &line.citations[number - 1].title;
        append(&mut output, consumed..replace.start);
        let destination = url.as_str().replace('&', "&amp;").replace('|', "%7C");
        let title = title
            .replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('|', "&#124;")
            .replace('\\', "&#92;");
        output.push_str(&format!("[〔{number}〕](<{destination}> \"{title}\")"));
        consumed = replace.end;
    }
    if !line.citations.is_empty() || !hidden.is_empty() {
        append(&mut output, consumed..raw.len());
        entry.text = Cow::Owned(output);
    }
}

fn overlaps(span: &Range<usize>, citation: &Range<usize>) -> bool {
    span.start < citation.end && citation.start < span.end
}

fn citation_markers(raw: &str, protected: &[Range<usize>], streaming: bool) -> Vec<Range<usize>> {
    const PREFIX: &str = "\u{e200}cite\u{e202}";
    let mut hidden = Vec::new();
    for (start, _) in raw.match_indices('\u{e200}') {
        let tail = &raw[start..];
        let end = if let Some(body) = tail.strip_prefix(PREFIX) {
            let len = body
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '\u{e202}')
                .unwrap_or(body.len());
            if body[len..].starts_with('\u{e201}') && len > 0 {
                start + PREFIX.len() + len + '\u{e201}'.len_utf8()
            } else if streaming && len == body.len() {
                raw.len()
            } else {
                continue;
            }
        } else if streaming && PREFIX.starts_with(tail) {
            raw.len()
        } else {
            continue;
        };
        let span = start..end;
        if !protected.iter().any(|item| overlaps(item, &span)) {
            hidden.push(span);
        }
    }
    hidden
}
