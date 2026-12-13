const CLAUDE_ACTIVITY_GLYPHS: &str = "·✢✳✶✻✽◐◓◑◒";

pub(crate) fn stripped_terminal_title(title: &str) -> Option<String> {
    let title = crate::platform::terminal_title_for_presentation(title).trim();
    if title.is_empty() {
        return None;
    }

    let mut chars = title.char_indices();
    let (_, first) = chars.next()?;
    let after_first = &title[first.len_utf8()..];
    let recognized =
        matches!(first, '\u{2800}'..='\u{28ff}') || CLAUDE_ACTIVITY_GLYPHS.contains(first);
    let stripped = if recognized
        && (after_first.is_empty() || after_first.chars().next().is_some_and(char::is_whitespace))
    {
        after_first.trim()
    } else {
        title
    };

    (!stripped.is_empty()).then(|| stripped.to_string())
}

pub(crate) fn stripped_agent_terminal_title(
    title: &str,
    agent: Option<crate::detect::Agent>,
) -> Option<String> {
    let stripped = stripped_terminal_title(title)?;
    if agent != Some(crate::detect::Agent::Hermes) {
        return Some(stripped);
    }
    match hermes_session_name(&stripped) {
        Some(name) => (!name.is_empty()).then(|| name.to_string()),
        None => Some(stripped),
    }
}

/// Hermes ui-tui titles are `<marker> <name> · <model> · <cwd>` (name and cwd
/// optional); the marker repeats herdr's own state and model/cwd sit on other
/// sidebar lines. Returns `None` when the title lacks a Hermes status marker.
fn hermes_session_name(title: &str) -> Option<&str> {
    let rest = title.strip_prefix(&['✓', '⏳', '⚠'][..])?;
    let rest = rest
        .strip_prefix(&['\u{fe0e}', '\u{fe0f}'][..])
        .unwrap_or(rest);
    if !(rest.is_empty() || rest.starts_with(char::is_whitespace)) {
        return None;
    }
    let rest = rest.trim();
    let rest = match rest.rsplit_once(" · ") {
        Some((head, cwd)) if looks_like_hermes_cwd(cwd) => head,
        _ => rest,
    };
    // The model segment is always present when Hermes emits a marker.
    Some(
        rest.rsplit_once(" · ")
            .map_or("", |(name, _model)| name)
            .trim(),
    )
}

fn looks_like_hermes_cwd(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    segment.starts_with(['~', '/', '…'])
        || (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b":\\")
}

#[cfg(test)]
mod tests {
    use super::{stripped_agent_terminal_title, stripped_terminal_title};
    use crate::detect::Agent;

    fn hermes(title: &str) -> Option<String> {
        stripped_agent_terminal_title(title, Some(Agent::Hermes))
    }

    // Shapes from Hermes ui-tui `composeTabTitle(marker, name, model, cwd)`:
    // `<marker> <[name, model, cwd].filter(Boolean).join(' · ')>`.
    #[test]
    fn hermes_title_keeps_only_the_session_name() {
        for marker in ["✓", "⏳", "⚠", "⚠\u{fe0f}"] {
            for (title, expected) in [
                ("name · claude-opus-5-5 · ~/chat", Some("name")),
                ("name · claude-opus-5-5 · /srv/app", Some("name")),
                ("name · claude-opus-5-5 · …/deep/path", Some("name")),
                ("name · claude-opus-5-5", Some("name")),
                ("claude-opus-5-5 · ~/chat", None),
                ("claude-opus-5-5", None),
                ("a · b · claude-opus-5-5 · ~/chat", Some("a · b")),
            ] {
                assert_eq!(
                    hermes(&format!("{marker} {title}")).as_deref(),
                    expected,
                    "{marker} {title}"
                );
            }
            assert_eq!(hermes(marker), None);
        }
        assert_eq!(
            hermes("✓ chayでHermes起動とGPT6.2sol rea… · claude-opus-5-5 · ~/chat").as_deref(),
            Some("chayでHermes起動とGPT6.2sol rea…")
        );
    }

    #[test]
    fn hermes_title_without_a_status_marker_is_unchanged() {
        for title in ["Hermes", "✓name · model · ~/x", "★ name · model · ~/x"] {
            assert_eq!(hermes(title).as_deref(), Some(title));
        }
    }

    #[test]
    fn other_agents_keep_hermes_shaped_titles() {
        for agent in [None, Some(Agent::Claude), Some(Agent::Codex)] {
            assert_eq!(
                stripped_agent_terminal_title("✓ x · y · ~/z", agent).as_deref(),
                Some("✓ x · y · ~/z")
            );
            assert_eq!(
                stripped_agent_terminal_title("✳ task", agent).as_deref(),
                Some("task")
            );
        }
    }

    #[test]
    fn strips_one_recognized_leading_activity_glyph() {
        for title in [
            "⠋ task",
            "✳ task",
            "  ⠙   task  ",
            "✢ task",
            "✻ task",
            "◐ task",
            "◓ task",
            "◑ task",
            "◒ task",
        ] {
            assert_eq!(stripped_terminal_title(title).as_deref(), Some("task"));
        }
        assert_eq!(
            stripped_terminal_title("⠋ ⠙ task").as_deref(),
            Some("⠙ task")
        );
    }

    #[test]
    fn preserves_unrecognized_or_unbounded_symbols() {
        for (title, expected) in [
            ("★task", "★task"),
            ("★ production", "★ production"),
            ("✨ task", "✨ task"),
            ("☼ status", "☼ status"),
            ("@ task", "@ task"),
            ("task ⠋ detail", "task ⠋ detail"),
            ("[prod] task", "[prod] task"),
        ] {
            assert_eq!(stripped_terminal_title(title).as_deref(), Some(expected));
        }
    }

    #[test]
    fn preserves_unicode_text_and_elides_empty_results() {
        assert_eq!(
            stripped_terminal_title(" ⠋ 修复🙂标题 ").as_deref(),
            Some("修复🙂标题")
        );
        assert_eq!(stripped_terminal_title("  "), None);
        assert_eq!(stripped_terminal_title("⠋   "), None);
    }

    #[cfg(windows)]
    #[test]
    fn strips_one_windows_elevation_decoration_before_activity_glyph() {
        assert_eq!(
            stripped_terminal_title("Administrator:   ⠋ task").as_deref(),
            Some("task")
        );
        assert_eq!(
            stripped_terminal_title("Administrator: Administrator: task").as_deref(),
            Some("Administrator: task")
        );
        assert_eq!(stripped_terminal_title("Administrator: "), None);
    }
}
