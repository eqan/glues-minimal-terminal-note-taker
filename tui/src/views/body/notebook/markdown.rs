use {
    crate::theme::THEME,
    pulldown_cmark::{
        Alignment as MarkdownAlignment, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
    },
    ratatui::{
        style::{Color, Modifier, Style},
        text::{Line, Span, Text},
    },
    std::{
        collections::HashMap,
        panic::{AssertUnwindSafe, catch_unwind},
        path::{Path, PathBuf},
        sync::{Mutex, OnceLock},
        time::SystemTime,
    },
};

#[cfg(test)]
fn render(markdown: &str) -> Text<'static> {
    render_with_images(markdown, None, 64, 64)
}

pub(super) fn render_with_images(
    markdown: &str,
    notebook_path: Option<&Path>,
    max_image_width: u16,
    max_table_width: u16,
) -> Text<'static> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_GFM);
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_SMART_PUNCTUATION);
    options.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    options.insert(Options::ENABLE_YAML_STYLE_METADATA_BLOCKS);
    options.insert(Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS);
    options.insert(Options::ENABLE_MATH);
    options.insert(Options::ENABLE_DEFINITION_LIST);
    options.insert(Options::ENABLE_SUPERSCRIPT);
    options.insert(Options::ENABLE_SUBSCRIPT);
    options.insert(Options::ENABLE_WIKILINKS);

    let mut lines = Vec::new();
    let mut current = Vec::new();
    let mut styles = vec![Style::default().fg(THEME.text)];
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut table_headers: Vec<Vec<Span<'static>>> = Vec::new();
    let mut table_row: Vec<Vec<Span<'static>>> = Vec::new();
    let mut table_rows: Vec<Vec<Vec<Span<'static>>>> = Vec::new();
    let mut table_alignments = Vec::new();
    let mut blockquote_depth = 0;
    let mut skip_image_alt = false;
    let flush = |lines: &mut Vec<Line<'static>>, current: &mut Vec<Span<'static>>| {
        if current.is_empty() {
            return;
        }
        lines.push(Line::from(std::mem::take(current)));
    };
    let normalized = normalize_split_table_header(markdown);
    let mut events = Parser::new_ext(&normalized, options).peekable();
    while let Some(event) = events.next() {
        match event {
            Event::Start(tag) => match tag {
                Tag::Table(alignments) => {
                    flush(&mut lines, &mut current);
                    table_headers.clear();
                    table_row.clear();
                    table_rows.clear();
                    table_alignments = alignments;
                }
                Tag::Heading { level, .. } => styles.push(heading_style(level)),
                Tag::BlockQuote(_) => {
                    blockquote_depth += 1;
                    styles.push(
                        Style::default()
                            .fg(THEME.text_secondary)
                            .add_modifier(Modifier::ITALIC),
                    );
                }
                Tag::List(start) => lists.push(start),
                Tag::Item => {
                    let is_task = matches!(events.peek(), Some(Event::TaskListMarker(_)));
                    if !is_task {
                        let marker = match lists.last_mut() {
                            Some(Some(next)) => {
                                let marker = format!("{next}. ");
                                *next += 1;
                                marker
                            }
                            _ => "• ".to_owned(),
                        };
                        current.push(Span::styled(marker, Style::default().fg(THEME.accent)));
                    }
                }
                Tag::CodeBlock(_) => {
                    styles.push(Style::default().fg(THEME.text_secondary).bg(THEME.surface));
                }
                Tag::MetadataBlock(_) => {
                    flush(&mut lines, &mut current);
                    styles.push(Style::default().fg(THEME.text_secondary).bg(THEME.surface));
                }
                Tag::FootnoteDefinition(label) => {
                    flush(&mut lines, &mut current);
                    current.push(Span::styled(
                        format!("[{}]: ", label),
                        Style::default()
                            .fg(THEME.accent_text)
                            .add_modifier(Modifier::BOLD),
                    ));
                }
                Tag::Emphasis => styles.push(current_style(&styles).add_modifier(Modifier::ITALIC)),
                Tag::Strong => styles.push(current_style(&styles).add_modifier(Modifier::BOLD)),
                Tag::Strikethrough => {
                    styles.push(current_style(&styles).add_modifier(Modifier::CROSSED_OUT));
                }
                Tag::Superscript => {
                    current.push(Span::styled("^{", Style::default().fg(THEME.accent)));
                    styles.push(current_style(&styles).add_modifier(Modifier::DIM));
                }
                Tag::Subscript => {
                    current.push(Span::styled("_{", Style::default().fg(THEME.accent)));
                    styles.push(current_style(&styles).add_modifier(Modifier::DIM));
                }
                Tag::Link { .. } => styles.push(
                    current_style(&styles)
                        .fg(THEME.accent_text)
                        .add_modifier(Modifier::UNDERLINED),
                ),
                Tag::Image { dest_url, .. } => {
                    flush(&mut lines, &mut current);
                    if let Some(image_path) =
                        notebook_path.and_then(|base| resolve_local_image(base, &dest_url))
                        && let Some(image_lines) = rasterized_image(&image_path, max_image_width)
                    {
                        blank_line(&mut lines);
                        lines.extend(image_lines);
                        blank_line(&mut lines);
                        skip_image_alt = true;
                    } else {
                        current.push(Span::styled("▧ ", Style::default().fg(THEME.accent)));
                        skip_image_alt = false;
                    }
                }
                Tag::TableHead => {
                    if !current.is_empty() {
                        flush(&mut lines, &mut current);
                    }
                    table_row.clear();
                }
                Tag::TableRow => table_row.clear(),
                Tag::TableCell => current.clear(),
                Tag::DefinitionListTitle => {
                    styles.push(current_style(&styles).add_modifier(Modifier::BOLD));
                }
                Tag::DefinitionListDefinition => {
                    current.push(Span::styled("  • ", Style::default().fg(THEME.accent)));
                }
                Tag::Paragraph if blockquote_depth > 0 => {
                    current.push(Span::styled(
                        "│ ".repeat(blockquote_depth),
                        Style::default().fg(THEME.accent),
                    ));
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::TableCell => table_row.push(std::mem::take(&mut current)),
                TagEnd::Paragraph => {
                    flush(&mut lines, &mut current);
                    if lists.is_empty() {
                        blank_line(&mut lines);
                    }
                }
                TagEnd::Heading(_) => {
                    styles.pop();
                    flush(&mut lines, &mut current);
                    blank_line(&mut lines);
                }
                TagEnd::Item => flush(&mut lines, &mut current),
                TagEnd::List(_) => {
                    lists.pop();
                    flush(&mut lines, &mut current);
                    blank_line(&mut lines);
                }
                TagEnd::BlockQuote(_) => {
                    blockquote_depth = blockquote_depth.saturating_sub(1);
                    styles.pop();
                    flush(&mut lines, &mut current);
                    blank_line(&mut lines);
                }
                TagEnd::CodeBlock => {
                    styles.pop();
                    flush(&mut lines, &mut current);
                    blank_line(&mut lines);
                }
                TagEnd::MetadataBlock(_) => {
                    styles.pop();
                    flush(&mut lines, &mut current);
                    blank_line(&mut lines);
                }
                TagEnd::FootnoteDefinition => {
                    flush(&mut lines, &mut current);
                    blank_line(&mut lines);
                }
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link => {
                    styles.pop();
                }
                TagEnd::Superscript => {
                    styles.pop();
                    current.push(Span::styled("}", Style::default().fg(THEME.accent)));
                }
                TagEnd::Subscript => {
                    styles.pop();
                    current.push(Span::styled("}", Style::default().fg(THEME.accent)));
                }
                TagEnd::DefinitionListTitle => {
                    styles.pop();
                    flush(&mut lines, &mut current);
                }
                TagEnd::DefinitionListDefinition => {
                    flush(&mut lines, &mut current);
                    blank_line(&mut lines);
                }
                TagEnd::DefinitionList => blank_line(&mut lines),
                TagEnd::TableHead => {
                    table_headers = std::mem::take(&mut table_row);
                }
                TagEnd::TableRow => table_rows.push(std::mem::take(&mut table_row)),
                TagEnd::Table => {
                    render_table(
                        &mut lines,
                        &table_headers,
                        std::mem::take(&mut table_rows),
                        &table_alignments,
                        usize::from(max_table_width),
                    );
                    flush(&mut lines, &mut current);
                    blank_line(&mut lines);
                }
                TagEnd::Image => {
                    skip_image_alt = false;
                }
                _ => {}
            },
            Event::Text(text) => {
                if !skip_image_alt {
                    append_text(&mut lines, &mut current, &text, current_style(&styles));
                }
            }
            Event::Code(code) if !skip_image_alt => current.push(Span::styled(
                code.into_string(),
                Style::default().fg(THEME.accent_text).bg(THEME.surface),
            )),
            Event::InlineMath(math) | Event::DisplayMath(math) if !skip_image_alt => {
                current.push(Span::styled(
                    math.into_string(),
                    Style::default().fg(THEME.accent_text).bg(THEME.surface),
                ))
            }
            Event::Code(_) => {}
            Event::InlineMath(_) | Event::DisplayMath(_) => {}
            Event::Html(html) | Event::InlineHtml(html) => {
                if !skip_image_alt {
                    append_text(&mut lines, &mut current, &html, current_style(&styles));
                }
            }
            Event::SoftBreak if !skip_image_alt => current.push(Span::raw(" ")),
            Event::SoftBreak => {}
            Event::HardBreak if !skip_image_alt => flush(&mut lines, &mut current),
            Event::HardBreak => {}
            Event::Rule => {
                flush(&mut lines, &mut current);
                lines.push(Line::from(Span::styled(
                    "────────────────────────────────",
                    Style::default().fg(THEME.inactive_text),
                )));
                blank_line(&mut lines);
            }
            Event::TaskListMarker(checked) => current.push(Span::styled(
                if checked { "☑ " } else { "☐ " },
                Style::default().fg(THEME.accent),
            )),
            Event::FootnoteReference(name) => {
                current.push(Span::styled(format!("[{}]", name), current_style(&styles)))
            }
        }
    }

    flush(&mut lines, &mut current);
    while lines.last().is_some_and(|line| line.spans.is_empty()) {
        lines.pop();
    }
    Text::from(lines)
}

