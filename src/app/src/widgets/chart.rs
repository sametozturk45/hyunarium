//! Line chart of the last minutes, with a crosshair that names the value under the pointer.

use iced::widget::canvas::{self, Canvas, Event, Frame, Geometry, LineCap, LineJoin, Path, Stroke, gradient};
use iced::widget::text::Alignment;
use iced::{Color, Element, Fill, Point, Rectangle, Renderer, Size, Theme, alignment, border, mouse};

use crate::history::{CAPACITY, SAMPLE_SECONDS};
use crate::theme;

/// One line. `color_index` is the position in the fixed order of chart colours.
pub struct ChartSeries {
    pub name: &'static str,
    pub values: Vec<f32>,
    pub color_index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decoration {
    /// Only a line at the bottom.
    Baseline,
    /// A border and a grid to read values from.
    Grid,
    /// A border, without anything to point at; for tiny charts.
    Border,
}

struct LineChart {
    decoration: Decoration,
    series: Vec<ChartSeries>,
    /// Upper end of the scale; `None` fits it to the data.
    maximum: Option<f32>,
    format_value: fn(f32) -> String,
}

/// Values must be spaced by [`SAMPLE_SECONDS`], the newest last.
pub fn line_chart<'a, Message: 'a>(
    series: Vec<ChartSeries>,
    maximum: Option<f32>,
    height: f32,
    format_value: fn(f32) -> String,
) -> Element<'a, Message> {
    let decoration = Decoration::Baseline;
    Canvas::new(LineChart { decoration, series, maximum, format_value }).width(Fill).height(height).into()
}

/// A large chart with a grid.
pub fn grid_chart<'a, Message: 'a>(
    series: Vec<ChartSeries>,
    maximum: f32,
    height: f32,
    format_value: fn(f32) -> String,
) -> Element<'a, Message> {
    let chart = LineChart { decoration: Decoration::Grid, series, maximum: Some(maximum), format_value };
    Canvas::new(chart).width(Fill).height(height).into()
}

/// A tiny chart that only shows the shape.
pub fn miniature_chart<'a, Message: 'a>(
    values: Vec<f32>,
    maximum: f32,
    width: impl Into<iced::Length>,
    height: f32,
) -> Element<'a, Message> {
    let series = vec![ChartSeries { name: "", values, color_index: 0 }];
    let chart = LineChart {
        decoration: Decoration::Border,
        series,
        maximum: Some(maximum),
        format_value: |_| String::new(),
    };
    Canvas::new(chart).width(width).height(height).into()
}

/// Upper end of a scale for values without a natural limit, such as traffic.
pub fn fitting_maximum(series: &[ChartSeries]) -> f32 {
    let highest = series.iter().flat_map(|series| &series.values).copied().fold(0.0, f32::max);
    // At least 100 KB/s, otherwise idle noise looks like heavy traffic.
    (highest * 1.15).max(100.0 * 1024.0)
}

/// Samples the full width stands for, so a young chart grows in from the right.
const VISIBLE_SAMPLES: usize = CAPACITY;
const LINE_WIDTH: f32 = 2.0;
const GRID_ROWS: usize = 4;
/// One column stands for 15 seconds.
const GRID_COLUMNS: usize = 8;

impl<Message> canvas::Program<Message> for LineChart {
    type State = ();

    fn update(
        &self,
        _state: &mut (),
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let is_relevant =
            matches!(event, Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft));
        // One more redraw after leaving removes the crosshair.
        let near_bounds = bounds.expand(24.0);
        let has_crosshair = self.decoration != Decoration::Border;
        (has_crosshair && is_relevant && cursor.is_over(near_bounds)).then(canvas::Action::request_redraw)
    }

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let colors = theme::colors(theme);
        let grid_line = Stroke::default().with_color(colors.border).with_width(1.0);
        let (width, height) = (bounds.width, bounds.height);
        if self.decoration == Decoration::Grid {
            for position in (1..GRID_ROWS).map(|row| height * row as f32 / GRID_ROWS as f32) {
                let line = Path::line(
                    Point::new(0.0, position.round() + 0.5),
                    Point::new(width, position.round() + 0.5),
                );
                frame.stroke(&line, grid_line);
            }
            for position in (1..GRID_COLUMNS).map(|column| width * column as f32 / GRID_COLUMNS as f32) {
                let line = Path::line(
                    Point::new(position.round() + 0.5, 0.0),
                    Point::new(position.round() + 0.5, height),
                );
                frame.stroke(&line, grid_line);
            }
        }
        if self.decoration == Decoration::Baseline {
            let line = Path::line(Point::new(0.0, height - 0.5), Point::new(width, height - 0.5));
            frame.stroke(&line, grid_line);
        }

        let maximum = self.scale_maximum();
        for series in &self.series {
            draw_series(&mut frame, &series.values, maximum, colors.series[series.color_index]);
        }
        if self.decoration != Decoration::Baseline {
            let border = Path::rectangle(Point::new(0.5, 0.5), Size::new(width - 1.0, height - 1.0));
            frame.stroke(&border, grid_line);
        }
        if let Some(position) = cursor.position_in(bounds)
            && self.decoration != Decoration::Border
        {
            self.draw_crosshair(&mut frame, theme, maximum, position);
        }
        vec![frame.into_geometry()]
    }
}

