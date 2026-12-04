use super::*;

// Codex is only a registry key here; behavior tests supply synthetic rules.
fn remote_manifest(version: &str, state: &str, contains: &str) -> String {
    format!(
        r#"
id = "codex"
version = "{version}"
min_engine_version = 1
updated_at = "2026-06-10T12:00:00Z"

[[rules]]
id = "test"
state = "{state}"
contains = ["{contains}"]
"#
    )
}

fn local_manifest(state: &str, contains: &str) -> String {
    format!(
        r#"
id = "codex"

[[rules]]
id = "test"
state = "{state}"
contains = ["{contains}"]
"#
    )
}

fn rules_manifest(rules: &str) -> String {
    format!(
        r#"
id = "codex"

{rules}
"#
    )
}

fn with_manifest_dirs<T>(name: &str, f: impl FnOnce() -> T) -> T {
    let _guard = crate::config::test_config_env_lock().lock().unwrap();
    let old_config = std::env::var_os("XDG_CONFIG_HOME");
    let old_state = std::env::var_os("XDG_STATE_HOME");
    let base = std::env::temp_dir().join(format!(
        "herdr-manifest-loader-{name}-{}",
        std::process::id()
    ));
    let config_dir = base.join("config");
    let state_dir = base.join("state");
    let _ = std::fs::remove_dir_all(&base);
    std::env::set_var("XDG_CONFIG_HOME", &config_dir);
    std::env::set_var("XDG_STATE_HOME", &state_dir);
    reload_manifests();
    let result = f();
    match old_config {
        Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
        None => std::env::remove_var("XDG_CONFIG_HOME"),
    }
    match old_state {
        Some(value) => std::env::set_var("XDG_STATE_HOME", value),
        None => std::env::remove_var("XDG_STATE_HOME"),
    }
    reload_manifests();
    let _ = std::fs::remove_dir_all(&base);
    result
}

fn write_remote_codex(content: &str) {
    let path = crate::detect::manifest_update::remote_manifest_path(Agent::Codex);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
    reload_manifests();
}

