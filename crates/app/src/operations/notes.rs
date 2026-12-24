//! The limited Markdown dialect used by the Windows release-notes window.
//! Plain content stays readable. Untrusted notes cannot launch file or shell links.
use egui::{Color32, FontId, Sense, Stroke, TextFormat, Ui, text::LayoutJob, vec2};

#[derive(Debug, PartialEq)]
pub(super) enum Kind {
    Heading(usize),
    List(String),
    Paragraph,
}

#[derive(Debug, PartialEq)]
pub(super) struct Block {
    kind: Kind,
    spans: Vec<Span>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Span {
    text: String,
    bold: bool,
    italic: bool,
    code: bool,
    link: Option<String>,
}

fn comments(mut input: &str) -> String {
    let mut result = String::new();
    while let Some((before, rest)) = input.split_once("<!--")
        && let Some((_, after)) = rest.split_once("-->")
    {
        result.push_str(before);
        input = after;
    }
    result.push_str(input);
    result
}

fn line_kind(line: &str) -> Option<(Kind, &str)> {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let (token, rest) = trimmed.split_once(char::is_whitespace)?;
    let body = rest.trim();
    if (1..=6).contains(&token.len()) && token.bytes().all(|b| b == b'#') {
        let clean = body.trim_end_matches('#');
        let body = if clean.ends_with(char::is_whitespace) {
            clean.trim_end()
        } else {
            body
        };
        return Some((Kind::Heading(token.len()), body));
    }
    if ["-", "+", "*"].contains(&token) {
        return Some((Kind::List("•".to_owned()), body));
    }
    let digits = token.strip_suffix(['.', ')'])?;
    ((1..=9).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| (Kind::List(format!("{digits}.")), body))
}

pub(super) fn parse(markdown: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut current = Kind::Paragraph;
    let mut body = String::new();
    let mut finish = |kind: &mut Kind, text: &mut String| {
        if !text.is_empty() {
            blocks.push(Block {
                kind: std::mem::replace(kind, Kind::Paragraph),
                spans: inline(text),
            });
            text.clear();
        }
    };
    for line in comments(markdown)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
    {
        let line = line.trim_end();
        if line.is_empty() {
            finish(&mut current, &mut body);
        } else if let Some((kind, text)) = line_kind(line) {
            finish(&mut current, &mut body);
            current = kind;
            body.push_str(text);
            if matches!(current, Kind::Heading(_)) {
                finish(&mut current, &mut body);
            }
        } else {
            if !body.is_empty() {
                body.push(' ');
            }
            body.push_str(line.trim());
        }
    }
    finish(&mut current, &mut body);
    blocks
}

fn web_url(text: &str) -> Option<String> {
    let url = url::Url::parse(text).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.to_string())
}

fn markdown_link(rest: &str) -> Option<(&str, &str, &str)> {
    let tail = rest.strip_prefix('[')?;
    let end = tail.find(['[', ']'])?;
    let label = &tail[..end];
    let tail = tail[end..].strip_prefix("](")?;
    let end = tail.find(|c: char| c == ')' || c == '[' || c.is_whitespace())?;
    let address = &tail[..end];
    let tail = tail[end..].strip_prefix(')')?;
    (!label.is_empty() && !address.is_empty()).then_some((label, address, tail))
}

