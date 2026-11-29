mod cooldown;
mod gemini;

use chrono::Local;
use clap::{error::ErrorKind, Parser};
use cooldown::{unix_now, Cooldown};
use gemini::{call_gemini, GeminiError};
use serde_json::{json, Value};
use std::{
    error::Error,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(about = "Gemini hook for Claude Code")]
struct Cli {
    #[arg(long)]
    system_instruction_file: Option<String>,

    /// Gemini API key
    #[arg(long, env = "GEMINI_API_KEY")]
    gemini_api_key: Option<String>,

    /// Gemini model to use
    #[arg(long, default_value = "gemini-3.5-flash-lite")]
    model: String,

    /// Fallback Gemini model to use when primary is overloaded
    #[arg(long, default_value = "gemini-3.8-flash")]
    fallback_model: String,

    /// File that stores until when the primary model is skipped after a 429
    #[arg(long, default_value_os_t = std::env::temp_dir().join("gemini_hook_cooldown"))]
    cooldown_file: PathBuf,

    /// Directory to save log files (optional; skipped if path does not exist)
    #[arg(long)]
    log_dir: Option<String>,

    /// Only save the log: print no `systemMessage`, so Claude Code shows nothing.
    /// Errors are still shown, because they are then the only sign that the hook broke.
    #[arg(long, requires = "log_dir")]
    log_only: bool,
}

/// A hook failure must never block the user's prompt. Claude Code treats exit
/// code 2 as "block" (clap's usage-error code), so every error is reported as a
/// non-blocking `systemMessage` and the process always exits 0.
fn main() {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) => {
            e.exit()
        }
        Err(e) => return report_error(&usage_error_summary(&e)),
    };
    if let Err(e) = run(&cli) {
        report_error(&e.to_string());
    }
}

/// clap renders a usage error as "error: ..." followed by usage and hint lines;
/// keep only the first non-blank line, without the "error: " prefix.
fn usage_error_summary(e: &clap::Error) -> String {
    let rendered = e.to_string();
    let line = rendered
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or(&rendered);
    line.trim_start_matches("error: ").to_string()
}

fn report_error(message: &str) {
    eprintln!("gemini_hook: {message}");
    let notice = format!("gemini_hook failed, prompt sent without proofreading: {message}");
    println!("{}", json!({ "systemMessage": notice }));
}

fn run(cli: &Cli) -> Result<(), Box<dyn Error>> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;

    let hook: Value =
        serde_json::from_str(&input).map_err(|e| format!("invalid hook JSON on stdin: {e}"))?;

    let prompt = hook["prompt"]
        .as_str()
        .ok_or("missing or non-string prompt field")?;

    let effective_prompt = match classify_prompt(prompt) {
        PromptAction::Skip => return Ok(()),
        PromptAction::Process(p) => p,
    };

    let log_dir = cli.log_dir.as_deref();
    let session_id = hook["session_id"].as_str();
    // With nothing printed, an unsaved result would be lost without a trace: fail before calling Gemini.
    if cli.log_only && !can_save_log(log_dir, session_id) {
        return Err(
            "--log-only, but the log cannot be saved (log dir missing or no session_id)".into(),
        );
    }

    let api_key = cli
        .gemini_api_key
        .as_deref()
        .filter(|k| !k.is_empty())
        .ok_or("GEMINI_API_KEY is not set (env var or --gemini-api-key)")?;

    let system_instruction = cli
        .system_instruction_file
        .as_deref()
        .map(|path| {
            fs::read_to_string(path)
                .map_err(|e| format!("cannot read system instruction file {path}: {e}"))
        })
        .transpose()?;

    let cooldown = Cooldown {
        path: cli.cooldown_file.clone(),
    };
    let message = call_gemini_with_cooldown(&cli.model, &cli.fallback_model, &cooldown, |model| {
        call_gemini(
            api_key,
            model,
            system_instruction.as_deref(),
            effective_prompt,
        )
    })?;
    if let (Some(log_dir), Some(session_id)) = (log_dir, session_id) {
        save_log(log_dir, session_id, &message)?;
    }
    if !cli.log_only {
        println!("{}", json!({ "systemMessage": message }));
    }
    Ok(())
}

enum PromptAction<'a> {
    Process(&'a str),
    Skip,
}

fn classify_prompt(prompt: &str) -> PromptAction<'_> {
    let prompt = prompt.trim();
    if !prompt.starts_with('/') {
        return if prompt.contains(char::is_whitespace) {
            PromptAction::Process(prompt)
        } else {
            PromptAction::Skip
        };
    }
    // Find the first whitespace after the command token
    let Some(pos) = prompt.find(char::is_whitespace) else {
        return PromptAction::Skip;
    };
    let rest = prompt[pos..].trim_start();
    if rest.is_empty() {
        PromptAction::Skip
    } else {
        PromptAction::Process(rest)
    }
}

/// The same conditions under which `run` calls `save_log` and `save_log` writes a file.
fn can_save_log(log_dir: Option<&str>, session_id: Option<&str>) -> bool {
    session_id.is_some() && log_dir.is_some_and(|dir| Path::new(dir).exists())
}

fn save_log(log_dir: &str, session_id: &str, message: &str) -> Result<(), Box<dyn Error>> {
    let path = Path::new(log_dir);
    if !path.exists() {
        return Ok(());
    }
    let timestamp = Local::now().format("%Y-%m-%d_%H-%M-%S");
    let file = path.join(format!("{timestamp}_{session_id}.md"));
    fs::write(&file, message)
        .map_err(|e| format!("failed to write log to {}: {e}", file.display()))?;
    Ok(())
}

/// Goes straight to the fallback while the cooldown is active; otherwise tries the
/// primary first and starts the cooldown if it is rate limited with a known retry delay.
fn call_gemini_with_cooldown(
    model: &str,
    fallback_model: &str,
    cooldown: &Cooldown,
    call: impl Fn(&str) -> Result<String, GeminiError>,
) -> Result<String, GeminiError> {
    if cooldown.is_active(unix_now()) {
        return call(fallback_model);
    }
    call_gemini_with_retry(model, fallback_model, |m| {
        let result = call(m);
        // Only the primary's 429 starts the cooldown; a rate-limited fallback must not.
        match result {
            Err(GeminiError::RateLimited(Some(secs))) if m == model => {
                cooldown.start(unix_now(), secs)
            }
            _ => {}
        }
        result
    })
}

fn call_gemini_with_retry(
    model: &str,
    fallback_model: &str,
    call: impl Fn(&str) -> Result<String, GeminiError>,
) -> Result<String, GeminiError> {
    match call(model) {
        Err(GeminiError::Overloaded | GeminiError::RateLimited(_)) => call(fallback_model),
        result => result,
    }
}

#[cfg(test)]
mod tests;
