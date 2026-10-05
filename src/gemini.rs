use chrono::Local;
use serde_json::{json, Value};
use std::{error::Error, fmt};

#[derive(Debug)]
pub(crate) enum GeminiError {
    Overloaded,
    /// HTTP 429, with the retry delay (seconds) the API asked for, if it gave one.
    RateLimited(Option<u64>),
    Other(Box<dyn std::error::Error>),
}

impl fmt::Display for GeminiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GeminiError::Overloaded => write!(f, "Gemini model overloaded"),
            GeminiError::RateLimited(_) => write!(f, "Gemini model rate limited"),
            GeminiError::Other(e) => write!(f, "{e}"),
        }
    }
}

impl Error for GeminiError {}

impl GeminiError {
    fn other(e: impl Into<Box<dyn Error>>) -> Self {
        Self::Other(e.into())
    }
}

pub(crate) fn call_gemini(
    api_key: &str,
    model: &str,
    system_instruction: Option<&str>,
    prompt: &str,
) -> Result<String, GeminiError> {
    let url =
        format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent");

    let body = build_request_body(prompt, system_instruction);

    let http_response = ureq::post(&url)
        .set("x-goog-api-key", api_key)
        .set("Content-Type", "application/json")
        .send_json(body)
        .map_err(classify_ureq_error)?;

    let response: Value = http_response.into_json().map_err(GeminiError::other)?;
    let text = parse_gemini_response(&response).map_err(GeminiError::other)?;

    Ok(format_response(text, model))
}

fn build_request_body(prompt: &str, system_instruction: Option<&str>) -> Value {
    let mut body = json!({
        "contents": [{ "parts": [{ "text": prompt }] }]
    });
    if let Some(instruction) = system_instruction {
        body["systemInstruction"] = json!({ "parts": [{ "text": instruction }] });
    }
    body
}

fn parse_gemini_response(response: &Value) -> Result<&str, &'static str> {
    response["candidates"][0]["content"]["parts"][0]["text"]
        .as_str()
        .ok_or("unexpected response shape")
}

fn format_response(text: &str, model: &str) -> String {
    let date_now = Local::now().format("%Y-%m-%d");
    format!("{text}\n\n## Connections\n\n- Model: [[{model}]]\n- Date: [[{date_now}]]\n")
}

fn classify_ureq_error(e: ureq::Error) -> GeminiError {
    let ureq::Error::Status(code, resp) = e else {
        return GeminiError::other(e);
    };
    if code == 503 {
        return GeminiError::Overloaded;
    }
    let body = resp.into_string().unwrap_or_default();
    if code == 429 {
        return GeminiError::RateLimited(parse_retry_delay_secs(&body));
    }
    let message = extract_api_error_message(&body);
    GeminiError::other(format!("HTTP {code}: {message}"))
}

/// Reads the retry delay from a 429 body: the structured `RetryInfo.retryDelay`
/// (e.g. "44.5s") first, then the "Please retry in 12h29m3.5s" text in the message.
fn parse_retry_delay_secs(body: &str) -> Option<u64> {
    let value: Value = serde_json::from_str(body).ok()?;
    let structured = value["error"]["details"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|d| d["retryDelay"].as_str())
        .and_then(parse_duration_secs);
    structured.or_else(|| {
        let message = value["error"]["message"].as_str()?;
        let (_, rest) = message.split_once("retry in ")?;
        parse_duration_secs(rest.split_whitespace().next()?)
    })
}

/// Parses durations like "44s", "1.5s", "12h29m3.5s" into whole seconds (rounded up).
fn parse_duration_secs(text: &str) -> Option<u64> {
    let text = text.trim_end_matches(['.', ',']);
    let mut total = 0.0_f64;
    let mut number = String::new();
    let mut parsed_any = false;
    for c in text.chars() {
        if c.is_ascii_digit() || c == '.' {
            number.push(c);
            continue;
        }
        let unit = match c {
            'h' => 3600.0,
            'm' => 60.0,
            's' => 1.0,
            _ => return None,
        };
        total += number.parse::<f64>().ok()? * unit;
        number.clear();
        parsed_any = true;
    }
    (parsed_any && number.is_empty()).then(|| total.ceil() as u64)
}

fn extract_api_error_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| body.to_string())
}

#[cfg(test)]
mod tests;