fn write_remote_codex_without_reload(content: &str) {
    let path = crate::detect::manifest_update::remote_manifest_path(Agent::Codex);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn write_local_codex(content: &str) {
    let path = override_path(Agent::Codex).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
    reload_manifests();
}

#[test]
fn known_agent_no_match_defaults_to_idle_fallback() {
    with_manifest_dirs("no-match", || {
        write_local_codex(&local_manifest("working", "active-marker"));
        let explain = explain(Agent::Codex, "unmatched-marker");

        assert_eq!(explain.state, AgentState::Idle);
        assert!(!explain.visible_idle);
        assert_eq!(
            explain.fallback_reason.as_deref(),
            Some(DEFAULT_KNOWN_AGENT_IDLE_FALLBACK)
        );
    });
}

#[test]
fn background_shell_counter_is_independent_of_primary_state() {
    with_manifest_dirs("background-shell-counter", || {
        write_local_codex(&rules_manifest(
            r#"
[[rules]]
id = "ready"
state = "idle"
priority = 10
contains = ["ready"]

[[rules]]
id = "busy"
state = "working"
priority = 1000
contains = ["busy"]

[[rules]]
id = "approval"
state = "blocked"
priority = 2000
contains = ["approve"]

[[rules]]
id = "viewer"
state = "unknown"
priority = 500
skip_state_update = true
contains = ["viewer"]

[[rules]]
id = "counter"
state = "idle"
region = "bottom_non_empty_lines(1)"
line_regex = ['^counter=(?P<background_shells>\d+)$']
"#,
        ));

        for (screen, state, count) in [
            ("ready\ncounter=1", AgentState::Idle, Some(1)),
            ("busy\ncounter=2", AgentState::Working, Some(2)),
            ("approve\ncounter=10", AgentState::Blocked, Some(10)),
            ("ready\ncounter=0", AgentState::Idle, None),
            ("counter=2\nready", AgentState::Idle, None),
            ("ready\ncounter=4294967296", AgentState::Idle, None),
            ("viewer\ncounter=2", AgentState::Unknown, None),
            ("busy\nviewer\ncounter=2", AgentState::Working, None),
        ] {
            let result = explain(Agent::Codex, screen);
            assert_eq!(result.state, state, "{screen}");
            let json = explain_to_json_value(&result);
            assert_eq!(
                json.get("background_shells")
                    .and_then(serde_json::Value::as_u64),
                count,
                "{screen}"
            );
            assert_eq!(
                background_shells_with_input(
                    Agent::Codex,
                    DetectionInput {
                        screen,
                        osc_title: "",
                        osc_progress: ""
                    },
                ),
                count.map(|value| value as u32),
                "auxiliary-only observer: {screen}",
            );
        }
    });
}

#[test]
fn rule_semantics_apply_gates_priority_and_line_regex() {
    with_manifest_dirs("rule-semantics", || {
        write_local_codex(&rules_manifest(
            r#"
[[rules]]
id = "low_contains"
state = "idle"
priority = 1
contains = ["match"]

[[rules]]
id = "high_nested_gates"
state = "working"
priority = 10
contains = ["match"]
all = [
  { any = [{ regex = ["w[io]n"] }, { contains = ["fallback"] }] },
]
not = [
  { contains = ["blocked"] },
]

[[rules]]
id = "line_regex"
state = "blocked"
priority = 20
line_regex = ["^exact line$"]
"#,
        ));

        let high = explain(Agent::Codex, "match win");
        assert_eq!(high.state, AgentState::Working);
        assert_eq!(
            high.matched_rule.as_ref().map(|rule| rule.id.as_str()),
            Some("high_nested_gates")
        );

        let not_gate = explain(Agent::Codex, "match win blocked");
        assert_eq!(not_gate.state, AgentState::Idle);
        assert_eq!(
            not_gate.matched_rule.as_ref().map(|rule| rule.id.as_str()),
            Some("low_contains")
        );

        let line = explain(Agent::Codex, "before\nexact line\nafter");
        assert_eq!(line.state, AgentState::Blocked);
        assert_eq!(
            line.matched_rule.as_ref().map(|rule| rule.id.as_str()),
            Some("line_regex")
        );
    });
}

// A synthetic terminal protocol: live controls may precede a named divider
// and an optional panel, but a newer prompt/output makes them historical.
#[test]
fn end_anchored_footer_gates_allow_only_auxiliary_tail() {
    with_manifest_dirs("footer-tail", || {
        write_local_codex(&rules_manifest(
            r#"
[[rules]]
id = "live_controls"
state = "blocked"
region = "whole_recent"
regex = ['(?i)(?:^|\n)controls:\s+(?:confirm-marker|select-marker\s+navigate-marker)\s+cancel-marker[ \t]*\n---[^\n]*(?:\npanel: \d+(?:\nrow: [^\n]+)+(?:\n… \+\d+ pending)?)?(?:\n[ \t]*)*\z']
"#,
        ));
        let footer = "controls: select-marker navigate-marker cancel-marker";
        for tail in [
            "--- name",
            "--- name\npanel: 5\nrow: active\nrow: pending\nrow: pending\nrow: pending\nrow: done\n",
            "--- name\npanel: 5\nrow: active\nrow: done\n… +3 pending",
        ] {
            let live = format!("old output\n{footer}\n{tail}");
            assert_eq!(explain(Agent::Codex, &live).state, AgentState::Blocked);
            for later in [
                "new output",
                "prompt:",
                "--- next\nprompt:",
                "prompt: continue…",
                "working: processing…",
                "…ordinary output",
                "finished…",
                "… +2 arbitrary words",
            ] {
                assert_eq!(
                    explain(Agent::Codex, &format!("{live}\n{later}")).state,
                    AgentState::Idle
                );
            }
        }
        for tail in [
            "--- name\n… +2 pending",
            "--- name\nrow: active",
            "--- name\npanel: 5",
            "--- name\npanel: 5\nrow: active\n  working: processing…",
            "--- name\npanel: 5\nrow: active\n  prompt: continue…",
        ] {
            assert_eq!(
                explain(Agent::Codex, &format!("{footer}\n{tail}")).state,
                AgentState::Idle
            );
        }
        for controls in [
            "controls: confirm-marker cancel-marker",
            "controls: select-marker\nnavigate-marker cancel-marker",
            "controls:\nselect-marker\nnavigate-marker\ncancel-marker",
        ] {
            assert_eq!(
                explain(Agent::Codex, &format!("{controls}\n--- name")).state,
                AgentState::Blocked
            );
        }
        for controls in [
            "controls: select-marker cancel-marker",
            "controls: navigate-marker cancel-marker",
            "controls: confirm-marker",
            "controls: select-marker unrelated navigate-marker cancel-marker",
            "controls: select-marker\nprompt: navigate-marker cancel-marker",
        ] {
            assert_eq!(
                explain(
                    Agent::Codex,
                    &format!("confirm-marker navigate-marker\n{controls}\n--- name")
                )
                .state,
                AgentState::Idle
            );
        }
    });
}

#[test]
fn paired_alternatives_require_complete_gates_at_bottom_buffer() {
    with_manifest_dirs("paired-alternatives", || {
        write_local_codex(&rules_manifest(
            r#"
[[rules]]
id = "paired"
state = "blocked"
region = "bottom_non_empty_lines(3)"
visible_blocker = true
any = [
  { all = [
    { contains = ["alpha heading"] },
    { regex = ['alpha\s+control\s*\z'] },
  ] },
  { all = [
    { contains = ["beta heading"] },
    { regex = ['beta\s+control\s*\z'] },
  ] },
]
"#,
        ));
        for text in [
            "alpha heading\nalpha control",
            "beta heading\nbeta\ncontrol",
        ] {
            let result = explain(Agent::Codex, text);
            assert_eq!(result.state, AgentState::Blocked);
            assert!(result.visible_blocker);
        }
        for text in [
            "alpha heading\nbeta control",
            "beta heading\nalpha control",
            "beta control",
            "beta heading",
            "beta heading\nbeta control\nnewer content",
            "beta heading\nfiller one\nfiller two\nbeta control",
        ] {
            let result = explain(Agent::Codex, text);
            assert!(result.matched_rule.is_none(), "{text}");
            assert!(!result.visible_blocker, "{text}");
        }
    });
}

#[test]
fn remote_manifest_loads_between_local_override_and_bundled() {
    with_manifest_dirs("remote-source", || {
        write_remote_codex(&remote_manifest("9999.01.01.1", "blocked", "remote-ready"));

        let explain = explain(Agent::Codex, "remote-ready");

        assert_eq!(explain.state, AgentState::Blocked);
        assert!(matches!(
            explain.source,
            Some(ManifestSource::Remote { .. })
        ));
        assert_eq!(explain.manifest_version.as_deref(), Some("9999.01.01.1"));
        assert_eq!(
            explain.cached_remote_version.as_deref(),
            Some("9999.01.01.1")
        );
    });
}

#[test]
fn fallback_explain_preserves_active_manifest_version() {
    with_manifest_dirs("fallback-version", || {
        write_remote_codex(&remote_manifest("9999.01.01.1", "blocked", "remote-ready"));

        let explain = explain(Agent::Codex, "ordinary prompt text");

        assert_eq!(explain.state, AgentState::Idle);
        assert_eq!(
            explain.fallback_reason.as_deref(),
            Some(DEFAULT_KNOWN_AGENT_IDLE_FALLBACK)
        );
        assert_eq!(explain.manifest_version.as_deref(), Some("9999.01.01.1"));
        assert!(matches!(
            explain.source,
            Some(ManifestSource::Remote { .. })
        ));
    });
}

#[test]
fn older_cached_remote_manifest_does_not_shadow_newer_bundled_manifest() {
    with_manifest_dirs("older-remote-bundled-fallback", || {
        write_remote_codex(&remote_manifest("2026.06.10.0", "blocked", "remote-ready"));

        let explain = explain(Agent::Codex, "remote-ready");

        assert!(matches!(explain.source, Some(ManifestSource::Bundled)));
        assert_eq!(
            explain.cached_remote_version.as_deref(),
            Some("2026.06.10.0")
        );
        assert!(explain
            .warning
            .as_deref()
            .is_some_and(|warning| warning.contains("older than bundled")));
    });
}

#[test]
fn fork_build_keeps_bundled_manifest_over_newer_cached_remote() {
    with_manifest_dirs("fork-ignores-remote", || {
        write_remote_codex_without_reload(&remote_manifest(
            "9999.01.01.1",
            "blocked",
            "remote-ready",
        ));
        let bundled = bundled_manifest(Agent::Codex).unwrap();

        let fork = read_remote_manifest_for_channel(Agent::Codex, &bundled, "fork").unwrap();
        assert!(matches!(fork.source, ManifestSource::Bundled));
        assert_eq!(fork.cached_remote_version.as_deref(), Some("9999.01.01.1"));
        assert!(fork
            .warning
            .as_deref()
            .is_some_and(|warning| warning.contains("fork builds keep their bundled rules")));

        for channel in ["stable", "preview"] {
            let loaded = read_remote_manifest_for_channel(Agent::Codex, &bundled, channel).unwrap();
            assert!(matches!(loaded.source, ManifestSource::Remote { .. }));
        }
    });
}

/// Rules only the fork carries. An upstream merge that drops one, or a manifest
/// edit that renames it, must fail here instead of silently going inactive.
#[test]
fn bundled_manifests_keep_fork_only_rules() {
    for (agent, rule_id) in [
        (Agent::Claude, "background_agents_working"),
        (Agent::Hermes, "background_subagents_working"),
        (Agent::Codex, "trust_directory"),
        (Agent::Codex, "background_shell_count"),
        (Agent::Antigravity, "background_shell_count"),
    ] {
        let manifest = bundled_manifest(agent).unwrap();
        assert!(
            manifest.rules.iter().any(|rule| rule.id == rule_id),
            "{} lost fork rule {rule_id}",
            agent_label(agent)
        );
    }
    let claude = bundled_manifest(Agent::Claude).unwrap();
    let waits = claude
        .rules
        .iter()
        .find(|rule| rule.id == "background_agents_working")
        .unwrap();
    assert!(
        format!("{waits:?}").contains("dynamic workflows?"),
        "claude background wait must keep the fork's dynamic workflow alternative (#23)"
    );
}

#[test]
fn local_override_shadows_cached_remote_manifest() {
    with_manifest_dirs("local-shadows-remote", || {
        write_remote_codex(&remote_manifest("9999.01.01.1", "blocked", "remote-ready"));
        write_local_codex(&local_manifest("idle", "local-ready"));

        let explain = explain(Agent::Codex, "local-ready");

        assert_eq!(explain.state, AgentState::Idle);
        assert!(matches!(explain.source, Some(ManifestSource::Override(_))));
        assert!(explain.local_override_shadowing_remote);
        assert_eq!(
            explain.cached_remote_version.as_deref(),
            Some("9999.01.01.1")
        );
    });
}

#[test]
fn invalid_local_override_falls_back_to_cached_remote_manifest() {
    with_manifest_dirs("invalid-local-remote-fallback", || {
        write_remote_codex(&remote_manifest("9999.01.01.1", "blocked", "remote-ready"));
        write_local_codex("id = ");

        let explain = explain(Agent::Codex, "remote-ready");

        assert_eq!(explain.state, AgentState::Blocked);
        assert!(matches!(
            explain.source,
            Some(ManifestSource::Remote { .. })
        ));
        assert!(explain.warning.is_some());
    });
}

#[test]
fn detection_uses_cached_manifest_until_explicit_reload() {
    with_manifest_dirs("cache-boundary", || {
        write_remote_codex(&remote_manifest("9999.01.01.1", "blocked", "cached-ready"));

        let cached = explain(Agent::Codex, "cached-ready");
        assert_eq!(cached.state, AgentState::Blocked);
        assert!(matches!(cached.source, Some(ManifestSource::Remote { .. })));
        assert_eq!(
            cached.matched_rule.as_ref().map(|rule| rule.id.as_str()),
            Some("test")
        );

        write_remote_codex_without_reload(&remote_manifest("9999.01.01.2", "working", "new-ready"));

        let unchanged = explain(Agent::Codex, "new-ready");
        assert_eq!(unchanged.state, AgentState::Idle);
        assert_eq!(
            unchanged.fallback_reason.as_deref(),
            Some(DEFAULT_KNOWN_AGENT_IDLE_FALLBACK)
        );
        assert_eq!(
            unchanged.cached_remote_version.as_deref(),
            Some("9999.01.01.1")
        );

        reload_manifests();

        let reloaded = explain(Agent::Codex, "new-ready");
        assert_eq!(reloaded.state, AgentState::Working);
        assert_eq!(
            reloaded.cached_remote_version.as_deref(),
            Some("9999.01.01.2")
        );
        assert_eq!(
            reloaded.matched_rule.as_ref().map(|rule| rule.id.as_str()),
            Some("test")
        );
    });
}

#[test]
fn compiled_rules_are_shared_until_manifest_reload() {
    with_manifest_dirs("shared-compiled-rules", || {
        write_remote_codex(&format!(
            "{}\nregex = ['^cached-[a-z]+$']\n",
            remote_manifest("9999.01.01.1", "blocked", "cached-ready")
        ));
        let first = load_manifest(Agent::Codex).unwrap();
        let second = load_manifest(Agent::Codex).unwrap();
        assert!(!first.compiled_rules.is_empty());
        assert_eq!(
            first.compiled_rules.as_ptr(),
            second.compiled_rules.as_ptr(),
            "cached loads must retain the same compiled rules and regex search caches"
        );

        write_remote_codex_without_reload(&format!(
            "{}\nregex = ['^new-[a-z]+$']\n",
            remote_manifest("9999.01.01.2", "working", "new-ready")
        ));
        let unchanged = load_manifest(Agent::Codex).unwrap();
        assert_eq!(
            first.compiled_rules.as_ptr(),
            unchanged.compiled_rules.as_ptr()
        );

        reload_manifests_for_agents(&[Agent::Codex]);
        let reloaded = load_manifest(Agent::Codex).unwrap();
        let shared_reload = load_manifest(Agent::Codex).unwrap();
        assert_ne!(
            first.compiled_rules.as_ptr(),
            reloaded.compiled_rules.as_ptr()
        );
        assert_eq!(
            reloaded.compiled_rules.as_ptr(),
            shared_reload.compiled_rules.as_ptr()
        );
        assert!(compiled_rule_matches(
            &first.compiled_rules[0],
            "cached-ready"
        ));
        assert!(!compiled_rule_matches(
            &first.compiled_rules[0],
            "new-ready"
        ));
        assert_eq!(
            explain(Agent::Codex, "new-ready").state,
            AgentState::Working
        );

        std::thread::scope(|scope| {
            for _ in 0..4 {
                let reloaded = &reloaded;
                scope.spawn(move || {
                    let loaded = load_manifest(Agent::Codex).unwrap();
                    assert_eq!(
                        loaded.compiled_rules.as_ptr(),
                        reloaded.compiled_rules.as_ptr()
                    );
                    for _ in 0..8 {
                        assert_eq!(detect(Agent::Codex, "new-ready").state, AgentState::Working);
                    }
                });
            }
        });
    });
}

#[test]
fn osc_regions_use_separate_inputs_and_share_rule_priority() {
    with_manifest_dirs("osc-regions", || {
        write_local_codex(&rules_manifest(
            r#"
[[rules]]
id = "screen"
state = "idle"
priority = 10
region = "whole_recent"
visible_idle = true
contains = ["screen-marker"]

[[rules]]
id = "title"
state = "working"
priority = 20
region = "osc_title"
visible_working = true
regex = ['^title-marker$']

[[rules]]
id = "progress"
state = "blocked"
priority = 30
region = "osc_progress"
visible_blocker = true
regex = ['^progress-marker$']
"#,
        ));
        for (screen, title, progress, state, rule) in [
            ("screen-marker", "", "", AgentState::Idle, "screen"),
            (
                "screen-marker",
                "title-marker",
                "",
                AgentState::Working,
                "title",
            ),
            (
                "screen-marker",
                "title-marker",
                "progress-marker",
                AgentState::Blocked,
                "progress",
            ),
            (
                "screen-marker title-marker progress-marker",
                "",
                "",
                AgentState::Idle,
                "screen",
            ),
        ] {
            let input = DetectionInput {
                screen,
                osc_title: title,
                osc_progress: progress,
            };
            let result = explain_with_input(Agent::Codex, input);
            assert_eq!(result.state, state);
            assert_eq!(
                result
                    .matched_rule
                    .as_ref()
                    .map(|matched| matched.id.as_str()),
                Some(rule)
            );
            let detection =
                crate::detect::detect_agent_with_osc(Some(Agent::Codex), screen, title, progress);
            assert_eq!(detection.state, state);
            assert_eq!(detection.visible_idle, state == AgentState::Idle);
            assert_eq!(detection.visible_working, state == AgentState::Working);
            assert_eq!(detection.visible_blocker, state == AgentState::Blocked);
        }
        let swapped = explain_with_input(
            Agent::Codex,
            DetectionInput {
                screen: "",
                osc_title: "progress-marker",
                osc_progress: "title-marker",
            },
        );
        assert!(swapped.matched_rule.is_none());
    });
}

#[test]
fn skip_rule_suppresses_state_update_without_visible_state_evidence() {
    with_manifest_dirs("skip-rule", || {
        write_local_codex(&rules_manifest(
            r#"
[[rules]]
id = "activity"
state = "working"
priority = 10
visible_working = true
contains = ["activity-marker"]

[[rules]]
id = "overlay"
state = "unknown"
priority = 20
skip_state_update = true
contains = ["overlay-marker"]
"#,
        ));
        let screen = "activity-marker overlay-marker";
        let result = explain(Agent::Codex, screen);
        assert_eq!(result.state, AgentState::Unknown);
        assert!(result.skip_state_update);
        assert_eq!(
            result.skipped_update_reason.as_deref(),
            Some("matched_rule:overlay")
        );
        assert!(!result.visible_idle);
        assert!(!result.visible_working);
        assert!(!result.visible_blocker);
        assert!(detect(Agent::Codex, screen).skip_state_update);
    });
}

#[test]
fn screen_regions_extract_structure_without_classifying_agent_state() {
    for (screen, spec, expected) in [
        ("old\n\nnew\n", "bottom_lines(2)", "\nnew\n"),
        (
            "before\n› input\nafter\n",
            "after_last_prompt_marker",
            "after\n",
        ),
        (
            "before\n› input\nafter\n",
            "before_current_prompt_marker",
            "before\n",
        ),
        (
            "before\n› input\nafter\n",
            "whole_recent_without_current_prompt_marker",
            "",
        ),
        (
            "no marker\n",
            "whole_recent_without_current_prompt_marker",
            "no marker\n",
        ),
        (
            "• old\n■ latest\n› input\n",
            "current_prompt_block_marker",
            "■ latest",
        ),
        (
            "• old\n■ latest\n› input\n",
            "after_current_prompt_block_marker",
            "■ latest\n› input\n",
        ),
        ("› old\n• new\n", "current_prompt_block_marker", ""),
        (
            "above\n\n───\nbody\n───\nfooter\n",
            "above_prompt_box",
            "above\n\n",
        ),
        (
            "above\n\n───\nbody\n───\nfooter\n",
            "last_non_empty_above_prompt_box",
            "above",
        ),
        (
            "above\n───\nbody\n───\nfooter\n",
            "prompt_box_body",
            "body\n",
        ),
        (
            "above\n───\nbody\n───\nfooter\n",
            "after_last_horizontal_rule",
            "footer\n",
        ),
    ] {
        assert_eq!(
            region(
                DetectionInput {
                    screen,
                    osc_title: "",
                    osc_progress: ""
                },
                spec
            ),
            expected,
            "region={spec}"
        );
    }
}

#[test]
fn all_bundled_manifests_parse_and_validate() {
    for agent in Agent::SCREEN_MANIFEST_AGENTS {
        assert!(
            bundled_manifest(agent).is_some(),
            "missing bundled manifest for {}",
            agent_label(agent)
        );
    }
}

#[test]
fn manifest_validation_rejects_unknown_fields_empty_rules_invalid_regions_and_regexes() {
    assert!(parse_manifest(
        r#"
id = "codex"

[[rules]]
id = "typo"
state = "working"
contain = ["Working"]
"#
    )
    .is_err());
    assert!(parse_manifest(
        r#"
id = "codex"

[[rules]]
id = "empty"
state = "working"
"#
    )
    .is_err());
    assert!(parse_manifest(
        r#"
id = "codex"

[[rules]]
id = "bad_region"
state = "working"
region = "after_last_promt_marker"
contains = ["Working"]
"#
    )
    .is_err());
    assert!(parse_manifest(
        r#"
id = "codex"

[[rules]]
id = "bad_regex"
state = "working"
regex = ["["]
"#
    )
    .is_err());
    assert!(parse_manifest(
        r#"
id = "codex"

[[rules]]
id = "bad_nested_regex"
state = "working"
any = [{ line_regex = ["["] }]
"#
    )
    .is_err());
}

#[test]
fn manifest_validation_keeps_skip_rules_neutral() {
    assert!(parse_manifest(
        r#"
id = "codex"

[[rules]]
id = "bad_skip_state"
state = "idle"
skip_state_update = true
contains = ["menu"]
"#
    )
    .is_err());
    assert!(parse_manifest(
        r#"
id = "codex"

[[rules]]
id = "bad_skip_visible"
state = "unknown"
skip_state_update = true
visible_blocker = true
contains = ["menu"]
"#
    )
    .is_err());
}

#[test]
fn manifest_validation_rejects_excessive_rule_count() {
    let mut manifest = String::from(
        r#"
id = "codex"
"#,
    );
    for index in 0..129 {
        manifest.push_str(&format!(
            r#"
[[rules]]
id = "rule_{index}"
state = "idle"
contains = ["ready"]
"#
        ));
    }
    assert!(parse_manifest(&manifest).is_err());
}

#[test]
fn manifest_validation_rejects_excessive_gate_depth() {
    let manifest = r#"
id = "codex"

[[rules]]
id = "deep"
state = "idle"
contains = ["ready"]
all = [
  { contains = ["1"], all = [
    { contains = ["2"], all = [
      { contains = ["3"], all = [
        { contains = ["4"], all = [
          { contains = ["5"], all = [
            { contains = ["6"], all = [
              { contains = ["7"], all = [
                { contains = ["8"], all = [
                  { contains = ["9"] },
                ] },
              ] },
            ] },
          ] },
        ] },
      ] },
    ] },
  ] },
]
"#;
    assert!(parse_manifest(manifest).is_err());
}

#[test]
fn manifest_validation_rejects_excessive_matchers() {
    let matchers = (0..33)
        .map(|index| format!(r#""m{index}""#))
        .collect::<Vec<_>>()
        .join(", ");
    let manifest = format!(
        r#"
id = "codex"

[[rules]]
id = "many"
state = "idle"
contains = [{matchers}]
"#
    );
    assert!(parse_manifest(&manifest).is_err());
}

#[test]
fn bottom_non_empty_lines_uses_bottom_occurrence_for_repeated_text() {
    let content = "marker\nold\n\nmiddle\nmarker\nnew\n";
    assert_eq!(
        region(
            DetectionInput {
                screen: content,
                osc_title: "",
                osc_progress: ""
            },
            "bottom_non_empty_lines(2)"
        ),
        "marker\nnew\n"
    );
}

#[test]
fn top_non_empty_lines_uses_top_occurrence_for_repeated_text() {
    let content = "\nmarker\nold\n\nmiddle\nmarker\nnew\n";
    assert_eq!(
        region(
            DetectionInput {
                screen: content,
                osc_title: "",
                osc_progress: ""
            },
            "top_non_empty_lines(2)"
        ),
        "\nmarker\nold\n"
    );
}

#[test]
fn top_non_empty_lines_requires_a_canonical_positive_bounded_count() {
    let name = "top_non_empty_lines";
    assert!(validate_region_name(&format!("{name}(1)")).is_ok());
    assert!(validate_region_name(&format!("{name}({})", u16::MAX)).is_ok());
    for count in ["0", "01", "+1", "65536", "999999999999999999999999"] {
        assert!(
            validate_region_name(&format!("{name}({count})")).is_err(),
            "{name} accepted invalid count {count}"
        );
    }
}

#[test]
fn top_non_empty_lines_requires_engine_three_when_declared() {
    let manifest = r#"
id = "codex"
version = "1"
min_engine_version = 2

[[rules]]
id = "background"
state = "working"
region = " top_non_empty_lines(1) "
contains = ["active"]
"#;
    assert!(parse_manifest(manifest).is_err());
}

// ---------------------------------------------------------------------------
// OSC rule tests — exercise the new osc_title / osc_progress regions against
// the bundled Claude and Codex manifests.
// ---------------------------------------------------------------------------

fn osc_explain(
    agent: Agent,
    screen: &str,
    osc_title: &str,
    osc_progress: &str,
) -> DetectionExplain {
    explain_with_input(
        agent,
        DetectionInput {
            screen,
            osc_title,
            osc_progress,
        },
    )
}

// --- Claude OSC rules ---

#[test]
fn claude_background_shell_counter_ignores_zero_history_and_prompt_text() {
    for screen in [
        "─────────────────────────\n❯\n─────────────────────────\n  ⏵⏵ auto mode on · 0 shells · ← for agents\n",
        "✻ Sautéed for 10s · 2 shells still running\n─────────────────────────\n❯\n─────────────────────────\n  ⏵⏵ auto mode on · ← for agents\n",
        "─────────────────────────\n❯ explain ⏵⏵ auto mode on · 2 shells\n─────────────────────────\n  ⏵⏵ auto mode on · ← for agents\n",
    ] {
        let result = osc_explain(Agent::Claude, screen, "", "");
        assert_eq!(result.state, AgentState::Idle, "{screen}");
        assert!(!result.visible_working, "{screen}");
    }
}

#[test]
fn claude_background_shell_counter_reads_comma_separated_footer() {
    for (footer, expected) in [
        (
            "  ⏵⏵ bypass permissions on · 2 shells, 1 monitor · ← 1 agent\n",
            2,
        ),
        ("  ⏵⏵ auto mode on · 1 shell · ← for agents\n", 1),
        ("  ⏵⏵ auto mode on · 3 shells\n", 3),
    ] {
        let screen = format!("─────────────────────────\n❯\n─────────────────────────\n{footer}");
        let result = osc_explain(Agent::Claude, &screen, "", "");
        assert_eq!(result.background_shells, Some(expected), "{footer}");
    }
}

/// The bottom of a Codex 0.173.0 screen read with `herdr agent read --source detection`,
/// `status` the line above the prompt.
fn codex_screen(status: &str) -> String {
    format!(
        "• わせにちゃん、sleep 900 をバックグラウンド端末で起動したよ。\n\n  Worked for 14s • 7:42 PM\n\n\n{status}\n\n\n› Ask Codex to do anything\n\n  GPT-6.2-Sol medium · Context 4% used · weekly 99% left · Standard\n  ← for agents · ? for shortcuts\n"
    )
}

#[test]
fn codex_background_shell_counter_reads_background_terminals() {
    for (status, expected) in [
        (
            "  1 background terminal running · /ps to view · /stop to close",
            1,
        ),
        (
            "  2 background terminals running · /ps to view · /stop to close",
            2,
        ),
    ] {
        // The count is read, and the title still decides the state.
        let result = osc_explain(Agent::Codex, &codex_screen(status), "project", "");
        assert_eq!(result.background_shells, Some(expected), "{status}");
        assert_codex_title_idle_fallback(&result);
    }
}

#[test]
fn codex_live_turn_with_background_terminals_remains_working() {
    let screen = codex_screen(
        "• Working (26s • esc to interrupt) · 2 background terminals running · /ps to view · /stop to close",
    );
    let result = osc_explain(Agent::Codex, &screen, "project", "");
    assert_eq!(result.background_shells, Some(2));
    assert_eq!(result.state, AgentState::Working);
    assert!(result.visible_working);
}

#[test]
fn codex_background_shell_counter_ignores_transcript_and_prompt_text() {
    for screen in [
        codex_screen(""),
        // A quoted footer in the transcript is not the live line above the prompt.
        codex_screen("  1 background terminal running · /ps to view · /stop to close\n\n• done"),
        "  0 background terminals running · /ps to view\n\n› Ask Codex to do anything\n".into(),
        "› 2 background terminals running · /ps to view\n\n  ← for agents · ? for shortcuts\n"
            .into(),
    ] {
        let result = osc_explain(Agent::Codex, &screen, "", "");
        assert_eq!(result.background_shells, None, "{screen}");
    }
}

/// The bottom of an Antigravity CLI 1.5.23 screen read with
/// `herdr agent read --source detection`: `above` the turn above the prompt
/// box, `panel` the background task rows under it (none when empty).
fn agy_screen(above: &str, panel: &str) -> String {
    let rule = "─".repeat(40);
    if panel.is_empty() {
        format!("{above}{rule}\n>\n{rule}\n")
    } else {
        format!("{above}{rule}\n>\n{rule}\n{panel}{rule}\n")
    }
}

const AGY_TURN: &str = "● Bash(sleep 700) (ctrl+o to expand)\n\n  OK\n\n";

#[test]
fn agy_background_shell_counter_counts_panel_rows() {
    for (panel, expected) in [
        ("  ● [01:34:24] sleep 600 running\n", 1),
        (
            "  ● [01:34:46] sleep 700 running\n  ○ [01:34:45] sleep 30 running\n  ● [01:28:09] 3m timer running\n",
            2,
        ),
        (
            "  ● [01:38:42] sleep 905 && echo aaaaaaaaaaaaaaaaaaaa... running\n  ● [01:35:55] sleep 804 running\n  ● [01:35:54] sleep 803 running\n  ● [01:35:54] sleep 802 running\n  ↓ 4 more\n",
            8,
        ),
        // Only the exact word "timer" marks a timer row.
        (
            "  ● [01:40:00] make build running\n  ● [01:40:01] sleep time running\n  ● [01:40:02] sleep timers running\n",
            3,
        ),
    ] {
        let screen = agy_screen(AGY_TURN, panel);
        let result = explain(Agent::Antigravity, &screen);
        assert_eq!(result.background_shells, Some(expected), "{panel}");
        assert_eq!(result.state, AgentState::Idle, "{panel}");
        assert_eq!(
            background_shells_with_input(
                Agent::Antigravity,
                DetectionInput {
                    screen: &screen,
                    osc_title: "",
                    osc_progress: "",
                },
            ),
            Some(expected),
            "auxiliary-only observer: {panel}",
        );
    }
}

#[test]
fn agy_live_turn_with_background_shells_remains_working() {
    let screen = agy_screen(
        "> Run \"sleep 25\" in the foreground\n⣷  Running command...\n└ Tip: Use /help to see all commands.\n",
        "  ● [01:35:55] sleep 804 running\n  ● [01:35:54] sleep 803 running\n  ● [01:35:54] sleep 802 running\n  ● [01:35:53] sleep 801 running\n  ↓ 3 more\n",
    );
    let result = explain(Agent::Antigravity, &screen);
    assert_eq!(result.background_shells, Some(7));
    assert_eq!(result.state, AgentState::Working);
}

#[test]
fn agy_background_shell_counter_ignores_transcript_and_prompt_text() {
    for screen in [
        agy_screen(AGY_TURN, ""),
        // A row-shaped line in the turn above the prompt box is not the panel.
        agy_screen("  ● [01:34:24] sleep 600 running\n\n", ""),
        agy_screen(
            "  The background command sleep 30 has completed (exit code 0).\n\n",
            "",
        ),
        "─────\n> ● [01:34:24] sleep 600 running\n─────\n".into(),
        // A Schedule timer is not a shell.
        agy_screen(AGY_TURN, "  ● [01:28:09] 3m timer running\n"),
        // A fold with no shell row above it is not a task list.
        agy_screen(AGY_TURN, "  ↓ 12 more\n"),
        agy_screen(
            AGY_TURN,
            "  ● [01:28:09] 3m timer running\n  ● [01:28:08] 5m timer running\n  ● [01:28:07] 7m timer running\n  ● [01:28:06] 9m timer running\n  ↓ 2 more\n",
        ),
        // A count past u32 is not a count.
        agy_screen(
            AGY_TURN,
            "  ● [01:34:24] sleep 600 running\n  ↓ 4294967295 more\n",
        ),
    ] {
        let result = explain(Agent::Antigravity, &screen);
        assert_eq!(result.background_shells, None, "{screen}");
    }
}

#[test]
fn claude_live_turn_with_background_shell_remains_working() {
    let screen = concat!(
        "────────────────────────────────────────────────────────────────\n",
        "❯\n",
        "────────────────────────────────────────────────────────────────\n",
        "  ⏵⏵ auto mode on · 1 shell · esc to interrupt\n",
    );
    let result = osc_explain(Agent::Claude, screen, "", "");

    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("live_turn_working")
    );
    assert!(result.visible_working);
}

#[test]
fn claude_blocker_with_background_shell_remains_blocked() {
    let screen = concat!(
        "do you want to proceed?\n",
        "bash command: rm -rf /tmp/test\n",
        "❯ 1. Yes\n",
        "  2. No\n\n",
        "Esc to cancel · Tab to amend · ctrl+e to explain\n",
        "  ⏵⏵ auto mode on · 1 shell · ← for agents\n",
    );
    let result = osc_explain(Agent::Claude, screen, "", "");

    assert_eq!(result.state, AgentState::Blocked);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("bash_permission_prompt")
    );
    assert!(result.visible_blocker);
    assert!(!result.visible_working);
}

#[test]
fn claude_bash_prompt_with_dont_ask_again_option_matches_bash_rule() {
    // Captured from a Bash approval prompt at its resting cursor position. The
    // "don't ask again" choice pushes No to option 3, so the only cursor-free
    // option line is one bash_permission_prompt used not to cover, which let
    // the narrower generic_permission_prompt claim the prompt instead (#2650).
    let screen = concat!(
        "────────────────────────────────────────────────────────────────
",
        " Bash command

",
        "   curl -sS -o /tmp/probe.html https://example.com
",
        "   Download example.com to /tmp/probe.html

",
        " This command requires approval

",
        " Do you want to proceed?
",
        " ❯ 1. Yes
",
        "   2. Yes, and don't ask again for: curl *
",
        "   3. No

",
        " Esc to cancel · Tab to amend · ctrl+e to explain
",
    );
    let result = osc_explain(Agent::Claude, screen, "", "");

    assert_eq!(result.state, AgentState::Blocked);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("bash_permission_prompt")
    );
    assert!(result.visible_blocker);
}

