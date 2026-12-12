use crate::config::{
    AgentSidebarToken, AgentsSidebarConfig, SidebarTokenStyle, SpaceSidebarToken,
    SpacesSidebarConfig,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedToken {
    pub kind: ResolvedTokenKind,
    pub style: SidebarTokenStyle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResolvedTokenKind {
    StateIcon,
    StateText(String),
    BackgroundShells(String),
    Machine(String),
    Workspace(String),
    Tab(String),
    Pane(String),
    Agent(String),
    AgentName(String),
    TerminalTitle(String),
    Worktree(String),
    Branch(String),
    GitStatus { ahead: usize, behind: usize },
    Custom(String),
}

impl ResolvedTokenKind {
    pub(super) fn text_value(&self) -> Option<&str> {
        match self {
            Self::StateText(value)
            | Self::BackgroundShells(value)
            | Self::Machine(value)
            | Self::Workspace(value)
            | Self::Tab(value)
            | Self::Pane(value)
            | Self::Agent(value)
            | Self::AgentName(value)
            | Self::TerminalTitle(value)
            | Self::Worktree(value)
            | Self::Branch(value)
            | Self::Custom(value) => Some(value),
            Self::StateIcon | Self::GitStatus { .. } => None,
        }
    }
}

impl ResolvedToken {
    fn new(kind: ResolvedTokenKind, style: SidebarTokenStyle) -> Self {
        Self { kind, style }
    }

    #[cfg(test)]
    pub(super) fn unstyled(kind: ResolvedTokenKind) -> Self {
        Self::new(kind, SidebarTokenStyle::default())
    }

    /// A blank-only custom token is padding, not content.
    pub(crate) fn is_blank_spacer(&self) -> bool {
        matches!(
            &self.kind,
            ResolvedTokenKind::Custom(text)
                if !text.is_empty() && text.chars().all(|c| c.is_whitespace() || c == '\u{2800}')
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) struct AgentTokenContext<'a> {
    pub(crate) machine: Option<&'a str>,
    pub(crate) workspace: &'a str,
    pub(crate) tab: Option<&'a str>,
    pub(crate) pane: Option<&'a str>,
    pub(crate) agent_label: Option<&'a str>,
    pub(crate) terminal_title: Option<&'a str>,
    pub(crate) terminal_title_stripped: Option<&'a str>,
    pub(crate) canonical_agent: Option<crate::detect::Agent>,
    pub(crate) tokens: &'a std::collections::HashMap<String, String>,
}

#[cfg(test)]
pub(crate) fn agent_rows(
    config: &AgentsSidebarConfig,
    context: AgentTokenContext<'_>,
    state_text: &str,
) -> Vec<Vec<ResolvedToken>> {
    agent_rows_folded(config, context, state_text, false).rows
}

/// A card's rows plus the index of the row holding the fold-toggle token, if
/// folding is enabled and that token resolved for this agent.
pub(crate) struct AgentRows {
    pub(crate) rows: Vec<Vec<ResolvedToken>>,
    pub(crate) toggle_row: Option<usize>,
}

/// `folded` swaps in `folded_rows`; it is ignored unless folding is enabled.
pub(crate) fn agent_rows_folded(
    config: &AgentsSidebarConfig,
    context: AgentTokenContext<'_>,
    state_text: &str,
    folded: bool,
) -> AgentRows {
    let folded = folded && config.fold_enabled();
    let configured = if folded {
        &config.folded_rows
    } else {
        config.rows_for_agent(context.canonical_agent)
    };
    let toggle = config.fold_toggle_name();
    let explicit_shells = configured.iter().flatten().any(|token| {
        matches!(token.parts().0, AgentSidebarToken::Custom(name) if name == "background_shells")
    });
    let mut toggle_row = None;
    let mut rows: Vec<Vec<ResolvedToken>> = Vec::new();
    // The configured row each kept row came from, to find its status token later.
    let mut sources: Vec<&[AgentSidebarToken]> = Vec::new();
    for row in configured {
        let resolved = resolve_agent_row(row, &context, state_text);
        if resolved.is_empty() {
            continue;
        }
        if toggle_row.is_none()
            && toggle.is_some_and(|toggle| {
                row.iter().any(|token| {
                    matches!(token.parts().0, AgentSidebarToken::Custom(name) if name == toggle)
                        && !resolve_agent_row(std::slice::from_ref(token), &context, state_text)
                            .is_empty()
                })
            })
        {
            toggle_row = Some(rows.len());
        }
        rows.push(resolved);
        sources.push(row);
    }
    if !explicit_shells {
        if let Some(count) = context
            .tokens
            .get("background_shells")
            .filter(|count| !count.is_empty())
        {
            let shells = ResolvedToken::new(
                ResolvedTokenKind::BackgroundShells(count.clone()),
                SidebarTokenStyle::default(),
            );
            if let Some(target) = rows.iter().position(|row| {
                row.iter()
                    .any(|token| matches!(token.kind, ResolvedTokenKind::StateText(_)))
            }) {
                rows[target].push(shells);
            } else if let Some((target, icon)) = rows.iter().enumerate().find_map(|(index, row)| {
                row.iter()
                    .position(|token| token.kind == ResolvedTokenKind::StateIcon)
                    .map(|icon| (index, icon))
            }) {
                // A folded line is filled from the left and cut at the end, so there the count
                // follows the state it belongs to instead of the title.
                let at = if folded {
                    let status = sources[target].iter().position(|token| {
                        matches!(token.parts().0, AgentSidebarToken::Custom(name) if name == "agent_status")
                    });
                    status.map_or(icon + 1, |status| {
                        resolve_agent_row(&sources[target][..=status], &context, state_text).len()
                    })
                } else {
                    rows[target].len()
                };
                rows[target].insert(at, shells);
            }
        }
    }
    AgentRows { rows, toggle_row }
}

/// One entry per configured footer row, resolved against this agent only and
/// kept in position even when empty. `state_icon` never resolves in a footer:
/// it is always present, so it would make every agent claim every row.
pub(crate) fn agent_footer_candidates(
    footer: &[Vec<AgentSidebarToken>],
    context: &AgentTokenContext<'_>,
    state_text: &str,
) -> Vec<Vec<ResolvedToken>> {
    footer
        .iter()
        .map(|row| {
            let mut resolved = resolve_agent_row(row, context, state_text);
            resolved.retain(|token| token.kind != ResolvedTokenKind::StateIcon);
            resolved
        })
        .collect()
}

/// Footer rows for the panel. Each row comes whole from the first agent, in
/// display order, that resolved any of its tokens, so values from different
/// panes never mix in one row. A row no agent resolves falls back to the first
/// workspace, in order, whose `$name` tokens resolve it; rows nobody resolves
/// are dropped.
pub(crate) fn agent_footer_rows<'a, 'w>(
    footer: &[Vec<AgentSidebarToken>],
    candidates_in_display_order: impl IntoIterator<Item = &'a [Vec<ResolvedToken>]>,
    workspace_tokens_in_order: impl IntoIterator<Item = &'w [(String, String)]>,
) -> Vec<Vec<ResolvedToken>> {
    let mut picked: Vec<Option<Vec<ResolvedToken>>> = vec![None; footer.len()];
    for candidate in candidates_in_display_order {
        if picked.iter().all(Option::is_some) {
            break;
        }
        for (slot, row) in picked.iter_mut().zip(candidate) {
            if slot.is_none() && !row.is_empty() {
                *slot = Some(row.clone());
            }
        }
    }
    for tokens in workspace_tokens_in_order {
        if picked.iter().all(Option::is_some) {
            break;
        }
        for (slot, row) in picked.iter_mut().zip(footer) {
            if slot.is_none() {
                let resolved = resolve_workspace_footer_row(row, tokens);
                if !resolved.is_empty() {
                    *slot = Some(resolved);
                }
            }
        }
    }
    picked.into_iter().flatten().collect()
}

/// A workspace has no agent identity or state, so only `$name` tokens resolve;
/// built-ins would let every workspace claim every row.
fn resolve_workspace_footer_row(
    row: &[AgentSidebarToken],
    tokens: &[(String, String)],
) -> Vec<ResolvedToken> {
    row.iter()
        .filter_map(|configured| {
            let (AgentSidebarToken::Custom(name), _) = configured.parts() else {
                return None;
            };
            let value = tokens
                .iter()
                .find_map(|(key, value)| (key == name).then_some(value))?;
            let style = configured.style_for_value(value)?;
            Some(ResolvedToken::new(
                ResolvedTokenKind::Custom(value.clone()),
                style,
            ))
        })
        .collect()
}

fn resolve_agent_row(
    row: &[AgentSidebarToken],
    context: &AgentTokenContext<'_>,
    state_text: &str,
) -> Vec<ResolvedToken> {
    row.iter()
        .filter_map(|configured| {
            let (token, style) = configured.parts();
            let kind = match token {
                AgentSidebarToken::StateIcon => Some(ResolvedTokenKind::StateIcon),
                AgentSidebarToken::StateText => {
                    Some(ResolvedTokenKind::StateText(state_text.to_string()))
                }
                AgentSidebarToken::Machine => context
                    .machine
                    .map(|value| ResolvedTokenKind::Machine(value.to_string())),
                AgentSidebarToken::Workspace => {
                    Some(ResolvedTokenKind::Workspace(context.workspace.to_string()))
                }
                AgentSidebarToken::Tab => context
                    .tab
                    .map(|value| ResolvedTokenKind::Tab(value.to_string())),
                AgentSidebarToken::Pane => context
                    .pane
                    .map(|value| ResolvedTokenKind::Pane(value.to_string())),
                AgentSidebarToken::Agent => context
                    .agent_label
                    .map(|value| ResolvedTokenKind::Agent(value.to_string())),
                AgentSidebarToken::TerminalTitle => context
                    .terminal_title
                    .map(|value| title_token(context, value)),
                AgentSidebarToken::TerminalTitleStripped => context
                    .terminal_title_stripped
                    .map(|value| title_token(context, value)),
                AgentSidebarToken::Custom(name) => context
                    .tokens
                    .get(name)
                    .filter(|value| name != "background_shells" || !value.is_empty())
                    .cloned()
                    .map(|value| match name.as_str() {
                        "background_shells" => ResolvedTokenKind::BackgroundShells(value),
                        "agent_name" => ResolvedTokenKind::AgentName(value),
                        "task_title" => ResolvedTokenKind::TerminalTitle(value),
                        _ => ResolvedTokenKind::Custom(value),
                    }),
                AgentSidebarToken::Styled { .. } => None,
            }?;
            let style = kind
                .text_value()
                .map_or(Some(style), |value| configured.style_for_value(value))?;
            Some(ResolvedToken::new(kind, style))
        })
        .collect()
}

fn title_token(context: &AgentTokenContext<'_>, value: &str) -> ResolvedTokenKind {
    let unnamed_codex = context.canonical_agent == Some(crate::detect::Agent::Codex)
        && value.len() == 36
        && value.bytes().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
    ResolvedTokenKind::TerminalTitle(if unnamed_codex { "CODEX" } else { value }.to_string())
}

pub(crate) struct SpaceTokenContext<'a> {
    pub(crate) workspace: &'a str,
    pub(crate) worktree: Option<&'a str>,
    pub(crate) branch: Option<&'a str>,
    pub(crate) state_text: &'a str,
    pub(crate) ahead_behind: Option<(usize, usize)>,
    pub(crate) tokens: &'a std::collections::HashMap<String, String>,
    pub(crate) suppress_git_details: bool,
}

pub(crate) fn space_rows(
    config: &SpacesSidebarConfig,
    context: SpaceTokenContext<'_>,
) -> Vec<Vec<ResolvedToken>> {
    config
        .rows
        .iter()
        .filter_map(|row| {
            let resolved = row
                .iter()
                .filter_map(|configured| {
                    let (token, style) = configured.parts();
                    let kind = match token {
                        SpaceSidebarToken::StateIcon => Some(ResolvedTokenKind::StateIcon),
                        SpaceSidebarToken::StateText => {
                            Some(ResolvedTokenKind::StateText(context.state_text.to_string()))
                        }
                        SpaceSidebarToken::Workspace => {
                            Some(ResolvedTokenKind::Workspace(context.workspace.to_string()))
                        }
                        SpaceSidebarToken::Worktree if !context.suppress_git_details => context
                            .worktree
                            .map(|name| ResolvedTokenKind::Worktree(format!("wt:{name}"))),
                        SpaceSidebarToken::Worktree => None,
                        SpaceSidebarToken::Branch if !context.suppress_git_details => context
                            .branch
                            .map(|branch| ResolvedTokenKind::Branch(branch.to_string())),
                        SpaceSidebarToken::Branch => None,
                        SpaceSidebarToken::GitStatus if !context.suppress_git_details => context
                            .ahead_behind
                            .filter(|(ahead, behind)| *ahead > 0 || *behind > 0)
                            .map(|(ahead, behind)| ResolvedTokenKind::GitStatus { ahead, behind }),
                        SpaceSidebarToken::GitStatus => None,
                        SpaceSidebarToken::Custom(name) => context
                            .tokens
                            .get(name)
                            .cloned()
                            .map(ResolvedTokenKind::Custom),
                        SpaceSidebarToken::Styled { .. } => None,
                    }?;
                    let style = kind
                        .text_value()
                        .map_or(Some(style), |value| configured.style_for_value(value))?;
                    Some(ResolvedToken::new(kind, style))
                })
                .collect::<Vec<_>>();
            (!resolved.is_empty()).then_some(resolved)
        })
        .collect()
}

pub(crate) fn separator(previous: &ResolvedToken, current: &ResolvedToken) -> &'static str {
    // Padding gets no " · " after it.
    if matches!(previous.kind, ResolvedTokenKind::StateIcon)
        || matches!(current.kind, ResolvedTokenKind::GitStatus { .. })
        || previous.is_blank_spacer()
    {
        " "
    } else {
        " · "
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AgentSidebarToken, SpaceSidebarToken};

    fn joined(kinds: Vec<ResolvedTokenKind>) -> Vec<&'static str> {
        let tokens: Vec<_> = kinds.into_iter().map(ResolvedToken::unstyled).collect();
        tokens.windows(2).map(|p| separator(&p[0], &p[1])).collect()
    }

    #[test]
    fn blank_custom_token_joins_with_a_plain_space() {
        let blank = || ResolvedTokenKind::Custom("\u{2800}".into());
        assert_eq!(
            joined(vec![
                blank(),
                ResolvedTokenKind::StateIcon,
                ResolvedTokenKind::StateText("working".into()),
            ]),
            [" ", " "]
        );
        assert_eq!(
            joined(vec![
                ResolvedTokenKind::Custom("abc".into()),
                ResolvedTokenKind::Custom("def".into()),
            ]),
            [" · "]
        );
        assert_eq!(
            joined(vec![blank(), ResolvedTokenKind::Custom("def".into())]),
            [" "]
        );
    }

    struct Entry {
        workspace: String,
        tab: Option<String>,
        pane: Option<String>,
        agent_label: Option<String>,
        terminal_title: Option<String>,
        terminal_title_stripped: Option<String>,
        canonical_agent: Option<crate::detect::Agent>,
        tokens: std::collections::HashMap<String, String>,
    }

    fn entry() -> Entry {
        Entry {
            workspace: "repo".into(),
            tab: None,
            pane: None,
            agent_label: Some("pi".into()),
            terminal_title: None,
            terminal_title_stripped: None,
            canonical_agent: Some(crate::detect::Agent::Pi),
            tokens: std::collections::HashMap::new(),
        }
    }

    fn context(entry: &Entry) -> AgentTokenContext<'_> {
        AgentTokenContext {
            machine: None,
            workspace: &entry.workspace,
            tab: entry.tab.as_deref(),
            pane: entry.pane.as_deref(),
            agent_label: entry.agent_label.as_deref(),
            terminal_title: entry.terminal_title.as_deref(),
            terminal_title_stripped: entry.terminal_title_stripped.as_deref(),
            canonical_agent: entry.canonical_agent,
            tokens: &entry.tokens,
        }
    }

    fn parse_footer(rows: &str) -> Vec<Vec<AgentSidebarToken>> {
        toml::from_str::<AgentsSidebarConfig>(&format!("footer = {rows}"))
            .expect("footer rows")
            .footer
    }

    fn with_tokens(pairs: &[(&str, &str)]) -> Entry {
        let mut entry = entry();
        entry.tokens = pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        entry
    }

    fn custom(value: &str) -> ResolvedToken {
        ResolvedToken::unstyled(ResolvedTokenKind::Custom(value.into()))
    }

    fn footer_for(footer: &[Vec<AgentSidebarToken>], agents: &[&Entry]) -> Vec<Vec<ResolvedToken>> {
        let candidates = agents
            .iter()
            .map(|entry| agent_footer_candidates(footer, &context(entry), "idle"))
            .collect::<Vec<_>>();
        agent_footer_rows(footer, candidates.iter().map(Vec::as_slice), [])
    }

    #[test]
    fn footer_rows_fall_back_to_workspace_metadata_tokens_only() {
        let footer = parse_footer(
            r#"[["$a"], ["$b", "workspace", "state_text"], ["$c"], ["workspace"], [{ token = "$d", rules = [{ equals = "x", hide = true }] }]]"#,
        );
        let pairs = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect::<Vec<_>>()
        };
        let first = pairs(&[("a", "WA"), ("b", "WB"), ("d", "x")]);
        let second = pairs(&[("c", "WC"), ("b", "late"), ("d", "WD")]);
        let workspaces = [first.as_slice(), second.as_slice()];

        assert_eq!(
            agent_footer_rows(&footer, [], workspaces),
            vec![
                vec![custom("WA")],
                vec![custom("WB")],
                vec![custom("WC")],
                vec![custom("WD")],
            ],
            "first workspace per row; built-ins never resolve from a workspace"
        );

        let metadata_only = parse_footer(r#"[["$a"], ["$c"]]"#);
        let agent = with_tokens(&[("a", "A1")]);
        let candidates = [agent_footer_candidates(
            &metadata_only,
            &context(&agent),
            "idle",
        )];
        assert_eq!(
            agent_footer_rows(
                &metadata_only,
                candidates.iter().map(Vec::as_slice),
                workspaces,
            ),
            vec![vec![custom("A1")], vec![custom("WC")]],
            "an agent beats every workspace"
        );
    }

    #[test]
    fn footer_rows_come_whole_from_the_first_agent_that_resolves_them() {
        let footer = parse_footer(r#"[["$title"], ["$a", "$b"], ["$missing"], ["$c"]]"#);
        let first = with_tokens(&[("a", "A1")]);
        let second = with_tokens(&[("title", "T2"), ("a", "A2"), ("b", "B2"), ("c", "C2")]);

        assert_eq!(
            footer_for(&footer, &[&first, &second]),
            vec![vec![custom("T2")], vec![custom("A1")], vec![custom("C2")]],
            "row [$a $b] belongs to the first agent alone; B2 must not be mixed in"
        );
        assert_eq!(
            footer_for(&footer, &[&second, &first])[1],
            vec![custom("A2"), custom("B2")]
        );
    }

    #[test]
    fn footer_skips_state_icon_so_it_never_claims_a_row() {
        let footer = parse_footer(r#"[["state_icon", "$a"], ["state_icon"]]"#);
        let first = entry();
        let second = with_tokens(&[("a", "A2")]);

        assert_eq!(
            agent_footer_candidates(&footer, &context(&first), "idle"),
            vec![Vec::new(), Vec::new()]
        );
        assert_eq!(
            footer_for(&footer, &[&first, &second]),
            vec![vec![custom("A2")]]
        );
    }

    #[test]
    fn footer_hide_rules_let_a_later_agent_supply_the_row() {
        let footer =
            parse_footer(r#"[[{ token = "$a", rules = [{ equals = "hidden", hide = true }] }]]"#);
        let first = with_tokens(&[("a", "hidden")]);
        let second = with_tokens(&[("a", "shown")]);

        assert_eq!(
            footer_for(&footer, &[&first, &second]),
            vec![vec![custom("shown")]]
        );
    }

    #[test]
    fn empty_footer_or_no_agents_resolve_no_rows() {
        let entry = with_tokens(&[("a", "A")]);
        assert!(footer_for(&[], &[&entry]).is_empty());
        assert!(footer_for(&parse_footer(r#"[["$a"]]"#), &[]).is_empty());
    }

    #[test]
    fn space_join_uses_one_blank_between_tokens() {
        let tokens = [custom("5h 0%"), custom("7d 24%")];
        let style = ratatui::style::Style::default();
        let text = |join| {
            super::super::resolved_token_spans(
                &tokens,
                ("", style),
                style,
                style,
                style,
                style,
                &super::super::Palette::catppuccin(),
                40,
                join,
            )
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>()
        };
        assert_eq!(text(super::super::TokenJoin::Space), "5h 0% 7d 24%");
        assert_eq!(text(super::super::TokenJoin::Separator), "5h 0% · 7d 24%");
    }

    #[test]
    fn conditional_styles_merge_first_match_and_keep_missing_values_absent() {
        let config: AgentsSidebarConfig = toml::from_str(r##"
rows = [["state_icon", { token = "machine", fg = "#fff", bold = true, dim = true, rules = [{ equals = "Local", fg = "#f00", bold = false }, { contains = "Loc", fg = "#0f0", dim = false }] }], [{ token = "$missing", rules = [{ equals = "", bold = true }] }]]
"##).unwrap();
        let entry = entry();
        for (machine, color, bold, dim) in [
            ("Local", (255, 0, 0), false, true),
            ("Localhost", (0, 255, 0), true, false),
            ("local", (255, 255, 255), true, true),
        ] {
            let mut context = context(&entry);
            context.machine = Some(machine);
            let rows = agent_rows(&config, context, "working");
            assert_eq!(rows.len(), 1);
            assert_eq!(
                rows[0][0],
                ResolvedToken::unstyled(ResolvedTokenKind::StateIcon)
            );
            let token = &rows[0][1];
            assert_eq!(token.kind, ResolvedTokenKind::Machine(machine.into()));
            assert_eq!(
                token.style.fg.unwrap().ratatui(),
                ratatui::style::Color::Rgb(color.0, color.1, color.2)
            );
            assert_eq!(token.style.bold, Some(bold));
            assert_eq!(token.style.dim, Some(dim));
        }
        assert_eq!(agent_rows(&config, context(&entry), "working")[0].len(), 1);
    }

    #[test]
    fn conditional_style_survives_truncation_and_removes_theme_modifiers() {
        use ratatui::style::{Color, Modifier, Style};
        let config: AgentsSidebarConfig = toml::from_str(r##"
rows = [[{ token = "workspace", rules = [{ equals = "long-workspace-name", fg = "#f00", bold = false, dim = false }] }]]
"##).unwrap();
        let mut entry = entry();
        entry.workspace = "long-workspace-name".into();
        let rows = agent_rows(&config, context(&entry), "working");
        let theme = Style::default()
            .fg(Color::Blue)
            .add_modifier(Modifier::BOLD | Modifier::DIM);
        for width in [4, 40] {
            let spans = super::super::resolved_token_spans(
                &rows[0],
                ("*", theme),
                theme,
                theme,
                theme,
                theme,
                &super::super::Palette::catppuccin(),
                width,
                super::super::TokenJoin::Separator,
            );
            assert_eq!(spans.len(), 1);
            assert!(super::super::display_width(&spans[0].content) <= width);
            assert_eq!(spans[0].style.fg, Some(Color::Rgb(255, 0, 0)));
            assert!(!spans[0]
                .style
                .add_modifier
                .intersects(Modifier::BOLD | Modifier::DIM));
            assert!(spans[0]
                .style
                .sub_modifier
                .contains(Modifier::BOLD | Modifier::DIM));
        }
    }

    #[test]
    fn custom_numeric_rules_resolve_in_agent_overrides_and_space_rows() {
        let config: crate::config::SidebarConfig = toml::from_str(
            r#"
[agents]
rows = [["workspace"]]
[agents.rows_by_agent]
pi = [[{ token = "$load", rules = [{ gt = 80, bold = true }, { gt = 50, dim = true }] }]]
[spaces]
rows = [[{ token = "$load", rules = [{ lt = 50, dim = true }] }]]
"#,
        )
        .unwrap();
        let mut entry = entry();
        for (value, bold, dim) in [
            ("90", Some(true), None),
            ("60", None, Some(true)),
            ("20", None, None),
            ("90%", None, None),
        ] {
            entry.tokens.insert("load".into(), value.into());
            let rows = agent_rows(&config.agents, context(&entry), "working");
            assert_eq!(rows[0][0].kind, ResolvedTokenKind::Custom(value.into()));
            assert_eq!(rows[0][0].style.bold, bold);
            assert_eq!(rows[0][0].style.dim, dim);
            let spaces = space_rows(
                &config.spaces,
                SpaceTokenContext {
                    workspace: "repo",
                    worktree: None,
                    branch: None,
                    state_text: "working",
                    ahead_behind: None,
                    suppress_git_details: false,
                    tokens: &entry.tokens,
                },
            );
            assert_eq!(spaces[0][0].style.dim, (value == "20").then_some(true));
        }
    }

    #[test]
    fn conditional_hide_removes_tokens_and_empty_rows() {
        let config: crate::config::SidebarConfig = toml::from_str(
            r##"
[agents]
rows = [[{ token = "machine", fg = "#61afef", rules = [{ equals = "Local", hide = true }] }, "agent"]]
[agents.rows_by_agent]
pi = [[{ token = "$load", rules = [{ lt = 50, hide = true }] }], ["agent"]]
[spaces]
rows = [[{ token = "$load", rules = [{ lt = 50, hide = true }] }], ["workspace"]]
"##,
        ).unwrap();
        let encoded = toml::to_string(&config).unwrap();
        assert!(encoded.contains("hide = true"));
        let config: crate::config::SidebarConfig = toml::from_str(&encoded).unwrap();
        let mut entry = entry();
        entry.canonical_agent = None;
        for (machine, count) in [("Local", 1), ("Remote", 2)] {
            let mut ctx = context(&entry);
            ctx.machine = Some(machine);
            let rows = agent_rows(&config.agents, ctx, "working");
            assert_eq!(rows[0].len(), count);
            assert_eq!(
                rows[0].last().unwrap().kind,
                ResolvedTokenKind::Agent("pi".into())
            );
        }
        entry.canonical_agent = Some(crate::detect::Agent::Pi);
        for (value, count) in [("20", 1), ("90", 2)] {
            entry.tokens.insert("load".into(), value.into());
            assert_eq!(
                agent_rows(&config.agents, context(&entry), "working").len(),
                count
            );
            let rows = space_rows(
                &config.spaces,
                SpaceTokenContext {
                    workspace: "repo",
                    worktree: None,
                    branch: None,
                    state_text: "working",
                    ahead_behind: None,
                    suppress_git_details: false,
                    tokens: &entry.tokens,
                },
            );
            assert_eq!(rows.len(), count);
        }
    }

    #[test]
    fn conditional_hide_preserves_first_match_wins() {
        for first in ["hide = false", "bold = true"] {
            let config: AgentsSidebarConfig = toml::from_str(&format!(
                "rows = [[{{ token = 'agent', rules = [{{ equals = 'pi', {first} }}, {{ contains = '', hide = true }}] }}]]"
            )).unwrap();
            let entry = entry();
            let rows = agent_rows(&config, context(&entry), "working");
            assert_eq!(rows[0][0].kind, ResolvedTokenKind::Agent("pi".into()));
        }
    }

    #[test]
    fn missing_custom_tokens_elide_rows_and_separators() {
        let entry = entry();
        let config = AgentsSidebarConfig {
            rows: vec![
                vec![
                    AgentSidebarToken::StateIcon,
                    AgentSidebarToken::Custom("missing".into()),
                ],
                vec![AgentSidebarToken::Custom("missing".into())],
                vec![AgentSidebarToken::Agent],
            ],
            ..Default::default()
        };

        let rows = agent_rows(&config, context(&entry), "working");

        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            vec![ResolvedToken::unstyled(ResolvedTokenKind::StateIcon)]
        );
        assert_eq!(
            rows[1],
            vec![ResolvedToken::unstyled(ResolvedTokenKind::Agent(
                "pi".into()
            ))]
        );
    }

    #[test]
    fn machine_token_only_resolves_for_multi_machine_rows() {
        let entry = entry();
        let config = AgentsSidebarConfig {
            rows: vec![vec![
                AgentSidebarToken::Machine,
                AgentSidebarToken::Workspace,
            ]],
            ..Default::default()
        };

        assert_eq!(
            agent_rows(&config, context(&entry), "working"),
            vec![vec![ResolvedToken::unstyled(ResolvedTokenKind::Workspace(
                "repo".into()
            ))]]
        );

        let mut remote_context = context(&entry);
        remote_context.machine = Some("Build");
        assert_eq!(
            agent_rows(&config, remote_context, "working"),
            vec![vec![
                ResolvedToken::unstyled(ResolvedTokenKind::Machine("Build".into())),
                ResolvedToken::unstyled(ResolvedTokenKind::Workspace("repo".into())),
            ]]
        );
    }

    #[test]
    fn state_text_and_arbitrary_values_are_independent_tokens() {
        let mut entry = entry();
        entry
            .tokens
            .insert("summary".into(), "reviewing auth".into());
        let config = AgentsSidebarConfig {
            rows: vec![vec![
                AgentSidebarToken::StateText,
                AgentSidebarToken::Custom("summary".into()),
            ]],
            ..Default::default()
        };

        assert_eq!(
            agent_rows(&config, context(&entry), "deep in the mines"),
            vec![vec![
                ResolvedToken::unstyled(ResolvedTokenKind::StateText("deep in the mines".into())),
                ResolvedToken::unstyled(ResolvedTokenKind::Custom("reviewing auth".into())),
            ]]
        );
    }

    #[test]
    fn codex_startup_uuid_displays_as_codex_only_in_title_tokens() {
        use crate::detect::Agent;
        let config = AgentsSidebarConfig {
            rows: vec![vec![
                AgentSidebarToken::TerminalTitle,
                AgentSidebarToken::TerminalTitleStripped,
                AgentSidebarToken::Custom("terminal_title".into()),
            ]],
            ..Default::default()
        };
        let uuid = "01a08a82-3f58-7890-aecb-fa10da123456";
        let upper = uuid.to_ascii_uppercase();
        for (agent, title, expected) in [
            (Some(Agent::Codex), uuid, "CODEX"),
            (Some(Agent::Codex), upper.as_str(), "CODEX"),
            (
                Some(Agent::Codex),
                "起動タイトルの修正",
                "起動タイトルの修正",
            ),
            (
                Some(Agent::Codex),
                "01a08a82-3f58-7890-aecb-fa10da12345z",
                "01a08a82-3f58-7890-aecb-fa10da12345z",
            ),
            (Some(Agent::Claude), uuid, uuid),
            (None, uuid, uuid),
        ] {
            let mut entry = entry();
            entry.canonical_agent = agent;
            entry.terminal_title = Some(title.into());
            entry.terminal_title_stripped = Some(title.into());
            entry.tokens.insert("terminal_title".into(), uuid.into());
            let rows = agent_rows(&config, context(&entry), "idle");
            for token in &rows[0][..2] {
                assert_eq!(
                    token.kind,
                    ResolvedTokenKind::TerminalTitle(expected.into())
                );
            }
            assert_eq!(rows[0][2].kind, ResolvedTokenKind::Custom(uuid.into()));
        }
    }

    #[test]
    fn terminal_title_builtins_are_distinct_from_custom_tokens() {
        let mut entry = entry();
        entry.terminal_title = Some("⠋ raw title".into());
        entry.terminal_title_stripped = Some("raw title".into());
        entry
            .tokens
            .insert("terminal_title".into(), "custom title".into());
        let config = AgentsSidebarConfig {
            rows: vec![vec![
                AgentSidebarToken::TerminalTitle,
                AgentSidebarToken::TerminalTitleStripped,
                AgentSidebarToken::Custom("terminal_title".into()),
            ]],
            ..Default::default()
        };

        assert_eq!(
            agent_rows(&config, context(&entry), "working"),
            vec![vec![
                ResolvedToken::unstyled(ResolvedTokenKind::TerminalTitle("⠋ raw title".into())),
                ResolvedToken::unstyled(ResolvedTokenKind::TerminalTitle("raw title".into())),
                ResolvedToken::unstyled(ResolvedTokenKind::Custom("custom title".into())),
            ]]
        );
    }

    #[test]
    fn known_agent_override_replaces_default_rows() {
        let mut config = AgentsSidebarConfig {
            rows: vec![vec![AgentSidebarToken::Workspace]],
            ..Default::default()
        };
        config
            .rows_by_agent
            .insert("pi".into(), vec![vec![AgentSidebarToken::Agent]]);
        let mut pi = entry();
        pi.agent_label = Some("renamed pi".into());

        assert_eq!(
            agent_rows(&config, context(&pi), "working"),
            vec![vec![ResolvedToken::unstyled(ResolvedTokenKind::Agent(
                "renamed pi".into()
            ))]]
        );

        pi.canonical_agent = None;
        assert_eq!(
            agent_rows(&config, context(&pi), "working"),
            vec![vec![ResolvedToken::unstyled(ResolvedTokenKind::Workspace(
                "repo".into()
            ))]]
        );
    }

    #[test]
    fn space_rows_render_worktree_token_only_when_present() {
        let config = SpacesSidebarConfig {
            rows: vec![
                vec![SpaceSidebarToken::Workspace],
                vec![SpaceSidebarToken::Worktree],
                vec![SpaceSidebarToken::Branch],
            ],
            ..SpacesSidebarConfig::default()
        };
        let tokens = std::collections::HashMap::new();
        let with = space_rows(
            &config,
            SpaceTokenContext {
                workspace: "prompts-box",
                worktree: Some("glittery-sleeping-hopcroft"),
                branch: Some("chore/x"),
                state_text: "idle",
                ahead_behind: None,
                tokens: &tokens,
                suppress_git_details: false,
            },
        );
        assert_eq!(with.len(), 3);
        assert!(matches!(
            &with[1][0].kind,
            ResolvedTokenKind::Worktree(name) if name == "wt:glittery-sleeping-hopcroft"
        ));
        let without = space_rows(
            &config,
            SpaceTokenContext {
                workspace: "prompts-box",
                worktree: None,
                branch: Some("main"),
                state_text: "idle",
                ahead_behind: None,
                tokens: &tokens,
                suppress_git_details: false,
            },
        );
        assert_eq!(without.len(), 2, "worktree row disappears when absent");
    }

    #[test]
    fn grouped_children_suppress_all_builtin_git_details() {
        let config = SpacesSidebarConfig::default();

        assert_eq!(
            space_rows(
                &config,
                SpaceTokenContext {
                    workspace: "feature",
                    worktree: None,
                    branch: Some("worktree/feature"),
                    state_text: "idle",
                    ahead_behind: Some((2, 1)),
                    tokens: &std::collections::HashMap::new(),
                    suppress_git_details: true,
                },
            ),
            vec![vec![
                ResolvedToken::unstyled(ResolvedTokenKind::StateIcon),
                ResolvedToken::unstyled(ResolvedTokenKind::Workspace("feature".into())),
            ]]
        );
    }

    #[test]
    fn workspace_custom_token_can_replace_git_specific_details() {
        let tokens = std::collections::HashMap::from([("jj_status".into(), "2 changes".into())]);
        let config = SpacesSidebarConfig {
            rows: vec![vec![SpaceSidebarToken::Custom("jj_status".into())]],
            ..Default::default()
        };

        assert_eq!(
            space_rows(
                &config,
                SpaceTokenContext {
                    workspace: "repo",
                    worktree: None,
                    branch: None,
                    state_text: "idle",
                    ahead_behind: None,
                    tokens: &tokens,
                    suppress_git_details: false,
                },
            ),
            vec![vec![ResolvedToken::unstyled(ResolvedTokenKind::Custom(
                "2 changes".into()
            ))]]
        );
    }

    #[test]
    fn folded_rows_replace_rows_and_mark_the_toggle_row_after_dropped_rows() {
        let config: AgentsSidebarConfig = toml::from_str(
            r#"
rows = [["$gone"], ["$title"], ["state_text"], ["agent"]]
folded_rows = [["$gone"], ["state_text", "$title"]]
fold_toggle_token = "$title"

[rows_by_agent]
pi = [["$gone"], ["state_text"], ["$title"]]
"#,
        )
        .unwrap();
        let mut entry = entry();
        entry.tokens.insert("title".into(), "space".into());

        let open = agent_rows_folded(&config, context(&entry), "idle", false);
        assert_eq!(open.rows.len(), 2, "rows_by_agent wins over rows");
        assert_eq!(
            open.toggle_row,
            Some(1),
            "a dropped row does not shift the mark"
        );

        let folded = agent_rows_folded(&config, context(&entry), "idle", true);
        assert_eq!(folded.rows.len(), 1);
        assert_eq!(folded.toggle_row, Some(0));

        entry.tokens.clear();
        assert_eq!(
            agent_rows_folded(&config, context(&entry), "idle", true).toggle_row,
            None,
            "no title value, no toggle line"
        );
    }

    #[test]
    fn folding_is_inert_without_both_folded_rows_and_a_toggle_token() {
        let mut entry = entry();
        entry.tokens.insert("title".into(), "space".into());
        for toml in [
            "rows = [[\"$title\"], [\"agent\"]]\nfolded_rows = [[\"state_text\"]]\n",
            "rows = [[\"$title\"], [\"agent\"]]\nfold_toggle_token = \"$title\"\n",
        ] {
            let config: AgentsSidebarConfig = toml::from_str(toml).unwrap();
            for folded in [false, true] {
                let result = agent_rows_folded(&config, context(&entry), "idle", folded);
                assert_eq!(result.rows.len(), 2, "{toml} folded={folded}");
                assert_eq!(result.toggle_row, None);
            }
        }
    }

    /// The folded line of a card with one background shell, `folded_line` as its second row.
    fn folded_shell_line(folded_line: &str) -> Vec<ResolvedTokenKind> {
        let config: AgentsSidebarConfig = toml::from_str(&format!(
            "rows = [[\"$title\"], [\"state_text\"]]\n\
             folded_rows = [[\"$title\"], {folded_line}]\n\
             fold_toggle_token = \"$title\"\n"
        ))
        .unwrap();
        let mut entry = with_tokens(&[
            ("title", "space"),
            ("agent_status", "idle"),
            ("background_shells", "1 shell"),
        ]);
        entry.terminal_title_stripped = Some("long title".into());
        let folded = agent_rows_folded(&config, context(&entry), "idle", true);
        folded.rows[1]
            .iter()
            .map(|token| token.kind.clone())
            .collect()
    }

    #[test]
    fn folded_row_puts_background_shells_right_after_the_status_token() {
        assert_eq!(
            folded_shell_line(r#"["state_icon", "$agent_status", "terminal_title_stripped"]"#),
            vec![
                ResolvedTokenKind::StateIcon,
                ResolvedTokenKind::Custom("idle".into()),
                ResolvedTokenKind::BackgroundShells("1 shell".into()),
                ResolvedTokenKind::TerminalTitle("long title".into()),
            ]
        );
    }

    #[test]
    fn folded_row_without_a_status_token_puts_background_shells_after_the_state_icon() {
        assert_eq!(
            folded_shell_line(r#"["state_icon", "terminal_title_stripped"]"#),
            vec![
                ResolvedTokenKind::StateIcon,
                ResolvedTokenKind::BackgroundShells("1 shell".into()),
                ResolvedTokenKind::TerminalTitle("long title".into()),
            ]
        );
    }

    #[test]
    fn an_unfolded_row_without_state_text_keeps_background_shells_at_its_end() {
        let config: AgentsSidebarConfig = toml::from_str(
            "rows = [[\"state_icon\", \"$agent_status\", \"terminal_title_stripped\"]]\n\
             folded_rows = [[\"state_icon\", \"$agent_status\"]]\n",
        )
        .unwrap();
        let mut entry = with_tokens(&[("agent_status", "idle"), ("background_shells", "1 shell")]);
        entry.terminal_title_stripped = Some("long title".into());
        let rows = agent_rows_folded(&config, context(&entry), "idle", false);
        assert_eq!(
            rows.rows[0]
                .iter()
                .map(|token| token.kind.clone())
                .collect::<Vec<_>>(),
            vec![
                ResolvedTokenKind::StateIcon,
                ResolvedTokenKind::Custom("idle".into()),
                ResolvedTokenKind::TerminalTitle("long title".into()),
                ResolvedTokenKind::BackgroundShells("1 shell".into()),
            ]
        );
    }

    #[test]
    fn a_row_with_state_text_still_gets_background_shells_at_its_end() {
        assert_eq!(
            folded_shell_line(r#"["state_text", "terminal_title_stripped"]"#),
            vec![
                ResolvedTokenKind::StateText("idle".into()),
                ResolvedTokenKind::TerminalTitle("long title".into()),
                ResolvedTokenKind::BackgroundShells("1 shell".into()),
            ]
        );
    }
}
