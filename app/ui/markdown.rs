//! Markdown for PR descriptions: CommonMark plus GitHub's tables, task lists and
//! strikethrough, parsed with `pulldown-cmark` and drawn with gpui text.
//!
//! HTML is not rendered: comments (common in PR templates) are dropped, `<br>`
//! breaks the line, and other tags are removed, keeping their text. Images show
//! their alt text as a link. The text can't be selected.
use crate::syntax::{SyntaxHighlighter, language_name, style as syntax_style};
use crate::ui::controls::*;
use crate::ui::theme::*;
use gpui::prelude::*;
use gpui::*;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::ops::Range;

const UI_FONT: &str = ".AppleSystemUIFont";
const LIST_INDENT: f32 = 16.;
const QUOTE_BAR: f32 = 2.;

pub(crate) fn markdown(
    id: impl Into<ElementId>,
    source: impl Into<SharedString>,
    paragraph_gap: Rems,
) -> impl IntoElement {
    Markdown {
        id: id.into(),
        source: source.into(),
        gap: paragraph_gap,
    }
}

#[derive(IntoElement)]
struct Markdown {
    id: ElementId,
    source: SharedString,
    gap: Rems,
}

impl RenderOnce for Markdown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Parsing is cheap next to layout, and the card only renders while open.
        let blocks = parse(&self.source);
        let mut ids = 0..;
        let mut renderer = Renderer {
            gap: self.gap,
            mono: mono_font_family(cx),
            next_id: &mut ids,
        };
        let children = renderer.blocks(&blocks, window);
        div()
            .id(self.id)
            .flex()
            .flex_col()
            .gap(self.gap)
            .min_w_0()
            .children(children)
    }
}

// ---------------------------------------------------------------------------
// Parsing

/// Text with inline formatting, as byte ranges into `text`.
#[derive(Clone, Debug, Default, PartialEq)]
struct Inline {
    text: String,
    spans: Vec<(Range<usize>, Format)>,
    links: Vec<(Range<usize>, SharedString)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Format {
    strong: bool,
    emphasis: bool,
    strikethrough: bool,
    code: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Block {
    Heading(u8, Inline),
    Paragraph(Inline),
    Code {
        language: Option<String>,
        text: String,
    },
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<Item>,
    },
    Table {
        aligns: Vec<Alignment>,
        head: Vec<Inline>,
        rows: Vec<Vec<Inline>>,
    },
    Rule,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Item {
    checked: Option<bool>,
    blocks: Vec<Block>,
}

/// Open containers while parsing, innermost last.
enum Open {
    Root(Vec<Block>),
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<Item>,
    },
    Item(Item),
    Table {
        aligns: Vec<Alignment>,
        head: Vec<Inline>,
        rows: Vec<Vec<Inline>>,
        in_head: bool,
    },
    Row(Vec<Inline>),
}

fn parse(source: &str) -> Vec<Block> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_GFM;
    let mut stack = vec![Open::Root(Vec::new())];
    // The inline text being collected, if any, and the formats in force.
    let mut inline: Option<Inline> = None;
    let mut formats: Vec<Format> = Vec::new();
    let mut links: Vec<(usize, SharedString)> = Vec::new();
    let mut code: Option<(Option<String>, String)> = None;
    let mut heading: Option<u8> = None;

    fn push_block(stack: &mut [Open], block: Block) {
        match stack.last_mut() {
            Some(Open::Root(blocks) | Open::Quote(blocks)) => blocks.push(block),
            Some(Open::Item(item)) => item.blocks.push(block),
            _ => {}
        }
    }

    /// Ends the inline run, if one is open, as a paragraph (or a list item's
    /// tight text, which pulldown-cmark doesn't wrap in a paragraph).
    fn flush(stack: &mut [Open], inline: &mut Option<Inline>, heading: Option<u8>) {
        let Some(text) = inline.take() else { return };
        if text.text.trim().is_empty() && text.links.is_empty() {
            return;
        }
        let block = match heading {
            Some(level) => Block::Heading(level, text),
            None => Block::Paragraph(text),
        };
        push_block(stack, block);
    }

    let push_text = |inline: &mut Option<Inline>, formats: &[Format], text: &str| {
        let inline = inline.get_or_insert_with(Inline::default);
        let start = inline.text.len();
        inline.text.push_str(text);
        let format = formats.iter().fold(Format::default(), |a, b| Format {
            strong: a.strong || b.strong,
            emphasis: a.emphasis || b.emphasis,
            strikethrough: a.strikethrough || b.strikethrough,
            code: a.code || b.code,
        });
        if format != Format::default() {
            inline.spans.push((start..inline.text.len(), format));
        }
    };