#[test]
fn claude_permission_prompt_matches_at_every_cursor_position() {
    // The selected option carries "❯", so no option branch may assume its line
    // is cursor-free. Walk the cursor across both option layouts.
    let layouts: [&[&str]; 2] = [
        &[" ❯ 1. Yes", "   2. No"],
        &[
            " ❯ 1. Yes",
            "   2. Yes, and don't ask again for: curl *",
            "   3. No",
        ],
    ];

    for layout in layouts {
        for selected in 0..layout.len() {
            let options: Vec<String> = layout
                .iter()
                .enumerate()
                .map(|(index, line)| {
                    let bare = line.trim_start().trim_start_matches('❯').trim_start();
                    if index == selected {
                        format!(" ❯ {bare}")
                    } else {
                        format!("   {bare}")
                    }
                })
                .collect();
            let screen = format!(
                concat!(
                    "────────────────────────────────────────────────────────────────
",
                    " Bash command

",
                    "   curl -sS https://example.com

",
                    " Do you want to proceed?
",
                    "{}

",
                    " Esc to cancel · Tab to amend · ctrl+e to explain
",
                ),
                options.join("\n"),
            );
            let result = osc_explain(Agent::Claude, &screen, "", "");

            assert_eq!(
                result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
                Some("bash_permission_prompt"),
                "{options:?} selected={selected}"
            );
            assert_eq!(result.state, AgentState::Blocked, "selected={selected}");
            assert!(result.visible_blocker, "selected={selected}");
        }
    }
}