fn normalize_split_table_header(markdown: &str) -> String {
    let source_lines = markdown.lines().collect::<Vec<_>>();
    let mut output = Vec::with_capacity(source_lines.len());
    let mut index = 0;

    while index < source_lines.len() {
        if index + 2 < source_lines.len() {
            let header = source_lines[index].trim_end();
            let fragment = source_lines[index + 1].trim();
            let last_header_cell = header
                .trim_end_matches('|')
                .rsplit('|')
                .next()
                .unwrap_or_default()
                .trim_end();

            if header.matches('|').count() >= 2
                && header.ends_with('|')
                && fragment.chars().count() <= 2
                && !fragment.is_empty()
                && last_header_cell.ends_with(fragment)
                && is_table_separator(source_lines[index + 2])
            {
                output.push(source_lines[index]);
                index += 2;
                continue;
            }
        }

        output.push(source_lines[index]);
        index += 1;
    }

    output.join("\n")
}

fn is_table_separator(line: &str) -> bool {
    let line = line.trim().trim_matches('|');
    !line.is_empty()
        && line.split('|').all(|cell| {
            let cell = cell.trim().trim_matches(':');
            !cell.is_empty() && cell.chars().all(|character| character == '-')
        })
}

fn blank_line(lines: &mut Vec<Line<'static>>) {
    if !lines.last().is_some_and(|line| line.spans.is_empty()) {
        lines.push(Line::default());
    }
}

