use super::*;
use serde_json::json;

// --- build_request_body ---

#[test]
fn body_prompt_only_has_no_system_instruction() {
    let body = build_request_body("hello", None);
    assert!(body.get("systemInstruction").is_none());
}

#[test]
fn body_with_system_instruction_includes_it() {
    let body = build_request_body("hello", Some("be helpful"));
    assert_eq!(
        body["systemInstruction"]["parts"][0]["text"],
        json!("be helpful")
    );
}

#[test]
fn body_prompt_text_is_set() {
    let body = build_request_body("my prompt", None);
    assert_eq!(body["contents"][0]["parts"][0]["text"], json!("my prompt"));
}

// --- parse_gemini_response ---

#[test]
fn parse_valid_response_returns_text() {
    let resp = json!({"candidates": [{"content": {"parts": [{"text": "hello"}]}}]});
    assert_eq!(parse_gemini_response(&resp), Ok("hello"));
}

#[test]
fn parse_missing_candidates_key_returns_err() {
    let resp = json!({});
    assert!(parse_gemini_response(&resp).is_err());
}

#[test]
fn parse_empty_candidates_array_returns_err() {
    let resp = json!({"candidates": []});
    assert!(parse_gemini_response(&resp).is_err());
}

#[test]
fn parse_text_is_number_returns_err() {
    let resp = json!({"candidates": [{"content": {"parts": [{"text": 42}]}}]});
    assert!(parse_gemini_response(&resp).is_err());
}

#[test]
fn parse_missing_parts_key_returns_err() {
    let resp = json!({"candidates": [{"content": {}}]});
    assert!(parse_gemini_response(&resp).is_err());
}

// --- extract_api_error_message ---

#[test]
fn extract_nested_error_message() {
    let body = r#"{"error": {"message": "API key invalid"}}"#;
    assert_eq!(extract_api_error_message(body), "API key invalid");
}

#[test]
fn extract_falls_back_to_body_when_no_message_field() {
    let body = r#"{"status": "error"}"#;
    assert_eq!(extract_api_error_message(body), body);
}

#[test]
fn extract_non_json_body_returned_verbatim() {
    let body = "internal server error";
    assert_eq!(extract_api_error_message(body), body);
}

// --- GeminiError ---

mod gemini_error {
    use super::*;

    #[test]
    fn overloaded_variant_exists_and_matches() {
        // GeminiError::Overloaded must exist and be matchable
        let err = GeminiError::Overloaded;
        assert!(matches!(err, GeminiError::Overloaded));
    }

    #[test]
    fn other_variant_exists_and_wraps_error() {
        // GeminiError::Other must exist, accept a Box<dyn Error>, and be matchable
        let inner: Box<dyn std::error::Error> = "some error".into();
        let err = GeminiError::Other(inner);
        assert!(matches!(err, GeminiError::Other(_)));
    }

    #[test]
    fn overloaded_does_not_match_other() {
        let err = GeminiError::Overloaded;
        assert!(!matches!(err, GeminiError::Other(_)));
    }

    #[test]
    fn other_does_not_match_overloaded() {
        let inner: Box<dyn std::error::Error> = "boom".into();
        let err = GeminiError::Other(inner);
        assert!(!matches!(err, GeminiError::Overloaded));
    }
}

// --- format_response ---

#[test]
fn format_response_contains_prompt_text_and_model() {
    let result = format_response("Here is the fix.", "gemini-flash");
    assert!(result.contains("Here is the fix."));
    assert!(result.contains("gemini-flash"));
}

#[test]
fn format_response_sections_appear_in_order() {
    let result = format_response("my answer", "my-model");
    let answer_pos = result.find("my answer").unwrap();
    let model_pos = result.find("my-model").unwrap();
    assert!(answer_pos < model_pos);
}

mod retry_delay_tests {
    use super::*;

    #[test]
    fn parses_structured_retry_delay() {
        let body = r#"{"error":{"code":429,"message":"quota","details":[{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"44.2s"}]}}"#;
        assert_eq!(parse_retry_delay_secs(body), Some(45));
    }

    #[test]
    fn falls_back_to_message_text() {
        let body =
            r#"{"error":{"code":429,"message":"You exceeded.\nPlease retry in 12h29m3.5s."}}"#;
        assert_eq!(parse_retry_delay_secs(body), Some(12 * 3600 + 29 * 60 + 4));
    }

    #[test]
    fn no_delay_gives_none() {
        assert_eq!(
            parse_retry_delay_secs(r#"{"error":{"message":"nope"}}"#),
            None
        );
        assert_eq!(parse_retry_delay_secs("not json"), None);
    }
}