    for event in Parser::new_ext(source, options) {
        if let Some((_, text)) = code.as_mut() {
            match event {
                Event::Text(t) => text.push_str(&t),
                Event::End(TagEnd::CodeBlock) => {
                    let (language, mut text) = code.take().unwrap();
                    if text.ends_with('\n') {
                        text.pop();
                    }
                    push_block(&mut stack, Block::Code { language, text });
                }
                _ => {}
            }
            continue;
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => flush(&mut stack, &mut inline, None),
                Tag::Heading { level, .. } => {
                    flush(&mut stack, &mut inline, None);
                    heading = Some(match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    });
                }
                Tag::BlockQuote(_) => {
                    flush(&mut stack, &mut inline, None);
                    stack.push(Open::Quote(Vec::new()));
                }
                Tag::CodeBlock(kind) => {
                    flush(&mut stack, &mut inline, None);
                    let language = match kind {
                        CodeBlockKind::Fenced(info) => info
                            .split(|c: char| c.is_whitespace() || c == ',')
                            .next()
                            .filter(|name| !name.is_empty())
                            .map(str::to_owned),
                        CodeBlockKind::Indented => None,
                    };
                    code = Some((language, String::new()));
                }
                Tag::List(start) => {
                    flush(&mut stack, &mut inline, None);
                    stack.push(Open::List {
                        start,
                        items: Vec::new(),
                    });
                }
                Tag::Item => stack.push(Open::Item(Item::default())),
                Tag::Table(aligns) => {
                    flush(&mut stack, &mut inline, None);
                    stack.push(Open::Table {
                        aligns,
                        head: Vec::new(),
                        rows: Vec::new(),
                        in_head: false,
                    });
                }
                Tag::TableHead => {
                    if let Some(Open::Table { in_head, .. }) = stack.last_mut() {
                        *in_head = true;
                    }
                    stack.push(Open::Row(Vec::new()));
                }
                Tag::TableRow => stack.push(Open::Row(Vec::new())),
                Tag::TableCell => inline = Some(Inline::default()),
                Tag::Emphasis => formats.push(Format {
                    emphasis: true,
                    ..Format::default()
                }),
                Tag::Strong => formats.push(Format {
                    strong: true,
                    ..Format::default()
                }),
                Tag::Strikethrough => formats.push(Format {
                    strikethrough: true,
                    ..Format::default()
                }),
                Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                    let start = inline.as_ref().map_or(0, |inline| inline.text.len());
                    links.push((start, dest_url.to_string().into()));
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => flush(&mut stack, &mut inline, None),
                TagEnd::Heading(_) => {
                    flush(&mut stack, &mut inline, heading.take());
                }
                TagEnd::BlockQuote(_) => {
                    flush(&mut stack, &mut inline, None);
                    if let Some(Open::Quote(blocks)) = stack.pop() {
                        push_block(&mut stack, Block::Quote(blocks));
                    }
                }
                TagEnd::List(_) => {
                    if let Some(Open::List { start, items }) = stack.pop() {
                        push_block(&mut stack, Block::List { start, items });
                    }
                }
                TagEnd::Item => {
                    flush(&mut stack, &mut inline, None);
                    if let Some(Open::Item(item)) = stack.pop()
                        && let Some(Open::List { items, .. }) = stack.last_mut()
                    {
                        items.push(item);
                    }
                }
                TagEnd::TableCell => {
                    let cell = inline.take().unwrap_or_default();
                    if let Some(Open::Row(cells)) = stack.last_mut() {
                        cells.push(cell);
                    }
                }
                TagEnd::TableHead | TagEnd::TableRow => {
                    if let Some(Open::Row(cells)) = stack.pop()
                        && let Some(Open::Table {
                            head,
                            rows,
                            in_head,
                            ..
                        }) = stack.last_mut()
                    {
                        if std::mem::take(in_head) {
                            *head = cells;
                        } else {
                            rows.push(cells);
                        }
                    }
                }
                TagEnd::Table => {
                    if let Some(Open::Table {
                        aligns, head, rows, ..
                    }) = stack.pop()
                    {
                        push_block(&mut stack, Block::Table { aligns, head, rows });
                    }
                }
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                    formats.pop();
                }
                TagEnd::Link | TagEnd::Image => {
                    if let Some((start, url)) = links.pop() {
                        let inline = inline.get_or_insert_with(Inline::default);
                        if inline.text.len() == start {
                            // An image without alt text, or an empty link.
                            inline.text.push_str(&url);
                        }
                        let end = inline.text.len();
                        inline.links.push((start..end, url));
                    }
                }
                _ => {}
            },
            Event::Text(text) => push_text(&mut inline, &formats, &text),
            Event::Code(text) => {
                formats.push(Format {
                    code: true,
                    ..Format::default()
                });
                push_text(&mut inline, &formats, &text);
                formats.pop();
            }
            Event::SoftBreak => push_text(&mut inline, &formats, " "),
            Event::HardBreak => push_text(&mut inline, &formats, "\n"),
            Event::Rule => {
                flush(&mut stack, &mut inline, None);
                push_block(&mut stack, Block::Rule);
            }
            Event::TaskListMarker(checked) => {
                if let Some(Open::Item(item)) = stack.last_mut() {
                    item.checked = Some(checked);
                }
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                let text = strip_html(&html);
                if !text.is_empty() {
                    push_text(&mut inline, &formats, &text);
                }
            }
            _ => {}
        }
    }
    flush(&mut stack, &mut inline, None);
    match stack.into_iter().next() {
        Some(Open::Root(blocks)) => blocks,
        _ => Vec::new(),
    }
}