fn append_text(
    lines: &mut Vec<Line<'static>>,
    current: &mut Vec<Span<'static>>,
    text: &str,
    style: Style,
) {
    let mut parts = text.split('\n').peekable();
    while let Some(part) = parts.next() {
        if !part.is_empty() {
            current.push(Span::styled(part.to_owned(), style));
        }
        if parts.peek().is_some() {
            if current.is_empty() {
                lines.push(Line::default());
            } else {
                lines.push(Line::from(std::mem::take(current)));
            }
        }
    }
}

fn heading_style(level: HeadingLevel) -> Style {
    let color = match level {
        HeadingLevel::H1 => THEME.accent_text,
        HeadingLevel::H2 => THEME.highlight,
        _ => THEME.success_text,
    };
    Style::default().fg(color).add_modifier(Modifier::BOLD)
}

fn resolve_local_image(notebook_path: &Path, source: &str) -> Option<PathBuf> {
    let source = Path::new(source);
    if source.is_absolute() || source.to_string_lossy().contains("://") {
        return None;
    }

    let root = notebook_path.canonicalize().ok()?;
    let path = root.join(source).canonicalize().ok()?;
    path.starts_with(root).then_some(path)
}

type CachedImageLines = HashMap<(PathBuf, u16), (SystemTime, u64, Vec<Line<'static>>)>;
static IMAGE_LINE_CACHE: OnceLock<Mutex<CachedImageLines>> = OnceLock::new();

fn rasterized_image(path: &Path, max_width: u16) -> Option<Vec<Line<'static>>> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let file_size = metadata.len();
    let width = max_width.max(1);
    let key = (path.to_owned(), width);
    let cache = IMAGE_LINE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));

    if let Ok(cache) = cache.lock()
        && let Some((cached_modified, cached_size, lines)) = cache.get(&key)
        && *cached_modified == modified
        && *cached_size == file_size
    {
        return Some(lines.clone());
    }

    let decoded = catch_unwind(AssertUnwindSafe(|| {
        image::ImageReader::open(path)
            .map_err(|error| error.to_string())?
            .decode()
            .map_err(|error| error.to_string())
    }))
    .ok()?
    .ok()?;
    let resized = decoded.thumbnail(u32::from(width), 48).to_rgba8();
    let (image_width, image_height) = resized.dimensions();
    let mut lines = Vec::with_capacity(image_height.div_ceil(2) as usize);

    for y in (0..image_height).step_by(2) {
        let mut spans = Vec::with_capacity(image_width as usize);
        let lower_y = (y + 1).min(image_height - 1);
        for x in 0..image_width {
            let top = resized.get_pixel(x, y).0;
            let bottom = resized.get_pixel(x, lower_y).0;
            spans.push(Span::styled(
                "▀",
                Style::default()
                    .fg(Color::Rgb(top[0], top[1], top[2]))
                    .bg(Color::Rgb(bottom[0], bottom[1], bottom[2])),
            ));
        }
        lines.push(Line::from(spans));
    }

    if let Ok(mut cache) = cache.lock() {
        if cache.len() >= 64
            && let Some(oldest_key) = cache.keys().next().cloned()
        {
            cache.remove(&oldest_key);
        }
        cache.insert(key, (modified, file_size, lines.clone()));
    }

    Some(lines)
}