fn inline(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut part = Span::default();
    let emit = |spans: &mut Vec<Span>, part: &mut Span| {
        if !part.text.is_empty() {
            let next = Span {
                bold: part.bold,
                italic: part.italic,
                ..Default::default()
            };
            spans.push(std::mem::replace(part, next));
        }
    };
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let tail = &rest[c.len_utf8()..];
        let previous = text[..text.len() - rest.len()].chars().next_back();
        if c == '\\'
            && let Some(symbol) = tail.chars().next()
            && !symbol.is_alphanumeric()
            && !symbol.is_whitespace()
        {
            part.text.push(symbol);
            rest = &tail[symbol.len_utf8()..];
            continue;
        }
        if c == '`'
            && let Some((code, next)) = tail.split_once('`')
        {
            emit(&mut spans, &mut part);
            spans.push(Span {
                text: code.to_owned(),
                code: true,
                ..part.clone()
            });
            rest = next;
            continue;
        }
        if (rest.starts_with("**") || rest.starts_with("__"))
            && (part.bold || rest[2..].find(&rest[..2]).is_some_and(|n| n > 0))
        {
            emit(&mut spans, &mut part);
            part.bold = !part.bold;
            rest = &rest[2..];
            continue;
        }
        if c == '*'
            && if part.italic {
                previous.is_some_and(|c| !c.is_whitespace())
            } else {
                tail.chars().next().is_some_and(|c| !c.is_whitespace())
                    && tail.find('*').is_some_and(|n| n > 0)
            }
        {
            emit(&mut spans, &mut part);
            part.italic = !part.italic;
            rest = tail;
            continue;
        }
        if let Some((label, address, next)) = markdown_link(rest) {
            emit(&mut spans, &mut part);
            spans.push(Span {
                text: label.to_owned(),
                link: web_url(address),
                ..part.clone()
            });
            rest = next;
            continue;
        }
        if (rest.starts_with("http://") || rest.starts_with("https://"))
            && !previous.is_some_and(char::is_alphanumeric)
        {
            let end = rest
                .find(|c: char| c.is_whitespace() || "<>()".contains(c))
                .unwrap_or(rest.len());
            let address = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '"']);
            emit(&mut spans, &mut part);
            spans.push(Span {
                text: address.to_owned(),
                link: web_url(address),
                ..part.clone()
            });
            rest = &rest[address.len()..];
            continue;
        }
        part.text.push(c);
        rest = tail;
    }
    emit(&mut spans, &mut part);
    spans
}