// Captured from Claude Code 2.1.295 in focus mode: the foreground turn ended
// while a background subagent kept running. Focus mode appends the hidden
// message count to the wait line.
const CLAUDE_FOCUS_MODE_PROMPT_BOX: &str = concat!(
    "────────────────────────────────────────────────────────────────\n",
    "❯\n",
    "────────────────────────────────────────────────────────────────\n",
    "   Fable 5.1  repro  ━━━━━━━━━━ 7%\n",
    "  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents\n",
    "\n",
    "  ● main\n",
    "  ◯ general-purpose  Run sleep 600 then report\n",
);

#[test]
fn claude_background_agent_wait_with_focus_mode_suffix_is_working() {
    let screen = format!(
        concat!(
            "● Launched the agent in the background.\n\n",
            "✻ Waiting for 1 background agent to finish · 4 messages hidden (/focus to show)\n",
            "\n\n",
            "{}"
        ),
        CLAUDE_FOCUS_MODE_PROMPT_BOX
    );
    let result = osc_explain(Agent::Claude, &screen, "", "");

    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("background_agents_working")
    );
    assert!(result.visible_working);
}

#[test]
fn claude_background_agent_wait_without_suffix_is_still_working() {
    let screen = format!(
        concat!("✻ Waiting for 2 background agents to finish\n\n", "{}"),
        CLAUDE_FOCUS_MODE_PROMPT_BOX
    );
    let result = osc_explain(Agent::Claude, &screen, "", "");

    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("background_agents_working")
    );
}

