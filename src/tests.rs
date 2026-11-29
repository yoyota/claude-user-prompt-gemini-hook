use super::*;

// --- log-only mode ---

#[test]
fn log_only_requires_log_dir() {
    assert!(Cli::try_parse_from(["gemini_hook", "--log-only"]).is_err());
    let cli = Cli::try_parse_from(["gemini_hook", "--log-only", "--log-dir", "/tmp"]).unwrap();
    assert!(cli.log_only);
}

#[test]
fn can_save_log_needs_an_existing_dir_and_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str();
    assert!(can_save_log(path, Some("s")));
    assert!(!can_save_log(path, None));
    assert!(!can_save_log(
        Some("/tmp/nonexistent_dir_xyz_123456"),
        Some("s")
    ));
    assert!(!can_save_log(None, Some("s")));
}

// --- save_log ---

#[test]
fn save_log_nonexistent_dir_is_noop() {
    save_log("/tmp/nonexistent_dir_xyz_123456", "sess1", "hello").unwrap();
}

#[test]
fn save_log_creates_file_in_existing_dir() {
    let dir = tempfile::tempdir().unwrap();
    save_log(dir.path().to_str().unwrap(), "sess1", "hello").unwrap();
    let entries: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(entries.len(), 1);
}

#[test]
fn save_log_filename_ends_with_session_id() {
    let dir = tempfile::tempdir().unwrap();
    save_log(dir.path().to_str().unwrap(), "mysession", "hello").unwrap();
    let entry = std::fs::read_dir(dir.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let filename = entry.file_name().into_string().unwrap();
    assert!(
        filename.ends_with("_mysession.md"),
        "Value mismatch! Current filename is: {}",
        filename
    );
}

#[test]
fn save_log_file_content_matches_message() {
    let dir = tempfile::tempdir().unwrap();
    save_log(dir.path().to_str().unwrap(), "sess1", "my log content").unwrap();
    let entry = std::fs::read_dir(dir.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let content = std::fs::read_to_string(entry.path()).unwrap();
    assert_eq!(content, "my log content");
}

// --- classify_prompt ---

#[test]
fn classify_normal_prose_returns_process_with_full_string() {
    let prompt = "fix the bug in main.rs";
    assert!(matches!(
        classify_prompt(prompt),
        PromptAction::Process(p) if p == prompt
    ));
}

#[test]
fn classify_slash_command_single_word_params_returns_process() {
    assert!(matches!(
        classify_prompt("/feature auth"),
        PromptAction::Process("auth")
    ));
}

#[test]
fn classify_slash_command_multi_word_params_returns_process() {
    assert!(matches!(
        classify_prompt("/feature implement auth"),
        PromptAction::Process("implement auth")
    ));
}

#[test]
fn classify_slash_command_multiple_internal_spaces_preserves_internal_spaces() {
    // Happy path: /cmd  foo  bar -> Process with leading whitespace stripped,
    // internal spaces preserved
    let result = classify_prompt("/cmd  foo  bar");
    assert!(matches!(result, PromptAction::Process(p) if p == "foo  bar"));
}

#[test]
fn classify_bare_slash_command_no_space_returns_skip() {
    assert!(matches!(classify_prompt("/help"), PromptAction::Skip));
}

#[test]
fn classify_slash_command_only_whitespace_after_returns_skip() {
    // Edge case: /help   (followed only by whitespace) -> Skip
    assert!(matches!(classify_prompt("/help   "), PromptAction::Skip));
}

#[test]
fn classify_empty_string_returns_skip() {
    assert!(matches!(classify_prompt(""), PromptAction::Skip));
}

#[test]
fn classify_slash_command_long_param_returns_only_param_portion() {
    // Edge case: long param string -> Process returns only the param portion, not the command word
    let result =
        classify_prompt("/refactor please rewrite this entire module to be idiomatic Rust");
    assert!(matches!(
        result,
        PromptAction::Process(p)
            if p == "please rewrite this entire module to be idiomatic Rust"
    ));
}

#[test]
fn classify_bare_slash_returns_skip() {
    // Edge case: prompt is exactly "/" -> Skip
    assert!(matches!(classify_prompt("/"), PromptAction::Skip));
}

#[test]
fn classify_single_mixed_case_word_returns_skip() {
    assert!(matches!(classify_prompt("yes"), PromptAction::Skip));
}

#[test]
fn classify_single_word_with_surrounding_spaces_returns_skip() {
    assert!(matches!(classify_prompt("  ok  "), PromptAction::Skip));
}

#[test]
fn classify_multi_word_non_slash_returns_process_regression() {
    let prompt = "looks good to me";
    assert!(matches!(classify_prompt(prompt), PromptAction::Process(p) if p == prompt));
}

mod call_gemini_with_retry_tests {
    use super::*;

    #[test]
    fn primary_model_called_first_on_success() {
        use std::cell::Cell;
        use std::rc::Rc;

        let call_count = Rc::new(Cell::new(0u32));
        let call_count_clone = Rc::clone(&call_count);

        let result = call_gemini_with_retry("primary-model", "fallback-model", |model| {
            call_count_clone.set(call_count_clone.get() + 1);
            assert_eq!(
                model, "primary-model",
                "fallback must not be called on success"
            );
            Ok("primary response".to_string())
        });

        assert_eq!(result.unwrap(), "primary response");
        assert_eq!(call_count.get(), 1, "caller must be invoked exactly once");
    }

    #[test]
    fn fallback_model_called_when_primary_returns_overloaded() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let models_called: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec![]));
        let models_clone = Rc::clone(&models_called);

        let result = call_gemini_with_retry("primary-model", "fallback-model", |model| {
            models_clone.borrow_mut().push(model.to_string());
            if model == "primary-model" {
                Err(GeminiError::Overloaded)
            } else {
                Ok(format!("fallback response from {model}"))
            }
        });

        assert_eq!(result.unwrap(), "fallback response from fallback-model");
        let calls = models_called.borrow();
        assert_eq!(calls.as_slice(), ["primary-model", "fallback-model"]);
    }

    #[test]
    fn non_503_error_from_primary_fails_immediately_without_calling_fallback() {
        use std::cell::Cell;
        use std::rc::Rc;

        let fallback_call_count = Rc::new(Cell::new(0u32));
        let fallback_clone = Rc::clone(&fallback_call_count);

        let result = call_gemini_with_retry("primary-model", "fallback-model", |model| {
            if model == "primary-model" {
                Err(GeminiError::Other("HTTP 400: bad request".into()))
            } else {
                fallback_clone.set(fallback_clone.get() + 1);
                Ok("should not reach here".to_string())
            }
        });

        assert!(result.is_err());
        assert_eq!(
            fallback_call_count.get(),
            0,
            "fallback must not be called on non-503 errors"
        );
    }

    #[test]
    fn error_propagated_when_fallback_also_fails() {
        let result = call_gemini_with_retry("primary", "fallback", |model| {
            if model == "primary" {
                Err(GeminiError::Overloaded)
            } else {
                Err(GeminiError::Other("fallback also failed".into()))
            }
        });

        assert!(result.is_err());
    }

    #[test]
    fn default_models_in_cli() {
        // --model defaults to "gemini-3.5-flash-lite" and --fallback-model to "gemini-3.8-flash".
        // Cli::try_parse_from is used to avoid process::exit on parse failure.
        let cli = Cli::try_parse_from(["gemini_hook", "--gemini-api-key", "test-key"])
            .expect("parse must succeed with only required args");

        assert_eq!(cli.model, "gemini-3.5-flash-lite");
        assert_eq!(cli.fallback_model, "gemini-3.8-flash");
    }
}