pub(super) fn show(ui: &mut Ui, blocks: &[Block], text: Color32, dark: bool) -> Option<String> {
    let mut open = None;
    let mut bottom = None::<f32>;
    ui.spacing_mut().item_spacing.y = 0.;
    for (index, block) in blocks.iter().enumerate() {
        let (top, after) = match block.kind {
            Kind::Heading(_) => (12., 6.),
            Kind::List(_) => (4., 4.),
            Kind::Paragraph => (13., 13.),
        };
        if let Some(previous) = bottom {
            ui.add_space(previous.max(top));
        }
        bottom = Some(after);
        let size = match block.kind {
            Kind::Heading(1) => 18.,
            Kind::Heading(2) => 16.,
            Kind::Heading(_) => 14.,
            _ => 13.,
        };
        let marker = if let Kind::List(label) = &block.kind {
            Some(
                ui.painter()
                    .layout_no_wrap(label.clone(), FontId::proportional(size), text),
            )
        } else {
            None
        };
        let indent = marker.as_ref().map_or(0., |m| (m.size().x + 6.).max(18.));
        let mut job = LayoutJob::default();
        job.wrap.max_width = (ui.available_width() - indent).max(64.);
        let mut links = Vec::new();
        let mut cursor = 0;
        for span in &block.spans {
            let mut format = TextFormat {
                font_id: if span.code {
                    FontId::monospace(size)
                } else if span.bold || matches!(block.kind, Kind::Heading(_)) {
                    crate::settings::emphasis(ui, size)
                } else {
                    FontId::proportional(size)
                },
                color: text,
                italics: span.italic,
                line_height: marker.as_ref().map(|_| 19.5),
                ..Default::default()
            };
            let end = cursor + span.text.chars().count();
            if let Some(url) = &span.link {
                let ink = if dark {
                    Color32::from_rgb(110, 181, 255)
                } else {
                    Color32::from_rgb(0, 85, 174)
                };
                format.color = ink;
                format.underline = Stroke::new(1_f32, ink);
                links.push((cursor..end, url));
            }
            cursor = end;
            job.append(&span.text, 0., format);
        }
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y), Sense::hover());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        if let Some(marker) = marker {
            let pos = rect.left_top()
                + vec2(indent - 6. - marker.size().x, (19.5 - marker.size().y) / 2.);
            ui.painter().galley(pos, marker, text);
        }
        let origin = rect.left_top() + vec2(indent, 0.);
        // Interact with only the linked glyphs, including links split over rows.
        let mut start = 0;
        let mut pending = links.as_slice();
        for (row_index, row) in galley.rows.iter().enumerate() {
            if pending.is_empty() {
                break;
            }
            let end = start + row.glyphs.len();
            for (range, url) in pending {
                if range.start >= end {
                    break;
                }
                let a = range.start.saturating_sub(start);
                let b = range.end.min(end).saturating_sub(start);
                if a >= b {
                    continue;
                }
                let bounds = row.glyphs[a]
                    .logical_rect()
                    .union(row.glyphs[b - 1].logical_rect())
                    .translate(origin.to_vec2() + row.pos.to_vec2());
                let hit = ui
                    .interact(
                        bounds,
                        ui.id().with(("release link", index, row_index, a)),
                        Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(url.as_str());
                if hit.clicked() {
                    open = Some((*url).clone());
                }
            }
            while pending.first().is_some_and(|(range, _)| range.end <= end) {
                pending = &pending[1..];
            }
            start = end;
        }
        ui.painter().galley(origin, galley, text);
    }
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_release_note_fixture_preserves_continuations_and_numbering() {
        let notes = "### New\r\n- **Studio**: a redesigned\r\n  video editor (#429)\r\n* Press `R` to bring back the last area\r\n\r\n## Fixed\r\n1. One\r\n2) Two\r\n<!-- not shown -->\r\nThanks to [someone](https://github.com/someone) and\r\nhttps://example.com/a.\r\n";
        let blocks = parse(notes);
        let actual = blocks
            .iter()
            .map(|b| {
                (
                    &b.kind,
                    b.spans.iter().map(|s| s.text.as_str()).collect::<String>(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            vec![
                (&Kind::Heading(3), "New".to_owned()),
                (
                    &Kind::List("•".to_owned()),
                    "Studio: a redesigned video editor (#429)".to_owned()
                ),
                (
                    &Kind::List("•".to_owned()),
                    "Press R to bring back the last area".to_owned()
                ),
                (&Kind::Heading(2), "Fixed".to_owned()),
                (&Kind::List("1.".to_owned()), "One".to_owned()),
                (&Kind::List("2.".to_owned()), "Two".to_owned()),
                (
                    &Kind::Paragraph,
                    "Thanks to someone and https://example.com/a.".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn inline_marks_are_styled_without_changing_code_and_unmarked_text() {
        let spans = inline(
            "**Bold** and *italic*, `a*b` [docs](https://example.com/x) see https://example.com/y.",
        );
        assert_eq!(spans.len(), 10);
        assert!(spans[0].bold && spans[0].text == "Bold");
        assert!(spans[2].italic && spans[2].text == "italic");
        assert!(spans[4].code && spans[4].text == "a*b");
        assert_eq!(spans[6].link.as_deref(), Some("https://example.com/x"));
        assert_eq!(spans[8].link.as_deref(), Some("https://example.com/y"));
        assert_eq!(spans[9].text, ".");
        for line in [
            "2 * 3 = 6",
            "an unclosed ** stays",
            "snake_case_name",
            "a lone ` tick",
            "héłłø 👋",
        ] {
            assert_eq!(
                inline(line),
                [Span {
                    text: line.to_owned(),
                    ..Default::default()
                }]
            );
        }
    }

    #[test]
    fn escaped_marks_and_non_web_links_are_passive() {
        assert_eq!(
            inline(r"\*not italic\*"),
            [Span {
                text: "*not italic*".to_owned(),
                ..Default::default()
            }]
        );
        let invalid = "[run](javascript:alert(1)) [file](file:///C:/x) [other](shell:test) [test](https://someone@example.com/)";
        assert!(inline(invalid).iter().all(|s| s.link.is_none()));
        assert!(parse("\r\n <!-- only \na comment -->\n").is_empty());
        assert!(parse("").is_empty());
    }
}
