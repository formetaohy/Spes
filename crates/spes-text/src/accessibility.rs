use crate::engine::{ShapeBrush, TextDisplayMap, TextEngine, TextFormat, transform_text};
use crate::rich::RichLeafLayout;
use parley::Layout;
use spes_color::Color;
use spes_geometry::Rect;
use std::ops::Range;

pub const MAX_TEXT_RUN_CLUSTERS: usize = 255;

#[derive(Clone, Debug)]
pub(crate) struct ShapedCluster {
    pub range: Range<usize>,
    pub x: f32,
    pub width: f32,
    pub span: usize,
    pub rtl: bool,
    pub word_boundary: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ShapedLine {
    pub range: Range<usize>,
    pub x: f32,
    pub top: f32,
    pub bottom: f32,
    pub clusters: Vec<ShapedCluster>,
}

pub(crate) fn collect_lines(layout: &Layout<ShapeBrush>) -> Vec<ShapedLine> {
    let mut lines = Vec::with_capacity(layout.len());
    for line in layout.lines() {
        let metrics = line.metrics();
        let x = metrics.offset + metrics.inline_min_coord;
        let top = metrics.block_min_coord;
        let bottom = top + metrics.line_height.max(metrics.block_max_coord - top);
        let mut cursor = x;
        let mut clusters = Vec::new();
        for run in line.runs() {
            for cluster in run.visual_clusters() {
                let width = cluster.advance();
                clusters.push(ShapedCluster {
                    range: cluster.text_range(),
                    x: cursor,
                    width,
                    span: cluster.style().brush.metadata,
                    rtl: cluster.is_rtl(),
                    word_boundary: cluster.is_word_boundary(),
                });
                cursor += width;
            }
        }
        clusters.sort_by_key(|cluster| cluster.range.start);
        lines.push(ShapedLine {
            range: line.text_range(),
            x,
            top,
            bottom,
            clusters,
        });
    }
    lines
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextAccessibilityStyle {
    pub format: TextFormat,
    pub background: Option<Color>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextRunFragment {
    pub value: String,
    pub bounds: Rect,
    pub rtl: bool,
    pub format: TextFormat,
    pub background: Option<Color>,
    pub character_lengths: Vec<u8>,
    pub character_positions: Vec<f32>,
    pub character_widths: Vec<f32>,
    pub word_starts: Vec<u8>,
    pub source: Range<usize>,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextAccessibilityLayout {
    pub runs: Vec<TextRunFragment>,
    pub lines: usize,
}

fn line_height(format: &TextFormat) -> f32 {
    format.line_height.unwrap_or(format.size * 1.25)
}

fn fragment(
    text: &str,
    line: &ShapedLine,
    line_index: usize,
    clusters: &[ShapedCluster],
    style: &TextAccessibilityStyle,
    rtl: bool,
) -> TextRunFragment {
    let first = clusters.first().expect("a fragment carries clusters");
    let last = clusters.last().expect("a fragment carries clusters");
    let source = first.range.start..last.range.end;
    let mut value = String::new();
    let mut character_lengths = Vec::with_capacity(clusters.len());
    let mut cursor = source.start;
    for cluster in clusters {
        assert_eq!(
            cluster.range.start, cursor,
            "text run clusters cover the source text contiguously"
        );
        cursor = cluster.range.end;
        value.push_str(&text[cluster.range.clone()]);
        character_lengths.push(
            u8::try_from(cluster.range.end - cluster.range.start)
                .expect("a grapheme cluster fits in an accessibility character length"),
        );
    }
    assert_eq!(
        value.len(),
        source.len(),
        "a text run value matches its source byte range"
    );
    let min_x = clusters
        .iter()
        .map(|cluster| cluster.x)
        .fold(f32::INFINITY, f32::min);
    let max_x = clusters
        .iter()
        .map(|cluster| cluster.x + cluster.width)
        .fold(f32::NEG_INFINITY, f32::max);
    let bounds = Rect::new(
        min_x,
        line.top,
        (max_x - min_x).max(0.0),
        line.bottom - line.top,
    );
    let mut character_positions = Vec::with_capacity(clusters.len());
    let mut character_widths = Vec::with_capacity(clusters.len());
    let mut word_starts = Vec::new();
    for (index, cluster) in clusters.iter().enumerate() {
        let position = if rtl {
            max_x - (cluster.x + cluster.width)
        } else {
            cluster.x - min_x
        };
        character_positions.push(position);
        character_widths.push(cluster.width);
        if cluster.word_boundary {
            word_starts.push(
                u8::try_from(index).expect("a text run holds at most 255 character clusters"),
            );
        }
    }
    TextRunFragment {
        value,
        bounds,
        rtl,
        format: style.format.clone(),
        background: style.background,
        character_lengths,
        character_positions,
        character_widths,
        word_starts,
        source,
        line: line_index,
    }
}

fn empty_fragment(
    line: &ShapedLine,
    line_index: usize,
    style: &TextAccessibilityStyle,
    source: Range<usize>,
) -> TextRunFragment {
    TextRunFragment {
        value: String::new(),
        bounds: Rect::new(line.x, line.top, 0.0, (line.bottom - line.top).max(0.0)),
        rtl: false,
        format: style.format.clone(),
        background: style.background,
        character_lengths: Vec::new(),
        character_positions: Vec::new(),
        character_widths: Vec::new(),
        word_starts: Vec::new(),
        source,
        line: line_index,
    }
}

pub(crate) fn build_runs(
    text: &str,
    lines: &[ShapedLine],
    styles: &[TextAccessibilityStyle],
) -> TextAccessibilityLayout {
    assert!(
        !styles.is_empty(),
        "laid out text carries at least one style span"
    );
    let synthetic;
    let lines = if lines.is_empty() {
        assert!(text.is_empty(), "non-empty text has shaped layout lines");
        let height = line_height(&styles[0].format);
        synthetic = vec![ShapedLine {
            range: 0..0,
            x: 0.0,
            top: 0.0,
            bottom: height,
            clusters: Vec::new(),
        }];
        synthetic.as_slice()
    } else {
        lines
    };
    let mut runs = Vec::new();
    for (line_index, line) in lines.iter().enumerate() {
        if line.clusters.is_empty() {
            runs.push(empty_fragment(
                line,
                line_index,
                &styles[0],
                line.range.start..line.range.start,
            ));
            continue;
        }
        let mut start = 0usize;
        while start < line.clusters.len() {
            let head = &line.clusters[start];
            let style = &styles[head.span];
            let mut end = start + 1;
            while end < line.clusters.len() && end - start < MAX_TEXT_RUN_CLUSTERS {
                let next = &line.clusters[end];
                let next_style = &styles[next.span];
                if next.rtl != head.rtl
                    || next_style.format != style.format
                    || next_style.background != style.background
                {
                    break;
                }
                end += 1;
            }
            runs.push(fragment(
                text,
                line,
                line_index,
                &line.clusters[start..end],
                style,
                head.rtl,
            ));
            start = end;
        }
    }
    TextAccessibilityLayout {
        runs,
        lines: lines.len(),
    }
}

pub fn layout_text_accessibility(
    engine: &mut TextEngine,
    spans: &[(&str, &TextFormat)],
    width: Option<f32>,
) -> TextAccessibilityLayout {
    assert!(!spans.is_empty(), "laid out text carries at least one span");
    let original: String = spans.iter().map(|(content, _)| *content).collect();
    let base_transform = spans[0].1.transform;
    let display = TextDisplayMap::new(&original, base_transform, false);
    let text = display
        .as_ref()
        .map_or_else(|| original.clone(), |map| map.display.clone());
    let styles: Vec<TextAccessibilityStyle> = spans
        .iter()
        .map(|(_, format)| TextAccessibilityStyle {
            format: (*format).clone(),
            background: None,
        })
        .collect();
    let layout = engine.build_parley_layout(spans, width);
    let lines = collect_lines(&layout);
    build_runs(&text, &lines, &styles)
}

pub(crate) fn rich_leaf_accessibility(leaf: &RichLeafLayout) -> TextAccessibilityLayout {
    let styles: Vec<TextAccessibilityStyle> = leaf
        .spans
        .iter()
        .map(|span| TextAccessibilityStyle {
            format: span.format.clone(),
            background: span.background,
        })
        .collect();
    let text = transform_text(&leaf.text, leaf.format.transform);
    build_runs(&text, &leaf.shaped.lines, &styles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::TextDirection;
    use unicode_segmentation::UnicodeSegmentation;

    fn format() -> TextFormat {
        TextFormat {
            size: 16.0,
            color: Some(Color::WHITE),
            ..TextFormat::default()
        }
    }

    fn check_fragment_invariants(layout: &TextAccessibilityLayout) {
        for run in &layout.runs {
            assert_eq!(run.character_lengths.len(), run.character_positions.len());
            assert_eq!(run.character_lengths.len(), run.character_widths.len());
            assert!(
                run.character_lengths
                    .iter()
                    .map(|length| usize::from(*length))
                    .sum::<usize>()
                    == run.value.len()
            );
            assert!(run.character_lengths.len() <= MAX_TEXT_RUN_CLUSTERS);
            assert!(run.word_starts.windows(2).all(|pair| pair[0] < pair[1]));
            assert!(
                run.word_starts
                    .iter()
                    .all(|start| usize::from(*start) < run.character_lengths.len())
            );
            assert!(
                run.character_positions
                    .iter()
                    .all(|value| value.is_finite())
            );
            assert!(run.character_widths.iter().all(|value| *value >= 0.0));
        }
    }

    #[test]
    fn splits_long_lines_into_bounded_clusters() {
        let mut engine = TextEngine::new();
        let text = "word ".repeat(80);
        let style = format();
        let layout = layout_text_accessibility(&mut engine, &[(&text, &style)], None);
        assert_eq!(layout.lines, 1);
        assert!(layout.runs.len() >= 2);
        let joined: String = layout.runs.iter().map(|run| run.value.as_str()).collect();
        assert_eq!(joined, text);
        let mut cursor = 0;
        for run in &layout.runs {
            assert_eq!(run.source.start, cursor);
            cursor = run.source.end;
            assert_eq!(run.line, 0);
            assert!(run.character_lengths.len() <= MAX_TEXT_RUN_CLUSTERS);
            let mut previous_end = 0.0;
            for (position, width) in run
                .character_positions
                .iter()
                .zip(run.character_widths.iter())
            {
                assert!(*position >= previous_end - 0.01);
                previous_end = position + width;
            }
            assert!(previous_end <= run.bounds.size.width + 0.01);
        }
        assert_eq!(cursor, text.len());
        check_fragment_invariants(&layout);
    }

    #[test]
    fn newlines_graphemes_and_word_starts_cover_the_source() {
        let mut engine = TextEngine::new();
        let style = format();
        let text = "one\nfamily👨‍👩‍👧‍👦 e\u{301}nd";
        let layout = layout_text_accessibility(&mut engine, &[(text, &style)], None);
        let joined: String = layout.runs.iter().map(|run| run.value.as_str()).collect();
        assert_eq!(joined, text);
        let clusters: usize = layout
            .runs
            .iter()
            .map(|run| run.character_lengths.len())
            .sum();
        assert_eq!(clusters, text.graphemes(true).count());
        assert!(layout.lines >= 2);
        let lines: Vec<usize> = layout.runs.iter().map(|run| run.line).collect();
        assert!(lines.contains(&0) && lines.contains(&1));
        let words: Vec<usize> = layout
            .runs
            .iter()
            .flat_map(|run| {
                let base: usize = layout
                    .runs
                    .iter()
                    .take_while(|candidate| !std::ptr::eq(*candidate, run))
                    .map(|candidate| candidate.character_lengths.len())
                    .sum();
                run.word_starts
                    .iter()
                    .map(move |start| base + usize::from(*start))
            })
            .collect();
        assert!(words.contains(&0));
        assert!(!words.is_empty());
        check_fragment_invariants(&layout);
    }

    #[test]
    fn style_boundaries_split_runs_and_keep_formats() {
        let mut engine = TextEngine::new();
        let normal = format();
        let bold = TextFormat {
            weight: 700,
            style: crate::engine::FontStyle::Italic,
            color: Some(Color::from_rgba8(255, 0, 0, 255)),
            ..format()
        };
        let layout = layout_text_accessibility(
            &mut engine,
            &[("Hello ", &normal), ("bold", &bold), (" tail", &normal)],
            None,
        );
        assert_eq!(layout.runs.len(), 3);
        assert_eq!(layout.runs[1].value, "bold");
        assert_eq!(layout.runs[1].format.weight, 700);
        assert_eq!(layout.runs[1].format.color, bold.color);
        assert!(layout.runs.iter().all(|run| run.line == 0));
        let joined: String = layout.runs.iter().map(|run| run.value.as_str()).collect();
        assert_eq!(joined, "Hello bold tail");
        check_fragment_invariants(&layout);
    }

    #[test]
    fn right_to_left_runs_measure_from_the_leading_edge() {
        let mut engine = TextEngine::new();
        let style = TextFormat {
            direction: TextDirection::Rtl,
            ..format()
        };
        let text = "مرحبا بالعالم";
        let layout = layout_text_accessibility(&mut engine, &[(text, &style)], None);
        let joined: String = layout.runs.iter().map(|run| run.value.as_str()).collect();
        assert_eq!(joined, text);
        assert!(layout.runs.iter().all(|run| run.rtl));
        for run in &layout.runs {
            for (position, width) in run
                .character_positions
                .iter()
                .zip(run.character_widths.iter())
            {
                assert!(*position >= 0.0 && *position + *width <= run.bounds.size.width + 0.01);
            }
        }
        check_fragment_invariants(&layout);
    }

    #[test]
    fn empty_text_produces_one_empty_run() {
        let mut engine = TextEngine::new();
        let style = format();
        let layout = layout_text_accessibility(&mut engine, &[("", &style)], Some(100.0));
        assert_eq!(layout.lines, 1);
        assert_eq!(layout.runs.len(), 1);
        assert!(layout.runs[0].value.is_empty());
        assert!(layout.runs[0].character_lengths.is_empty());
        assert!(layout.runs[0].bounds.size.height > 0.0);
    }
}
