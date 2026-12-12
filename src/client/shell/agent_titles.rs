use super::*;
use crate::api::schema::AgentStatus;
use crate::raw_input::RawInputEvent;
use crossterm::event::MouseEventKind;
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph, Widget, Wrap};
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

// Endpoint, pane and title slot within the card. Rows can move when another agent finishes.
pub(super) type Titles = HashMap<(ClientEndpointId, String, usize), Title>;

#[derive(Clone, Copy)]
enum Phase {
    Still,
    Scroll {
        offset: usize,
        next: Instant,
    },
    Hover {
        point: (u16, u16),
        show_at: Option<Instant>,
    },
}

pub(super) struct Title {
    area: Rect,
    text: String,
    name: String,
    status: AgentStatus,
    phase: Phase,
}

fn fit<'a>(parts: impl Iterator<Item = &'a str>, mut cells: usize) -> usize {
    parts
        .map_while(|part| {
            cells = cells.checked_sub(part.width())?;
            Some(part.len())
        })
        .sum()
}

pub(super) fn abbreviate(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.into();
    }
    if width == 0 {
        return String::new();
    }
    let room = width - 1;
    let head = fit(text.graphemes(true), room.div_ceil(2));
    let tail = fit(text.graphemes(true).rev(), room - text[..head].width());
    if head == 0 || tail == 0 {
        return format!("{}…", &text[..fit(text.graphemes(true), room)]);
    }
    format!("{}…{}", &text[..head], &text[text.len() - tail..])
}

impl Title {
    pub(super) fn new(area: Rect, text: &str, row: &agent_sidebar::AgentRow) -> Self {
        Self {
            area,
            text: text.into(),
            name: row.name.clone(),
            status: row.status,
            phase: Phase::Still,
        }
    }

    fn window(&self) -> (&str, &str) {
        let width = usize::from(self.area.width);
        let head = fit(self.text.graphemes(true), width.div_ceil(3).min(8));
        self.text.split_at(head)
    }

    fn tick(&mut self, now: Instant) -> bool {
        match self.phase {
            Phase::Hover {
                point,
                show_at: Some(at),
            } if now >= at => {
                self.phase = Phase::Hover {
                    point,
                    show_at: None,
                }
            }
            Phase::Scroll { offset, next } if now >= next => {
                let (head, rest) = self.window();
                let tail = &rest[offset..];
                let width = self.area.width as usize - head.width() - usize::from(offset > 0);
                self.phase = if fit(tail.graphemes(true), width) == tail.len() {
                    Phase::Still
                } else {
                    let step = tail.graphemes(true).next().map_or(0, str::len);
                    Phase::Scroll {
                        offset: offset + step,
                        next: now + Duration::from_millis(180),
                    }
                };
            }
            _ => return false,
        }
        true
    }

    pub(super) fn render_tip(
        &self,
        buffer: &mut Buffer,
        pane: Rect,
        config: &ClientShellConfig,
    ) -> Rect {
        let palette = &config.palette;
        let color = status_color(self.status, palette);
        if pane.width < 6 || pane.height < 3 {
            return Rect::default();
        }
        let label = format!(
            " {} {}  {} ",
            status_icon(self.status, config.status_indicators),
            self.name,
            status_text(self.status)
        );
        let width = (self.text.width() + 4)
            .max(label.width() + 2)
            .min(64)
            .min(pane.width as usize) as u16;
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(palette.mauve))
            .style(Style::default().bg(palette.panel_bg).fg(palette.text))
            .padding(Padding::horizontal(1))
            .title(ratatui::text::Span::styled(
                label,
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ));
        let paragraph = Paragraph::new(self.text.as_str()).wrap(Wrap { trim: false });
        let height = (paragraph.line_count(width - 4) + 2).min(pane.height as usize) as u16;
        let y = self
            .area
            .y
            .saturating_sub(1)
            .clamp(pane.y, pane.bottom() - height);
        let area = Rect::new(pane.x, y, width, height);
        Clear.render(area, buffer);
        paragraph.block(block).render(area, buffer);
        area
    }
}

impl ClientShellState {
    pub(super) fn title_hover_allowed(&self) -> bool {
        self.config.mouse_capture
            && self.mode == ClientShellMode::Terminal
            && self.overlay.is_none()
            && self.popup_terminal_id.is_none()
            && !self.popup_pending
            && self.outer_focused != Some(false)
            && self.chrome_drag.is_none()
            && self.pane_mouse_gesture.is_none()
    }