#[test]
fn claude_running_agents_line_after_wait_is_working() {
    // While the agents run, Claude adds "● Running N agents…" under the wait
    // line, so that is the newest line above the prompt box.
    let screen = format!(
        concat!(
            "✻ Waiting for 1 background agent to finish · 4 messages hidden (/focus to show)\n",
            "\n",
            "● Running 1 agent…\n",
            "\n\n",
            "{}"
        ),
        CLAUDE_FOCUS_MODE_PROMPT_BOX
    );
    let result = osc_explain(Agent::Claude, &screen, "", "");

    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("background_agents_working")
    );
}

#[test]
fn claude_dynamic_workflow_wait_with_focus_mode_suffix_is_working() {
    // A Workflow tool run (ultracode) parks the main turn on the same kind of
    // wait line, naming "dynamic workflow" instead of "background agent".
    let screen = format!(
        concat!(
            "● 監査ワークフローを実行中。完了したら HTML を開く。\n\n",
            "✻ Waiting for 1 dynamic workflow to finish · 17 messages hidden (/focus to show)\n",
            "\n\n",
            "{}"
        ),
        CLAUDE_FOCUS_MODE_PROMPT_BOX
    );
    let result = osc_explain(Agent::Claude, &screen, "", "");

    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("background_agents_working")
    );
    assert!(result.visible_working);
}