fn render_table(
    lines: &mut Vec<Line<'static>>,
    headers: &[Vec<Span<'static>>],
    rows: Vec<Vec<Vec<Span<'static>>>>,
    alignments: &[MarkdownAlignment],
    max_width: usize,
) {
    let column_count = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or_default());
    if column_count == 0 {
        return;
    }

    let mut natural_widths = vec![1; column_count];
    for (column, header) in headers.iter().enumerate() {
        natural_widths[column] = natural_widths[column].max(table_cell_width(header));
    }
    for row in &rows {
        for (column, cell) in row.iter().enumerate() {
            natural_widths[column] = natural_widths[column].max(table_cell_width(cell));
        }
    }

    let widths = allocate_table_widths(&natural_widths, max_width);
    let border_style = Style::default().fg(THEME.inactive_text);
    render_table_border(lines, &widths, '┌', '┬', '┐', border_style, None);
    render_table_content_row(lines, headers, &widths, alignments, true);
    render_table_border(
        lines,
        &widths,
        '├',
        '┼',
        '┤',
        Style::default().fg(THEME.accent),
        Some(alignments),
    );

    for row in &rows {
        render_table_content_row(lines, row, &widths, alignments, false);
    }

    render_table_border(lines, &widths, '└', '┴', '┘', border_style, None);
}