    pub(super) fn update_title_hover(&mut self, event: &RawInputEvent) -> bool {
        if self.agent_titles.is_empty() {
            return false;
        }
        let point = match event {
            RawInputEvent::Mouse(mouse)
                if mouse.kind == MouseEventKind::Moved
                    && self.title_hover_allowed()
                    && !contains(self.hits.notification_toast, (mouse.column, mouse.row))
                    && !self.hits.agent_body.is_empty() =>
            {
                Some((mouse.column, mouse.row))
            }
            _ => None,
        };
        let mut repaint = false;
        for title in self.agent_titles.values_mut() {
            if let Some(point) = point.filter(|&p| contains(title.area, p)) {
                if let Phase::Hover { point: current, .. } = &mut title.phase {
                    *current = point;
                } else {
                    repaint |= matches!(title.phase, Phase::Scroll { .. });
                    title.phase = Phase::Hover {
                        point,
                        show_at: Some(Instant::now() + Duration::from_millis(400)),
                    };
                }
            } else if let Phase::Hover { show_at, .. } = title.phase {
                repaint |= show_at.is_none();
                title.phase = Phase::Still;
            }
        }
        repaint
    }

    pub(crate) fn tick_agent_titles(&mut self, now: Instant) -> bool {
        let mut repaint = false;
        for title in self.agent_titles.values_mut() {
            repaint |= title.tick(now);
        }
        repaint
    }

    pub(super) fn title_tip(&self) -> Option<&Title> {
        self.agent_titles
            .values()
            .find(|title| matches!(title.phase, Phase::Hover { show_at: None, .. }))
    }
}

// Keep history separate from hit testing: a new snapshot invalidates mouse geometry
// while waiting for its matching surface, exactly when titles may change.
pub(super) fn reconcile(
    previous: &mut Titles,
    mut visible: Titles,
    allow_hover: bool,
    buffer: &mut Buffer,
) {
    for (key, title) in &mut visible {
        let Some(old) = previous.get(key) else {
            continue;
        };
        let width = usize::from(title.area.width);
        let changed = title.text != old.text;
        title.phase = match old.phase {
            Phase::Hover { point, .. } if allow_hover && contains(title.area, point) => old.phase,
            _ if changed && width >= 6 && title.text.width() > width => Phase::Scroll {
                offset: 0,
                next: Instant::now() + Duration::from_millis(550),
            },
            Phase::Scroll { .. } if !changed && old.area.width == title.area.width => old.phase,
            _ => Phase::Still,
        };
        if let Phase::Scroll { offset, .. } = title.phase {
            let (head, rest) = title.window();
            let area = title.area;
            let style = buffer[(area.x, area.y)].style();
            let (mut x, _) = buffer.set_stringn(area.x, area.y, head, width, style);
            if offset > 0 {
                buffer[(x, area.y)].set_symbol("…").set_style(style);
                x += 1;
            }
            let (end, _) = buffer.set_stringn(
                x,
                area.y,
                &rest[offset..],
                usize::from(area.right() - x),
                style,
            );
            for x in end..area.right() {
                buffer[(x, area.y)].set_symbol(" ").set_style(style);
            }
        }
    }
    *previous = visible;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_title_tip_wraps_at_the_inner_width_near_the_bottom() {
        let pane = Rect::new(12, 2, 24, 8);
        let title = Title {
            area: Rect::new(1, 9, 10, 1),
            text: "12345678901234567890END".into(),
            name: "wiki-main".into(),
            status: AgentStatus::Done,
            phase: Phase::Still,
        };
        let mut buffer = Buffer::empty(Rect::new(0, 0, 36, 10));
        let config = ClientShellConfig::from_config(&Config::default());
        let area = title.render_tip(&mut buffer, pane, &config);
        assert_eq!(area.intersection(pane), area);
        let text = buffer
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(text.contains("END"), "{text}");
    }

    #[test]
    fn folded_title_respects_graphemes_and_cell_widths() {
        let text = "👩‍💻e\u{301}あいうえお確認";
        for width in 0..=text.width() {
            let shown = abbreviate(text, width);
            assert!(shown.width() <= width);
            if let Some((before, after)) = shown.split_once('…') {
                assert!(text.starts_with(before) && text.ends_with(after));
                assert!(text.grapheme_indices(true).any(|(i, _)| i == before.len()));
                assert!(
                    after.is_empty()
                        || text
                            .grapheme_indices(true)
                            .any(|(i, _)| i == text.len() - after.len())
                );
            }
        }
    }
}