#[test]
fn claude_dynamic_workflows_wait_without_suffix_is_still_working() {
    let screen = format!(
        concat!("✻ Waiting for 2 dynamic workflows to finish\n\n", "{}"),
        CLAUDE_FOCUS_MODE_PROMPT_BOX
    );
    let result = osc_explain(Agent::Claude, &screen, "", "");

    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("background_agents_working")
    );
}

#[test]
fn claude_stale_background_wait_line_above_newer_output_is_idle() {
    // Every finished turn leaves its wait line in the transcript; only the
    // newest line above the prompt box may speak for the pane.
    let screen = format!(
        concat!(
            "✻ Waiting for 1 background agent to finish · 3 messages hidden (/focus to show)\n",
            "\n",
            "  Thought for 33s, ran 1 agent, ran 1 shell command\n\n",
            "● The agent reported done.\n\n",
            "✻ Cogitated for 1m 22s · done 12:56 · 1 message hidden (/focus to show)\n",
            "\n\n",
            "{}"
        ),
        CLAUDE_FOCUS_MODE_PROMPT_BOX
    );
    let result = osc_explain(Agent::Claude, &screen, "", "");

    assert_eq!(result.state, AgentState::Idle);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("live_prompt_box")
    );
    assert!(!result.visible_working);
}

// Captured from the Hermes classic CLI (38 columns) after the foreground turn
// ended with a `delegate_task(background=true)` child still running.
const HERMES_PROMPT_FOOTER: &str = concat!(
    " ☤ gpt-6.1-sol · 2m      ─ delegat...\n",
    "──────────────────────────────────────\n",
    "❯ Plan a feature, then build it step b\n",
);

#[test]
fn hermes_live_subagent_dock_is_working() {
    let screen = format!(
        concat!(
            "↩ Background task running — I'll resum\n",
            "e when it finishes. Keep chatting.\n\n",
            "╭─ ☤ Hermes ─────────────────────────╮\n",
            "spawned\n",
            "╰────────────────────────────────────╯\n",
            " Subagents · 1 live · Ctrl+T expand …\n",
            " ● terminal … · 62s · last: terminal\n",
            "{}"
        ),
        HERMES_PROMPT_FOOTER
    );
    let result = osc_explain(Agent::Hermes, &screen, "", "");

    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("background_subagents_working")
    );
    assert!(result.visible_working);
}

#[test]
fn hermes_collapsed_subagent_dock_is_working() {
    // Ctrl+R collapses the dock to one line that starts at column 0.
    let screen = concat!(
        "spawned\n",
        "╰─────────────────────────────────────────────────────────────────────────────╯\n",
        "Subagents · 1 live · Ctrl+T expand · Ctrl+R restore · last: terminal\n",
        " ☤ gpt-6.1-sol │ ~29.8K/272K │ [█░░░░░░░░░] ~11% │  ─ delegate_task で slee...\n",
        "───────────────────────────────────────────────────────────────────────────────\n",
        "❯ Turn these notes into a to-do list\n",
        "───────────────────────────────────────────────────────────────────────────────\n",
    );
    let result = osc_explain(Agent::Hermes, screen, "", "");

    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("background_subagents_working")
    );
}

#[test]
fn hermes_finished_subagent_without_dock_is_not_working() {
    let screen = format!(
        concat!(
            "  ┊ 📖 read      task-0.log  0.0s\n\n",
            "╭─ ☤ Hermes ─────────────────────────╮\n",
            "done\n",
            "╰────────────────────────────────────╯\n",
            "{}"
        ),
        HERMES_PROMPT_FOOTER
    );
    let result = osc_explain(Agent::Hermes, &screen, "", "");

    assert_ne!(result.state, AgentState::Working);
    assert!(!result.visible_working);
}

#[test]
fn claude_osc_title_braille_prefix_is_working() {
    // "⠂" is U+2802, in the braille block U+2800-U+28FF
    let result = osc_explain(Agent::Claude, "", "⠂ project", "");
    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("osc_title_working")
    );
    assert!(result.visible_working);
}

#[test]
fn claude_osc_title_half_circle_frames_are_working() {
    for frame in ['◐', '◓', '◑', '◒'] {
        let title = format!("{frame} Initial conversation with Claude");
        let result = osc_explain(Agent::Claude, "", &title, "");
        assert_eq!(result.state, AgentState::Working, "frame {frame}");
        assert_eq!(
            result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
            Some("osc_title_working"),
            "frame {frame}"
        );
        assert!(result.visible_working, "frame {frame}");
    }
}

#[test]
fn claude_osc_title_static_prefix_is_idle() {
    // "✳" is U+2733, static prefix when Claude is not working
    let result = osc_explain(Agent::Claude, "", "✳ Claude Code", "");
    assert_eq!(result.state, AgentState::Idle);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("osc_title_idle")
    );
    assert!(result.visible_idle);
}

#[test]
fn claude_osc_progress_4_3_alone_does_not_force_working() {
    // Claude leaves progress stuck at 4;3 while waiting for permission, so
    // 4;3 must not be a working signal on its own. With no other evidence it
    // falls back to idle; blocked screen rules can win when present.
    let result = osc_explain(Agent::Claude, "", "", "4;3;");
    assert_eq!(result.state, AgentState::Idle);
    assert_eq!(
        result.fallback_reason.as_deref(),
        Some(DEFAULT_KNOWN_AGENT_IDLE_FALLBACK)
    );
    assert!(!result.visible_working);
}

#[test]
fn claude_blocker_screen_outranks_stale_osc_progress() {
    // Regression: progress 4;3 persists during permission prompts. The
    // blocked form on screen must win because no rule treats 4;3 as working.
    let blocker_screen =
        "──────────\n  1. Yes\n  2. No\n\nEnter to select · ↑/↓ to navigate · Esc to cancel\n";
    let result = osc_explain(Agent::Claude, blocker_screen, "✳ Task title", "4;3;");
    assert_eq!(result.state, AgentState::Blocked);
    assert!(result.visible_blocker);
}

#[test]
fn claude_osc_progress_4_0_is_idle() {
    let result = osc_explain(Agent::Claude, "", "", "4;0;");
    assert_eq!(result.state, AgentState::Idle);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("osc_progress_idle")
    );
}

#[test]
fn claude_blocker_screen_outranks_osc_idle_title() {
    // When the OSC title shows ✳ (idle) but the screen has a bash permission
    // prompt, the blocked rule at priority 850 beats osc_title_idle at 250.
    let blocker_screen = "do you want to proceed?\n\
        bash command: rm -rf /tmp/test\n\
        ❯ 1. Yes\n   2. No\n\n\
        Esc to cancel · Tab to amend · ctrl+e to explain\n";
    let result = osc_explain(Agent::Claude, blocker_screen, "✳ Claude Code", "");
    assert_eq!(result.state, AgentState::Blocked);
    assert!(result.visible_blocker);
}