fn table_cell_width(spans: &[Span<'static>]) -> usize {
    let mut line_width = 0;
    let mut max_width = 0;
    for span in spans {
        for character in span.content.chars() {
            if character == '\n' {
                max_width = max_width.max(line_width);
                line_width = 0;
            } else {
                line_width += Span::raw(character.to_string()).width();
            }
        }
    }
    max_width.max(line_width)
}

fn allocate_table_widths(natural_widths: &[usize], max_width: usize) -> Vec<usize> {
    let count = natural_widths.len();
    let minimum_content_width = count;
    let content_budget = max_width
        .saturating_sub(count.saturating_mul(3).saturating_add(1))
        .max(minimum_content_width);
    let desired = natural_widths
        .iter()
        .map(|width| (*width).max(1))
        .collect::<Vec<_>>();
    let desired_total = desired.iter().sum::<usize>();
    if desired_total <= content_budget {
        return desired;
    }

    let mut widths = desired.clone();
    let mut order = (0..count).collect::<Vec<_>>();
    order.sort_unstable_by(|left, right| desired[*right].cmp(&desired[*left]));

    let mut excess = desired_total - content_budget;
    let mut active_columns = 1;
    let mut level = desired[order[0]];

    for next in 1..=count {
        let next_level = if next == count {
            1
        } else {
            desired[order[next]]
        };

        if next < count && next_level == level {
            active_columns += 1;
            continue;
        }

        let reduction = level.saturating_sub(next_level);
        let cost = reduction.saturating_mul(active_columns);
        if excess >= cost {
            for column in &order[..active_columns] {
                widths[*column] = next_level;
            }
            excess -= cost;
            level = next_level;
            if next < count {
                active_columns += 1;
            }
        } else {
            let even_reduction = excess / active_columns;
            let remainder = excess % active_columns;
            for (position, column) in order[..active_columns].iter().enumerate() {
                let extra = usize::from(position < remainder);
                widths[*column] = widths[*column].saturating_sub(even_reduction + extra);
            }
            break;
        }
    }

    widths
}

fn render_table_border(
    lines: &mut Vec<Line<'static>>,
    widths: &[usize],
    left: char,
    join: char,
    right: char,
    style: Style,
    alignments: Option<&[MarkdownAlignment]>,
) {
    let mut spans = vec![Span::styled(left.to_string(), style)];
    for (column, width) in widths.iter().enumerate() {
        let (left_marker, right_marker) = match alignments.and_then(|values| values.get(column)) {
            Some(MarkdownAlignment::Left) => (1, 0),
            Some(MarkdownAlignment::Center) => (1, 1),
            Some(MarkdownAlignment::Right) => (0, 1),
            _ => (0, 0),
        };
        let segment_width = width + 2;
        let dashes = segment_width.saturating_sub(left_marker + right_marker);
        let mut segment = String::new();
        if left_marker > 0 {
            segment.push(':');
        }
        segment.push_str(&"─".repeat(dashes));
        if right_marker > 0 {
            segment.push(':');
        }
        spans.push(Span::styled(segment, style));
        spans.push(Span::styled(
            if column + 1 == widths.len() {
                right.to_string()
            } else {
                join.to_string()
            },
            style,
        ));
    }
    lines.push(Line::from(spans));
}

fn render_table_content_row(
    lines: &mut Vec<Line<'static>>,
    cells: &[Vec<Span<'static>>],
    widths: &[usize],
    alignments: &[MarkdownAlignment],
    header: bool,
) {
    let wrapped_cells = widths
        .iter()
        .enumerate()
        .map(|(column, width)| {
            cells
                .get(column)
                .map(|cell| wrap_table_cell(cell, *width))
                .unwrap_or_else(|| vec![Vec::new()])
        })
        .collect::<Vec<_>>();
    let row_height = wrapped_cells.iter().map(Vec::len).max().unwrap_or(1);
    let border_style = Style::default().fg(THEME.inactive_text);

    for row in 0..row_height {
        let mut output = vec![Span::styled("│", border_style)];
        for (column, width) in widths.iter().enumerate() {
            let background = if header {
                THEME.surface
            } else {
                THEME.background
            };
            let padding_style = Style::default().bg(background);
            let cell_line = wrapped_cells[column].get(row).cloned().unwrap_or_default();
            let content_width = Line::from(cell_line.clone()).width().min(*width);
            let extra = width.saturating_sub(content_width);
            let alignment = alignments
                .get(column)
                .copied()
                .unwrap_or(MarkdownAlignment::None);
            let left_padding = match alignment {
                MarkdownAlignment::Right => extra,
                MarkdownAlignment::Center => extra / 2,
                _ => 0,
            };
            let right_padding = extra.saturating_sub(left_padding);

            output.push(Span::styled(" ".to_owned(), padding_style));
            if left_padding > 0 {
                output.push(Span::styled(" ".repeat(left_padding), padding_style));
            }
            output.extend(cell_line.into_iter().map(|span| {
                if header {
                    Span::styled(
                        span.content,
                        span.style
                            .fg(THEME.accent_text)
                            .bg(THEME.surface)
                            .add_modifier(Modifier::BOLD),
                    )
                } else {
                    span
                }
            }));
            if right_padding > 0 {
                output.push(Span::styled(" ".repeat(right_padding), padding_style));
            }
            output.push(Span::styled(" ", padding_style));
            output.push(Span::styled("│", border_style));
        }
        lines.push(Line::from(output));
    }
}

fn wrap_table_cell(spans: &[Span<'static>], width: usize) -> Vec<Vec<Span<'static>>> {
    let mut lines: Vec<Vec<Span<'static>>> = vec![Vec::new()];
    let mut line_width = 0usize;
    let mut just_wrapped = false;

    for span in spans {
        for character in span.content.chars() {
            if character == '\n' {
                lines.push(Vec::new());
                line_width = 0;
                just_wrapped = true;
                continue;
            }

            let character_width = Span::raw(character.to_string()).width();
            if line_width > 0 && line_width.saturating_add(character_width) > width {
                lines.push(Vec::new());
                line_width = 0;
                just_wrapped = true;
            }
            if just_wrapped && character.is_whitespace() {
                continue;
            }
            just_wrapped = false;

            if let Some(last) = lines.last_mut()
                && let Some(previous) = last.last_mut()
                && previous.style == span.style
            {
                previous.content.to_mut().push(character);
            } else {
                lines
                    .last_mut()
                    .expect("table cell always has a line")
                    .push(Span::styled(character.to_string(), span.style));
            }
            line_width = line_width.saturating_add(character_width);
        }
    }

    lines
}

fn current_style(styles: &[Style]) -> Style {
    styles
        .last()
        .copied()
        .unwrap_or_else(|| Style::default().fg(THEME.text))
}

#[cfg(test)]
mod tests {
    use super::render;

    fn line_text(text: &ratatui::text::Text<'static>) -> Vec<String> {
        text.lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn renders_blocks_and_nested_inline_formatting() {
        let rendered = line_text(&render(
            "# Heading\n\nA **bold _nested_ word** and [link](https://example.com).\n\n> quoted",
        ));
        assert_eq!(rendered[0], "Heading");
        assert_eq!(rendered[2], "A bold nested word and link.");
        assert_eq!(rendered[4], "│ quoted");
    }

    #[test]
    fn splits_fenced_code_into_terminal_rows() {
        let rendered = line_text(&render("```rust\nlet a = 1;\nlet b = 2;\n```"));
        assert_eq!(rendered, ["let a = 1;", "let b = 2;"]);
    }

    #[test]
    fn renders_ordered_and_task_lists_without_extra_bullets() {
        let rendered = line_text(&render("1. first\n2. second\n\n- [x] done\n- [ ] todo"));
        assert_eq!(rendered, ["1. first", "2. second", "", "☑ done", "☐ todo"]);
    }

    #[test]
    fn renders_tables_as_aligned_columns_in_a_narrow_pane() {
        let rendered = line_text(&render(
            "| Programme | Ranking | Assessment |\n|---|---:|---|\n| Alpha Robotics | #73 | Strong research and practical work |\n| Beta Vision | #120 | Focuses on perception |",
        ));
        assert!(rendered[0].starts_with('┌'));
        assert!(rendered.iter().any(|line| line.contains("Programme")
            && line.contains("Ranking")
            && line.contains("Assessment")));
        assert!(
            rendered
                .iter()
                .any(|line| line.contains("Alpha Robotics") && line.contains("#73"))
        );
        assert!(rendered.iter().any(|line| line.contains("Strong research")));
        assert!(
            rendered
                .iter()
                .any(|line| line.contains("Beta Vision") && line.contains("#120"))
        );
        assert!(
            rendered
                .iter()
                .any(|line| line.contains("Focuses on perception"))
        );
        assert!(rendered.last().is_some_and(|line| line.starts_with('└')));
    }

    #[test]
    fn repairs_the_split_duplicate_suffix_in_the_saved_chart_header() {
        let rendered = line_text(&render(
            "| Programme | Assessment for you |\nu\n|---|---|\n| Robotics | Good fit |",
        ));
        assert!(
            rendered
                .iter()
                .any(|line| line.contains("Programme") && line.contains("Assessment for you"))
        );
        assert!(
            rendered
                .iter()
                .any(|line| line.contains("Robotics") && line.contains("Good fit"))
        );
    }

    #[test]
    fn parses_strikethrough_subscript_superscript_and_math() {
        let rendered = line_text(&render(
            "~~old~~ ~subscript~ and ^superscript^ and $y = mx + b$.",
        ));
        assert_eq!(
            rendered,
            ["old _{subscript} and ^{superscript} and y = mx + b."]
        );
    }
}