mod cooldown_tests {
    use super::*;
    use std::cell::RefCell;

    fn recorded_calls(
        cooldown: &Cooldown,
        primary_error: Option<fn() -> GeminiError>,
    ) -> Vec<String> {
        let calls = RefCell::new(vec![]);
        let _ = call_gemini_with_cooldown("primary", "fallback", cooldown, |model| {
            calls.borrow_mut().push(model.to_string());
            match primary_error {
                Some(make_error) if model == "primary" => Err(make_error()),
                _ => Ok("ok".to_string()),
            }
        });
        calls.into_inner()
    }

    fn cooldown_in(dir: &tempfile::TempDir) -> Cooldown {
        Cooldown {
            path: dir.path().join("cooldown"),
        }
    }

    #[test]
    fn rate_limited_primary_starts_cooldown_and_next_call_skips_primary() {
        let dir = tempfile::tempdir().unwrap();
        let cooldown = cooldown_in(&dir);

        let calls = recorded_calls(&cooldown, Some(|| GeminiError::RateLimited(Some(3600))));
        assert_eq!(calls, ["primary", "fallback"]);
        assert_eq!(recorded_calls(&cooldown, None), ["fallback"]);
    }

    #[test]
    fn rate_limited_without_delay_does_not_start_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let cooldown = cooldown_in(&dir);

        recorded_calls(&cooldown, Some(|| GeminiError::RateLimited(None)));
        assert_eq!(recorded_calls(&cooldown, None), ["primary"]);
    }

    #[test]
    fn overloaded_primary_does_not_start_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let cooldown = cooldown_in(&dir);

        let calls = recorded_calls(&cooldown, Some(|| GeminiError::Overloaded));
        assert_eq!(calls, ["primary", "fallback"]);
        assert_eq!(recorded_calls(&cooldown, None), ["primary"]);
    }

    #[test]
    fn successful_primary_does_not_start_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let cooldown = cooldown_in(&dir);

        assert_eq!(recorded_calls(&cooldown, None), ["primary"]);
        assert_eq!(recorded_calls(&cooldown, None), ["primary"]);
    }

    #[test]
    fn rate_limited_primary_uses_api_delay_for_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let cooldown = cooldown_in(&dir);

        let result = call_gemini_with_cooldown("primary", "fallback", &cooldown, |m| {
            if m == "primary" {
                Err(GeminiError::RateLimited(Some(3600)))
            } else {
                Ok("fallback ok".to_string())
            }
        });
        assert_eq!(result.unwrap(), "fallback ok");
        let now = unix_now();
        assert!(cooldown.is_active(now + 3000));
        assert!(!cooldown.is_active(now + 3700));
    }

    #[test]
    fn rate_limited_fallback_does_not_start_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let cooldown = cooldown_in(&dir);

        let _ = call_gemini_with_cooldown("primary", "fallback", &cooldown, |m| match m {
            "primary" => Err(GeminiError::Overloaded),
            _ => Err(GeminiError::RateLimited(Some(3600))),
        });
        assert!(!cooldown.is_active(unix_now()));
    }
}