/// The text of an HTML fragment: comments and tags removed, `<br>` as a line
/// break.
fn strip_html(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let Some(end) = rest.find('>') else {
            out.push_str(rest);
            rest = "";
            break;
        };
        let tag = rest[1..end].trim().trim_end_matches('/').trim();
        if tag.eq_ignore_ascii_case("br") {
            out.push('\n');
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    // Block HTML ends with a newline that isn't content.
    out.trim_end_matches('\n').to_owned()
}

// ---------------------------------------------------------------------------
// Rendering

struct Renderer<'a> {
    gap: Rems,
    mono: SharedString,
    next_id: &'a mut std::ops::RangeFrom<usize>,
}

impl Renderer<'_> {
    fn id(&mut self) -> ElementId {
        ElementId::Integer(self.next_id.next().unwrap_or_default() as u64)
    }

    fn blocks(&mut self, blocks: &[Block], window: &mut Window) -> Vec<AnyElement> {
        blocks
            .iter()
            .map(|block| self.block(block, window))
            .collect()
    }

    fn block(&mut self, block: &Block, window: &mut Window) -> AnyElement {
        match block {
            Block::Heading(level, inline) => {
                let size = match level {
                    1 => 16.,
                    2 => 14.,
                    3 => 13.,
                    _ => 12.,
                };
                div()
                    .text_size(px(size))
                    .line_height(relative(1.3))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.text(inline, TEXT, window))
                    .into_any_element()
            }
            Block::Paragraph(inline) => self.text(inline, TEXT, window),
            Block::Code { language, text } => self.code(language.as_deref(), text),
            Block::Quote(blocks) => {
                let children = self.blocks(blocks, window);
                div()
                    .flex()
                    .flex_col()
                    .gap(self.gap)
                    .pl(px(8.))
                    .border_l(px(QUOTE_BAR))
                    .border_color(rgb(CONTROL_BORDER))
                    .text_color(rgb(MUTED))
                    .children(children)
                    .into_any_element()
            }
            Block::List { start, items } => {
                let rows = items
                    .iter()
                    .enumerate()
                    .map(|(ix, item)| {
                        let marker = match (item.checked, start) {
                            (Some(true), _) => "☑".to_owned(),
                            (Some(false), _) => "☐".to_owned(),
                            (None, Some(start)) => format!("{}.", start + ix as u64),
                            (None, None) => "•".to_owned(),
                        };
                        let children = self.blocks(&item.blocks, window);
                        row()
                            .items_start()
                            .gap_0()
                            .child(
                                div()
                                    .w(px(LIST_INDENT))
                                    .flex_shrink_0()
                                    .text_color(rgb(MUTED))
                                    .child(marker),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(self.gap)
                                    .children(children),
                            )
                    })
                    .collect::<Vec<_>>();
                div()
                    .flex()
                    .flex_col()
                    .gap(self.gap)
                    .children(rows)
                    .into_any_element()
            }
            Block::Table { aligns, head, rows } => self.table(aligns, head, rows, window),
            Block::Rule => div()
                .h(px(1.))
                .my(px(2.))
                .bg(rgb(BORDER))
                .into_any_element(),
        }
    }

    fn code(&mut self, language: Option<&str>, text: &str) -> AnyElement {
        let mut highlights = Vec::new();
        if let Some(language) = language {
            let mut highlighter = SyntaxHighlighter::new(&language_name(language));
            for (range, name) in highlighter.capture_names(text) {
                if let Some(style) = syntax_style(&name) {
                    highlights.push((range, style));
                }
            }
        }
        let id = self.id();
        div()
            .id(id)
            .w_full()
            .overflow_x_scroll()
            .p(px(8.))
            .rounded(px(CONTROL_RADIUS))
            .bg(rgb(HOVER))
            .font_family(self.mono.clone())
            .text_color(rgb(TEXT))
            .whitespace_nowrap()
            .child(StyledText::new(text.to_owned()).with_highlights(highlights))
            .into_any_element()
    }

    fn table(
        &mut self,
        aligns: &[Alignment],
        head: &[Inline],
        rows: &[Vec<Inline>],
        window: &mut Window,
    ) -> AnyElement {
        let mut row_element = |cells: &[Inline], header: bool, this: &mut Self| {
            let cells = cells
                .iter()
                .enumerate()
                .map(|(ix, cell)| {
                    let text = this.text(cell, TEXT, window);
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .px(px(6.))
                        .py(px(3.))
                        .when(ix > 0, |d| d.border_l_1().border_color(rgb(BORDER)))
                        .map(|d| match aligns.get(ix) {
                            Some(Alignment::Center) => d.justify_center(),
                            Some(Alignment::Right) => d.justify_end(),
                            _ => d,
                        })
                        .when(header, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(text)
                })
                .collect::<Vec<_>>();
            div()
                .flex()
                .when(header, |d| d.bg(rgb(SUBPANEL)))
                .children(cells)
        };
        let mut lines = vec![row_element(head, true, self)];
        for cells in rows {
            lines.push(
                row_element(cells, false, self)
                    .border_t_1()
                    .border_color(rgb(BORDER)),
            );
        }
        div()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(BORDER))
            .rounded(px(CONTROL_RADIUS))
            .overflow_hidden()
            .children(lines)
            .into_any_element()
    }

    /// Inline text: formatting as text runs, links clickable.
    fn text(&mut self, inline: &Inline, color: u32, window: &mut Window) -> AnyElement {
        let base = window.text_style();
        let body = Font {
            family: UI_FONT.into(),
            ..base.font()
        };
        let color: Hsla = rgb(color).into();
        // Split the text at every span and link boundary, then style each piece.
        let mut cuts = vec![0, inline.text.len()];
        for (range, _) in &inline.spans {
            cuts.extend([range.start, range.end]);
        }
        for (range, _) in &inline.links {
            cuts.extend([range.start, range.end]);
        }
        cuts.sort_unstable();
        cuts.dedup();
        let runs = cuts
            .windows(2)
            .filter(|cut| cut[0] < cut[1])
            .map(|cut| {
                let piece = cut[0]..cut[1];
                let covers =
                    |range: &Range<usize>| range.start <= piece.start && piece.end <= range.end;
                let format = inline.spans.iter().filter(|(range, _)| covers(range)).fold(
                    Format::default(),
                    |a, (_, b)| Format {
                        strong: a.strong || b.strong,
                        emphasis: a.emphasis || b.emphasis,
                        strikethrough: a.strikethrough || b.strikethrough,
                        code: a.code || b.code,
                    },
                );
                let link = inline.links.iter().any(|(range, _)| covers(range));
                let mut font = if format.code {
                    Font {
                        family: self.mono.clone(),
                        ..body.clone()
                    }
                } else {
                    body.clone()
                };
                if format.strong {
                    font.weight = FontWeight::SEMIBOLD;
                }
                if format.emphasis {
                    font.style = FontStyle::Italic;
                }
                TextRun {
                    len: piece.len(),
                    font,
                    color: if link { rgb(0xffffff).into() } else { color },
                    background_color: format.code.then(|| rgb(HOVER).into()),
                    underline: link.then(|| UnderlineStyle {
                        thickness: px(1.),
                        color: Some(rgb(MUTED).into()),
                        wavy: false,
                    }),
                    strikethrough: format.strikethrough.then(|| StrikethroughStyle {
                        thickness: px(1.),
                        color: Some(color),
                    }),
                }
            })
            .collect();
        let text = StyledText::new(inline.text.clone()).with_runs(runs);
        if inline.links.is_empty() {
            return div().min_w_0().child(text).into_any_element();
        }
        let (ranges, urls): (Vec<_>, Vec<_>) = inline.links.iter().cloned().unzip();
        let id = self.id();
        div()
            .min_w_0()
            .child(
                InteractiveText::new(id, text).on_click(ranges, move |ix, _, cx| {
                    if let Some(url) = urls.get(ix) {
                        cx.open_url(url);
                    }
                }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Block, Format, Inline, Item, parse, strip_html};

    fn paragraph(text: &str) -> Block {
        Block::Paragraph(Inline {
            text: text.into(),
            ..Inline::default()
        })
    }

    #[test]
    fn paragraphs_headings_and_formatting() {
        let blocks = parse("# Title\n\nSome **bold** and `code`.\nNext line.");
        assert_eq!(blocks.len(), 2);
        let Block::Heading(1, title) = &blocks[0] else {
            panic!("{blocks:?}")
        };
        assert_eq!(title.text, "Title");
        let Block::Paragraph(body) = &blocks[1] else {
            panic!("{blocks:?}")
        };
        assert_eq!(body.text, "Some bold and code. Next line.");
        let format = |needle: &str| {
            let start = body.text.find(needle).unwrap();
            body.spans
                .iter()
                .find(|(range, _)| range.start == start)
                .map(|(_, format)| *format)
        };
        assert!(format("bold").unwrap().strong);
        assert!(format("code").unwrap().code);
        assert_eq!(format("Some"), None::<Format>);
    }

    #[test]
    fn lists_tasks_quotes_and_code() {
        let source =
            "- [x] done\n- [ ] todo\n\n1. one\n2. two\n\n> quoted\n\n```rust\nfn main() {}\n```\n";
        let blocks = parse(source);
        let Block::List { start: None, items } = &blocks[0] else {
            panic!("{blocks:?}")
        };
        assert_eq!(
            items[0],
            Item {
                checked: Some(true),
                blocks: vec![paragraph("done")],
            }
        );
        assert_eq!(items[1].checked, Some(false));
        let Block::List {
            start: Some(1),
            items,
        } = &blocks[1]
        else {
            panic!("{blocks:?}")
        };
        assert_eq!(items[1].blocks, vec![paragraph("two")]);
        assert_eq!(blocks[2], Block::Quote(vec![paragraph("quoted")]));
        assert_eq!(
            blocks[3],
            Block::Code {
                language: Some("rust".into()),
                text: "fn main() {}".into(),
            }
        );
    }

    #[test]
    fn tables_and_links() {
        let blocks = parse("| a | b |\n|---|--:|\n| [x](https://x.dev) | 2 |\n");
        let Block::Table { head, rows, .. } = &blocks[0] else {
            panic!("{blocks:?}")
        };
        assert_eq!(head.len(), 2);
        assert_eq!(rows[0][0].text, "x");
        assert_eq!(rows[0][0].links[0], (0..1, "https://x.dev".into()));
    }

    #[test]
    fn html_comments_are_dropped_and_br_breaks() {
        assert_eq!(strip_html("<!-- template -->"), "");
        assert_eq!(strip_html("a<br>b<br/>c"), "a\nb\nc");
        assert_eq!(strip_html("<details><summary>More</summary>"), "More");
        assert_eq!(
            parse("<!-- Describe your change -->\n\nHello"),
            vec![paragraph("Hello")]
        );
    }
}

#[cfg(test)]
mod render_tests {
    use gpui::{Context, IntoElement, Render, TestAppContext, Window, div, prelude::*, px, rems};

    const SOURCE: &str = "## Summary\n\nFixes **two** bugs in `diff`, see [#30](https://example.com/30).\n\n<!-- template -->\n\n- [x] tests\n- nested\n  1. one\n  2. two\n\n> note\n\n```rust\nfn main() { println!(\"hi\"); }\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n---\n\n![logo](https://example.com/logo.png)\n";

    struct Host;

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(444.))
                .debug_selector(|| "markdown".into())
                .child(super::markdown("md", SOURCE, rems(0.125)))
        }
    }

    #[gpui::test]
    fn a_full_description_lays_out(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Host);
        cx.run_until_parked();
        let bounds = cx.debug_bounds("markdown").unwrap();
        assert!(bounds.size.height > px(100.), "{bounds:?}");
    }
}