#[test]
fn claude_mcp_elicitation_is_blocked() {
    // Regression for issue #3283: an MCP elicitation dialog has Accept/Decline
    // controls and an "Esc to cancel" footer but no Enter hint, so no blocked
    // rule matched and the static OSC title reported idle.
    // Live capture uses curly quotes around the server name; the issue report
    // transcribed straight quotes. Both must classify as blocked.
    for screen in [
        "MCP server \u{201c}my-server\u{201d} requests your input\n\nGrant temporary access to the demo gateway for 15 minutes?\n\n\u{276f} Accept    Decline\n\nEsc to cancel \u{b7} \u{2191}/\u{2193} to navigate\n",
        "MCP server \"my-server\" requests your input\n\nserver-supplied message\n\n\u{276f} Accept    Decline\n\nEsc to cancel \u{b7} \u{2191}/\u{2193} to navigate\n",
    ] {
        let result = with_manifest_dirs("claude-mcp-elicitation", || {
            osc_explain(Agent::Claude, screen, "\u{2733} Claude Code", "")
        });
        assert_eq!(result.state, AgentState::Blocked, "{result:#?}");
        assert!(result.visible_blocker, "{result:#?}");
        assert_eq!(
            result.matched_rule.as_ref().map(|r| r.id.as_str()),
            Some("mcp_elicitation_prompt"),
            "{result:#?}"
        );
    }
}

#[test]
fn claude_empty_osc_empty_screen_is_idle_fallback() {
    // No OSC data, no matching screen rule → fallback idle (unchanged V3 behavior)
    let result = osc_explain(Agent::Claude, "", "", "");
    assert_eq!(result.state, AgentState::Idle);
    assert_eq!(
        result.fallback_reason.as_deref(),
        Some(DEFAULT_KNOWN_AGENT_IDLE_FALLBACK)
    );
    assert!(!result.visible_idle);
}

// --- Codex OSC rules ---

#[test]
fn codex_osc_title_braille_spinner_is_working() {
    // "⠋" is U+280B, in the braille block
    let result = osc_explain(Agent::Codex, "", "⠋ llm-proxy", "");
    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("osc_title_working")
    );
    assert!(result.visible_working);
}

#[test]
fn codex_osc_title_action_required_is_blocked() {
    let result = osc_explain(Agent::Codex, "", "[ . ] Action Required | llm-proxy", "");
    assert_eq!(result.state, AgentState::Blocked);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("osc_title_blocked")
    );
    assert!(result.visible_blocker);
}

/// Upstream v0.9.5 restored `osc_title_idle` (#4507): with no live screen
/// signal, a plain Codex title is idle evidence instead of `unknown`.
fn assert_codex_title_idle_fallback(result: &DetectionExplain) {
    assert_eq!(result.state, AgentState::Idle);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("osc_title_idle")
    );
    assert!(!result.visible_working);
    assert!(!result.visible_blocker);
}

#[test]
fn codex_plain_osc_title_falls_back_to_title_idle() {
    let result = osc_explain(Agent::Codex, "", "llm-proxy", "");
    assert_codex_title_idle_fallback(&result);
}

#[test]
fn codex_trust_directory_requires_live_chooser() {
    let screen = "> You are in C:\\Users\\user\\project\n\n\
        Do you trust the contents of this\n\
        directory? Working with untrusted\n\
        contents comes with higher risk of\n\
        prompt injection. Trusting the\n\
        directory allows project-local config,\n\
        hooks, and exec policies to load.\n\n\
        › 1. Yes, continue\n\
          2. No, quit\n\n\
        Press enter to continue\n";
    let result = osc_explain(Agent::Codex, screen, "project", "");

    assert_eq!(result.state, AgentState::Blocked);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("trust_directory")
    );
    assert!(result.visible_blocker);

    let transcript = "› > You are in C:\\Users\\user\\project\n\n\
        Do you trust the contents of this\n\
        directory? Working with untrusted contents comes with higher risk.\n";
    let result = osc_explain(Agent::Codex, transcript, "project", "");

    assert_codex_title_idle_fallback(&result);
    assert_ne!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("trust_directory")
    );
    assert!(!result.visible_blocker);

    // Inline startup keeps the shell and launcher output above the chooser.
    for startup in [
        format!("❯ cxy\nPreparing worktree (detached HEAD)\n{screen}"),
        screen.replacen("> You are in", "You are in", 1),
    ] {
        let result = osc_explain(Agent::Codex, &startup, "project", "");
        assert_eq!(result.state, AgentState::Blocked);
        assert!(result.visible_blocker);
    }
    for finished in [
        format!("{screen}\n› Ask Codex to do anything\n"),
        screen.replace("1. Yes, continue", "Explain this dialog"),
    ] {
        assert_codex_title_idle_fallback(&osc_explain(Agent::Codex, &finished, "project", ""));
    }

    // Upstream's newer dialog keeps its own top-anchored rule.
    let folder_access = "Folder access\n\n\
        Trust this folder?\n\
        Codex can read, edit, and run files here.\n\n\
        › Trust and continue\n";
    let result = osc_explain(Agent::Codex, folder_access, "project", "");
    assert_eq!(result.state, AgentState::Blocked);
    assert_eq!(
        result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
        Some("trust_folder_access")
    );
    assert!(result.visible_blocker);
}

#[test]
fn codex_startup_update_requires_complete_live_chooser() {
    let chooser = "Update available! 0.153.0 -> 9.8.7\n\
        Run bun add -g @openai/codex to update.\n\n\
        › 1. Update now\n\
          2. Skip until next version\n\n\
        Press enter to continue   \n";
    let wrapped = "✨ Update available! 0.153.0\n\n\
        Release notes: https://example\n\n\
        › 1. Update now (runs `npm\n\
             install -g\n\
             @openai/codex`)\n\
          2. Skip\n\
          3. Skip until next\n\
             version\n\n\
        Press enter to continue\n";

    for screen in [chooser, wrapped] {
        let result = osc_explain(Agent::Codex, screen, "project", "");
        assert_eq!(result.state, AgentState::Blocked);
        assert_eq!(
            result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
            Some("startup_update")
        );
        assert!(result.visible_blocker);
    }

    for screen in [
        chooser.replace("Update now", "Install"),
        format!("{wrapped}\n› Ask Codex to do anything\n"),
    ] {
        let result = osc_explain(Agent::Codex, &screen, "project", "");
        assert_codex_title_idle_fallback(&result);
        assert_ne!(
            result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
            Some("startup_update")
        );
        assert!(!result.visible_blocker);
    }
}

#[test]
fn codex_background_terminal_screen_is_not_foreground_state_evidence() {
    // Background terminal tasks can be long-lived helpers such as dev servers.
    // Their presence does not prove the foreground turn is busy; only the title decides.
    let screen = "background terminal running · /ps to view · /stop to close\n";
    let result = osc_explain(Agent::Codex, screen, "llm-proxy", "");
    assert_codex_title_idle_fallback(&result);
}

#[test]
fn codex_screen_working_fallback_handles_static_osc_title() {
    let screen = "• I’ll run it and wait for completion.\n\n\
        ◦ Working (1m 16s • esc to interrupt) · 1 background…\n\n\
        › Use /skills to list available skills\n\n\
        gpt-5.6-sol default · /work\n";
    let result = osc_explain(Agent::Codex, screen, "project", "");

    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("screen_working_fallback")
    );
    assert!(result.visible_working);
}

#[test]
fn codex_screen_working_fallback_handles_animated_composer() {
    let screen = "• Working (1m 13s • esc to interrupt)\n\n\
          ⠈                 ⢀       ⠄\n\
        › Ask Codex to do anything ⠂\n\
          ⠠       ⡀              ⠁\n\
          gpt-6-astra high · /work\n";
    let result = osc_explain(Agent::Codex, screen, "project", "");
    assert_eq!(result.state, AgentState::Working);
    assert!(result.visible_working);

    let idle = screen.replace("• Working (1m 13s • esc to interrupt)", "• Finished.");
    assert_codex_title_idle_fallback(&osc_explain(Agent::Codex, &idle, "project", ""));
}

#[test]
fn codex_screen_working_fallback_handles_activity_labels_and_queued_inputs() {
    for prefix in ["", "• ", "◦ "] {
        for label in ["Working", "Fixing bug in queue region"] {
            for queue in [
                "",
                "\n• Queued follow-up inputs\n  ↳ Follow up after this turn\n    alt + ↑ edit last queued message\n",
                "\n• Messages to be submitted after next tool call\n  (press esc to interrupt and send immediately)\n  ↳ Keep waiting until the sleep finishes.\n",
                "\n• Messages to be submitted after next tool call (press esc to interrupt and send immediately)\n  ↳ Keep waiting until the sleep finishes.\n",
                "\n• Messages to be submitted after next tool call (press esc to interrupt\n  and send immediately)\n  ↳ Keep waiting until the sleep finishes.\n",
                "\n• Messages to be submitted after next\n  tool call (press esc to interrupt and\n  send immediately)\n  ↳ Keep waiting until the sleep finishes.\n",
                "\n• Messages to be submitted at end of turn\n  ↳ Follow up after this turn\n",
                "\n• Messages to be submitted after next tool call\n  (press esc to interrupt and send immediately)\n  ↳ Keep waiting until the sleep finishes.\n\n• Queued follow-up inputs\n  ↳ After this turn reply ok.\n    alt + ↑ edit last queued message\n",
            ] {
                let screen = format!(
                    "{prefix}{label} (1m 16s • esc to interrupt) · 1 background terminal running · /ps to view · /stop to close\n\
                     {queue}\n› Ask Codex to do anything\n\n  model · /work\n"
                );
                let result = osc_explain(Agent::Codex, &screen, "project", "");

                assert_eq!(result.state, AgentState::Working, "{screen}");
                assert_eq!(
                    result.matched_rule.as_ref().map(|rule| rule.id.as_str()),
                    Some("screen_working_fallback"),
                    "{screen}"
                );
                assert!(result.visible_working);
            }
        }
    }
}