impl LineChart {
    fn scale_maximum(&self) -> f32 {
        self.maximum.unwrap_or_else(|| fitting_maximum(&self.series)).max(f32::MIN_POSITIVE)
    }

    fn draw_crosshair(&self, frame: &mut Frame, theme: &Theme, maximum: f32, position: Point) {
        let colors = theme::colors(theme);
        let size = frame.size();
        let step = size.width / (VISIBLE_SAMPLES - 1) as f32;
        let samples_ago = ((size.width - position.x) / step).round() as usize;
        let value_at = |series: &ChartSeries| {
            series
                .values
                .len()
                .checked_sub(samples_ago + 1)
                .and_then(|index| series.values.get(index).copied())
        };
        let points: Vec<(&ChartSeries, f32)> =
            self.series.iter().filter_map(|series| Some((series, value_at(series)?))).collect();
        if points.is_empty() {
            return;
        }

        let x = size.width - samples_ago as f32 * step;
        let line = Path::line(Point::new(x, 0.0), Point::new(x, size.height));
        frame.stroke(&line, Stroke::default().with_color(colors.text_muted).with_width(1.0));
        for (series, value) in &points {
            let center = Point::new(x, vertical_position(*value, maximum, size.height));
            // The ring in the colour of the card separates the marker from the line.
            frame.fill(&Path::circle(center, 6.0), colors.card);
            frame.fill(&Path::circle(center, 4.0), colors.series[series.color_index]);
        }

        let mut parts: Vec<String> = points
            .iter()
            .map(|(series, value)| match self.series.len() {
                1 => (self.format_value)(*value),
                _ => format!("{} {}", series.name, (self.format_value)(*value)),
            })
            .collect();
        parts.push(match samples_ago {
            0 => "şimdi".to_owned(),
            _ => format!("{} sn önce", (samples_ago as f32 * SAMPLE_SECONDS).round()),
        });
        let label = parts.join("  ·  ");
        // Canvas text cannot be measured before drawing; this is wide enough for digits.
        let label_width = label.chars().count() as f32 * 6.6 + 16.0;
        let label_x = (x - label_width / 2.0).clamp(0.0, (size.width - label_width).max(0.0));
        let background = Path::rounded_rectangle(
            Point::new(label_x, 0.0),
            Size::new(label_width, 22.0),
            border::radius(6.0),
        );
        frame.fill(&background, colors.raised);
        frame.fill_text(canvas::Text {
            content: label,
            position: Point::new(label_x + label_width / 2.0, 11.0),
            color: colors.text,
            size: theme::TEXT_SMALL.into(),
            font: theme::REGULAR,
            align_x: Alignment::Center,
            align_y: alignment::Vertical::Center,
            ..canvas::Text::default()
        });
    }
}

fn vertical_position(value: f32, maximum: f32, height: f32) -> f32 {
    // Half the line width stays visible at both ends.
    let usable_height = height - LINE_WIDTH;
    LINE_WIDTH / 2.0 + usable_height * (1.0 - (value / maximum).clamp(0.0, 1.0))
}

fn draw_series(frame: &mut Frame, values: &[f32], maximum: f32, color: Color) {
    if values.len() < 2 {
        return;
    }
    let size = frame.size();
    let step = size.width / (VISIBLE_SAMPLES - 1) as f32;
    let start_x = size.width - (values.len() - 1) as f32 * step;
    let points: Vec<Point> = values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            Point::new(start_x + index as f32 * step, vertical_position(*value, maximum, size.height))
        })
        .collect();

    let area = Path::new(|path| {
        path.move_to(Point::new(start_x, size.height));
        points.iter().for_each(|point| path.line_to(*point));
        path.line_to(Point::new(size.width, size.height));
        path.close();
    });
    let fade = gradient::Linear::new(Point::ORIGIN, Point::new(0.0, size.height))
        .add_stop(0.0, color.scale_alpha(0.28))
        .add_stop(1.0, color.scale_alpha(0.02));
    frame.fill(&area, fade);

    let line = Path::new(|path| {
        path.move_to(points[0]);
        points[1..].iter().for_each(|point| path.line_to(*point));
    });
    let stroke = Stroke { line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
    // A wider, fainter stroke below softens the steps of the line.
    frame.stroke(&line, stroke.with_color(color.scale_alpha(0.35)).with_width(LINE_WIDTH + 1.0));
    frame.stroke(&line, stroke.with_color(color).with_width(LINE_WIDTH - 0.4));
}