#[test]
fn codex_screen_working_fallback_uses_latest_activity_after_interruption() {
    let screen = "■ Conversation interrupted\n\n\
        › Try again\n\n\
        Working (4s • esc to interrupt)\n\n\
        › Ask Codex to do anything\n\n  model · /work\n";
    let result = osc_explain(Agent::Codex, screen, "project", "");

    assert_eq!(result.state, AgentState::Working);
    assert!(result.visible_working);
}

#[test]
fn codex_osc_working_remains_preferred_over_screen_fallback() {
    let screen = "• Working (4s • esc to interrupt)\n\n\
        › Use /skills to list available skills\n\n\
        gpt-5.6-sol default · /work\n";
    let result = osc_explain(Agent::Codex, screen, "⠸ project", "");

    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("osc_title_working")
    );
    assert!(result.visible_working);
}

#[test]
fn codex_screen_blocker_outranks_working_fallback() {
    let screen = "• Working (4s • esc to interrupt)\n\
        › 1. Yes, proceed\n\
        Press enter to confirm or esc to cancel\n";
    let result = osc_explain(Agent::Codex, screen, "project", "");

    assert_eq!(result.state, AgentState::Blocked);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("live_strong_blocker")
    );
    assert!(result.visible_blocker);
    assert!(!result.visible_working);
}

#[test]
fn codex_weak_blocker_without_current_prompt_is_blocked() {
    let result = osc_explain(
        Agent::Codex,
        "do you want to continue? [y/n]\n",
        "project",
        "",
    );

    assert_eq!(result.state, AgentState::Blocked);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("weak_blocker")
    );
}

#[test]
fn codex_current_prompt_keeps_weak_text_from_overriding_working_fallback() {
    let screen = "• Working (4s • esc to interrupt)\n\
        do you want to continue? [y/n]\n\
        › Use /skills to list available skills\n";
    let result = osc_explain(Agent::Codex, screen, "project", "");

    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("screen_working_fallback")
    );
    assert!(result.visible_working);
}

#[test]
fn codex_weak_blocker_ignores_finished_response_above_current_prompt() {
    let screen = "• The `wt rm` transcript now shows [y/N] / esc, matching the real prompt.\n\n\
        ─ Worked for 4m 59s ─\n\n\
        › Ask Codex to do anything\n";
    let result = osc_explain(Agent::Codex, screen, "project", "");

    assert_codex_title_idle_fallback(&result);
}

#[test]
fn codex_weak_blocker_ignores_wrapped_current_prompt_text() {
    let screen = "› Explain why this prompt wraps before quoting the confirmation text\n\
          [y/N] / esc and whether the docs should include it\n\n\
          gpt-5.6-sol default · /work\n";
    let result = osc_explain(Agent::Codex, screen, "project", "");

    assert_codex_title_idle_fallback(&result);
}

#[test]
fn codex_sparkle_prompt_preserves_live_states() {
    for marker in ["› ", "›⠁", "›⠂", "›⠄", "›⠈", "›⠐", "›⠠", "›⡀", "›⢀"]
    {
        let screen = format!("Do you want to proceed? [y/n]\n{marker}unsent draft\n");
        let result = osc_explain(Agent::Codex, &screen, "project | Ready", "");
        assert_codex_title_idle_fallback(&result);

        let working = format!(
            "Do you want to proceed? [y/n]\n• Working (4s • esc to interrupt)\n{marker}draft\n"
        );
        let result = osc_explain(Agent::Codex, &working, "project", "");
        assert_eq!(result.state, AgentState::Working, "{marker}");

        let approval = format!("{screen}Press enter to confirm or esc to cancel\n");
        let result = osc_explain(Agent::Codex, &approval, "project", "");
        assert_eq!(result.state, AgentState::Blocked, "{marker}");
        assert!(result.visible_blocker);

        for response_marker in ['•', '■', '✗', '✓'] {
            let response = format!("{screen}{response_marker} Do you want to proceed? [y/n]\n");
            let result = osc_explain(Agent::Codex, &response, "project", "");
            assert_eq!(
                result.state,
                AgentState::Blocked,
                "{marker} {response_marker}"
            );
        }
    }
}

#[test]
fn codex_weak_blocker_does_not_ignore_arbitrary_prompt_suffixes() {
    for line in ["›text", "›⠋draft", "›⠀draft", " ›⠁draft", "quoted ›⠁draft"] {
        let screen = format!("Do you want to proceed? [y/n]\n{line}\n");
        let result = osc_explain(Agent::Codex, &screen, "project", "");
        assert_eq!(result.state, AgentState::Blocked, "{line}");
    }
}

#[test]
fn codex_transcript_viewer_outranks_working_fallback() {
    let screen = "• Working (4s • esc to interrupt)\n\
        › transcript\n\
        ↑/↓ to scroll · pgup/pgdn to move · home/end to jump · q to quit · esc to edit prev\n";
    let result = osc_explain(Agent::Codex, screen, "project", "");

    assert_eq!(result.state, AgentState::Unknown);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("transcript_viewer")
    );
    assert!(result.skip_state_update);
    assert!(!result.visible_working);
}

#[test]
fn codex_screen_working_fallback_ignores_stale_and_prompt_text() {
    let screens = [
        "• Working (4s • esc to interrupt)\n\
         • Finished.\n\
         › Ask Codex to do anything\n\
         gpt-6-astra high · /work\n",
        "◦ Working (1m 16s • esc to interrupt)\n\
         ■ Conversation interrupted\n\
         › Use /skills to list available skills\n\
         gpt-5.6-sol default · /work\n",
        "› Explain the text ◦ Working (1m 16s • esc to interrupt)\n\
         gpt-5.6-sol default · /work\n",
        "  ◦ Working (1m 16s • esc to interrupt)\n\
         › Use /skills to list available skills\n\
         gpt-5.6-sol default · /work\n",
        "Working (1m 16s • esc to interrupt)\n\
         • Finished the task\n\
         › Ask Codex to do anything\n",
        "Working (1m 16s • esc to interrupt)\n\
         ■ Conversation interrupted\n\
         › Ask Codex to do anything\n",
        "Working (1m 16s • esc to interrupt)\n\
         ─ Worked for 1m 16s ─\n\
         › Ask Codex to do anything\n",
        "Working (1m 16s • esc to interrupt)\n•\nMessages to be submitted after next tool call\n› Ask Codex to do anything\n",
        "› Explain this status:\n  Working (1m 16s • esc to interrupt)\n",
        "• Example (press esc to interrupt)\n\
         › Ask Codex to do anything\n",
    ];

    for screen in screens {
        let result = osc_explain(Agent::Codex, screen, "project", "");
        assert_codex_title_idle_fallback(&result);
    }
}

#[test]
fn codex_screen_working_fallback_ignores_interrupted_short_terminal() {
    let screen = "◦ Working (1m 16s • esc to interrupt)\n\
        ■ Conversation interrupted\n\
        ›\n";
    let result = osc_explain(Agent::Codex, screen, "project", "");

    assert_codex_title_idle_fallback(&result);
}

#[test]
fn codex_osc_working_beats_weak_blocker_screen() {
    // A stale [y/n] on screen triggers weak_blocker at priority 600, but an
    // active braille spinner in the OSC title is priority 1050 — OSC wins.
    let screen = "do you want to continue? [y/n]\n";
    let result = osc_explain(Agent::Codex, screen, "⠋ llm-proxy", "");
    assert_eq!(result.state, AgentState::Working);
    assert_eq!(
        result.matched_rule.as_ref().map(|r| r.id.as_str()),
        Some("osc_title_working")
    );
}
