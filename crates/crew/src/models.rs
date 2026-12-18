use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use crate::config::{AgentCli, Effort};
use crate::paths;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ModelList {
    pub models: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    pub installed: bool,
    /// The efforts this AI's CLI takes, under its own names, weakest first.
    /// Empty for one that takes none.
    pub efforts: Vec<String>,
    /// Models that take fewer or other efforts than `efforts`.
    #[serde(rename = "modelEfforts", skip_serializing_if = "BTreeMap::is_empty")]
    pub model_efforts: BTreeMap<String, Vec<String>>,
}

const CLAUDE_MODELS: &[&str] = &["sonnet", "opus", "haiku", "fable"];

pub fn list_models(cli: AgentCli) -> anyhow::Result<ModelList> {
    // A missing CLI is an answer the picker shows, not an error. Its models
    // still list where that needs no binary: a bot can run one off the PATH.
    let installed = paths::resolve_program(&cli.default_cmd()[0]).is_file();
    let mut list = match cli {
        AgentCli::Grok if !installed => ModelList::default(),
        AgentCli::Grok => list_grok_models()?,
        AgentCli::Claude => claude_models(),
        AgentCli::Codex => list_codex_models(),
        AgentCli::Agy if !installed => ModelList::default(),
        AgentCli::Agy => list_agy_models(),
        // A missing binary is the answer. These CLIs have no model list we
        // can read without guessing a command.
        AgentCli::Gemini | AgentCli::Copilot | AgentCli::Opencode => ModelList::default(),
    };
    list.installed = installed;
    if list.efforts.is_empty() {
        list.efforts = Effort::of(cli).iter().map(|e| e.as_str().to_string()).collect();
    }
    Ok(list)
}

fn claude_models() -> ModelList {
    ModelList {
        models: CLAUDE_MODELS.iter().map(|s| (*s).to_string()).collect(),
        ..ModelList::default()
    }
}

fn list_grok_models() -> anyhow::Result<ModelList> {
    let text = capture("grok", &["models"])?;
    let list = parse_grok_models(&text);
    if list.models.is_empty() && list.default.is_none() {
        anyhow::bail!("grok models returned no model ids");
    }
    Ok(list)
}

fn list_codex_models() -> ModelList {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()));
    let codex = home.join(".codex");
    let json = fs::read_to_string(codex.join("models_cache.json")).unwrap_or_default();
    let toml = fs::read_to_string(codex.join("config.toml")).ok();
    parse_codex_models(&json, toml.as_deref())
}

fn capture(program: &str, args: &[&str]) -> anyhow::Result<String> {
    let path = paths::resolve_program(program);
    let output = Command::new(&path)
        .args(args)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| anyhow::anyhow!("{}: {err}", path.display()))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.stderr.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    if !output.status.success() && text.trim().is_empty() {
        anyhow::bail!(
            "{} {} failed with {}",
            path.display(),
            args.join(" "),
            output.status
        );
    }
    Ok(text)
}

pub fn parse_grok_models(text: &str) -> ModelList {
    let mut default = None;
    let mut models = Vec::new();
    let mut in_list = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = stripped_prefix_ci(trimmed, "Default model:") {
            let id = rest.trim();
            if !id.is_empty() {
                default = Some(id.to_string());
            }
            continue;
        }
        if eq_ignore_ascii(trimmed, "Available models:") {
            in_list = true;
            continue;
        }
        if !in_list {
            continue;
        }
        let rest = trimmed
            .strip_prefix('*')
            .or_else(|| trimmed.strip_prefix('-'))
            .map(str::trim)
            .unwrap_or("");
        if rest.is_empty() {
            continue;
        }
        if let Some(id) = rest.split_whitespace().next() {
            push_unique(&mut models, id);
        }
    }
    if let Some(id) = default.as_deref() {
        if !models.iter().any(|m| m == id) {
            models.insert(0, id.to_string());
        }
    }
    ModelList {
        models,
        default,
        ..ModelList::default()
    }
}

/// `agy models` prints `id<tab>label` after a status line. A failed fetch
/// is an empty list, not an error: the bot can still run on the CLI default.
fn list_agy_models() -> ModelList {
    let text = match capture("agy", &["models"]) {
        Ok(text) => text,
        Err(_) => return ModelList::default(),
    };
    parse_agy_models(&text)
}

pub fn parse_agy_models(text: &str) -> ModelList {
    let mut models = Vec::new();
    for line in text.lines() {
        let id = line.split_whitespace().next().unwrap_or("");
        let id_ok = id.chars().all(|c| {
            c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_'
        }) && (id.contains('-') || id.contains('.'));
        if id_ok {
            push_unique(&mut models, id);
        }
    }
    ModelList {
        models,
        ..ModelList::default()
    }
}

pub fn parse_codex_models(json: &str, config_toml: Option<&str>) -> ModelList {
    let default = config_toml.and_then(parse_codex_default_model);
    if json.trim().is_empty() {
        return ModelList {
            default,
            ..ModelList::default()
        };
    }
    let cache: CodexCache = match serde_json::from_str(json) {
        Ok(cache) => cache,
        Err(_) => {
            return ModelList {
                default,
                ..ModelList::default()
            };
        }
    };
    let mut models = Vec::new();
    let mut model_efforts = BTreeMap::new();
    for item in cache.models {
        if item.slug.trim().is_empty() {
            continue;
        }
        if item.visibility.as_deref() == Some("hide") {
            continue;
        }
        push_unique(&mut models, item.slug.trim());
        let levels = known_efforts(item.supported_reasoning_levels.iter().map(|l| l.effort.as_str()));
        if !levels.is_empty() {
            model_efforts.insert(item.slug.trim().to_string(), levels);
        }
    }
    // What any model takes; a model that takes fewer is narrowed by `model_efforts`.
    let efforts = known_efforts(model_efforts.values().flatten().map(String::as_str));
    if let Some(id) = default.as_deref() {
        if !models.iter().any(|m| m == id) {
            models.insert(0, id.to_string());
        }
    }
    ModelList {
        models,
        default,
        efforts,
        model_efforts,
        ..ModelList::default()
    }
}

/// The efforts among `names` that Crew knows, once each, weakest first.
fn known_efforts<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let found: Vec<Effort> = names.filter_map(Effort::parse).collect();
    Effort::ALL.into_iter().filter(|e| found.contains(e)).map(|e| e.as_str().to_string()).collect()
}

fn parse_codex_default_model(toml: &str) -> Option<String> {
    for line in toml.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            break;
        }
        let Some(rest) = line.strip_prefix("model") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let value = rest.trim().trim_matches('"').trim_matches('\'').trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

fn push_unique(models: &mut Vec<String>, id: &str) {
    if id.is_empty() {
        return;
    }
    if !models.iter().any(|m| m == id) {
        models.push(id.to_string());
    }
}

fn stripped_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() < prefix.len() {
        return None;
    }
    if s.get(..prefix.len())
        .is_some_and(|head| eq_ignore_ascii(head, prefix))
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn eq_ignore_ascii(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

#[derive(Deserialize)]
struct CodexCache {
    #[serde(default)]
    models: Vec<CodexModel>,
}

#[derive(Deserialize)]
struct CodexModel {
    slug: String,
    #[serde(default)]
    visibility: Option<String>,
    #[serde(default)]
    supported_reasoning_levels: Vec<CodexLevel>,
}

#[derive(Deserialize)]
struct CodexLevel {
    #[serde(default)]
    effort: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grok_models_parses_default_and_list() {
        let text = "\
You are logged in with grok.com.

Default model: grok-4.6

Available models:
  * grok-4.6 (default)
  - grok-4.5
";
        let list = parse_grok_models(text);
        assert_eq!(list.default.as_deref(), Some("grok-4.6"));
        assert_eq!(list.models, vec!["grok-4.6", "grok-4.5"]);
    }

    #[test]
    fn agy_models_skip_the_status_line() {
        let text = "\
Fetching available models...
gemini-3.8-flash-high\tGemini 3.8 Flash (High)
claude-sonnet-4-6\tClaude Sonnet 4.6 (Thinking)
";
        let list = parse_agy_models(text);
        assert_eq!(
            list.models,
            vec!["gemini-3.8-flash-high", "claude-sonnet-4-6"]
        );
        assert!(list.default.is_none());
    }

    #[test]
    fn grok_models_inserts_default_when_list_omits_it() {
        let text = "\
Default model: grok-4.6

Available models:
  - grok-4.5
";
        let list = parse_grok_models(text);
        assert_eq!(list.models, vec!["grok-4.6", "grok-4.5"]);
    }

    #[test]
    fn grok_models_ignores_noise_before_list() {
        let list = parse_grok_models("hello\n- not-a-model\n");
        assert!(list.models.is_empty());
        assert!(list.default.is_none());
    }

    #[test]
    fn grok_models_lists_from_installed_cli() {
        if !crate::paths::resolve_program("grok").is_file() {
            return;
        }
        let list = list_grok_models().expect("grok models");
        assert!(
            !list.models.is_empty(),
            "expected grok models, got {list:?}"
        );
    }

    #[test]
    fn claude_exposes_cli_aliases() {
        let list = claude_models();
        assert!(list.models.contains(&"sonnet".into()));
        assert!(list.models.contains(&"opus".into()));
        assert!(list.models.contains(&"fable".into()));
        assert!(list.default.is_none());
    }

    #[test]
    fn codex_models_reads_visible_slugs_and_config_default() {
        let json = r#"{
            "models": [
                {"slug": "gpt-5.6-sol", "visibility": "list"},
                {"slug": "gpt-5.4", "visibility": "list"},
                {"slug": "codex-auto-review", "visibility": "hide"}
            ]
        }"#;
        let toml = "model = \"gpt-5.6-sol\"\nmodel_reasoning_effort = \"max\"\n\n[tui]\nmodel = \"ignored\"\n";
        let list = parse_codex_models(json, Some(toml));
        assert_eq!(list.default.as_deref(), Some("gpt-5.6-sol"));
        assert_eq!(list.models, vec!["gpt-5.6-sol", "gpt-5.4"]);
    }

    /// Codex narrows the efforts by model: the cache says which each takes.
    #[test]
    fn codex_models_say_which_efforts_each_takes() {
        let json = r#"{"models": [
            {"slug": "gpt-a", "visibility": "list", "supported_reasoning_levels": [
                {"effort": "low"}, {"effort": "medium"}, {"effort": "high"}]},
            {"slug": "gpt-b", "visibility": "list", "supported_reasoning_levels": [
                {"effort": "xhigh"}, {"effort": "ultra"}, {"effort": "max"}, {"effort": "future"}, {"effort": "low"}]},
            {"slug": "gpt-hidden", "visibility": "hide", "supported_reasoning_levels": [{"effort": "minimal"}]},
            {"slug": "gpt-plain", "visibility": "list"}
        ]}"#;
        let list = parse_codex_models(json, None);
        assert_eq!(list.model_efforts["gpt-a"], vec!["low", "medium", "high"]);
        // Weakest first, and a name Crew does not know is left out.
        assert_eq!(list.model_efforts["gpt-b"], vec!["low", "xhigh", "max", "ultra"]);
        assert!(!list.model_efforts.contains_key("gpt-hidden") && !list.model_efforts.contains_key("gpt-plain"));
        assert_eq!(list.efforts, vec!["low", "medium", "high", "xhigh", "max", "ultra"]);
    }

    /// What `list_models` gives for the CLIs that take an effort and the ones
    /// that do not.
    #[test]
    fn every_cli_lists_the_efforts_it_takes() {
        let names = |cli| Effort::of(cli).iter().map(|e| e.as_str()).collect::<Vec<_>>();
        assert_eq!(names(AgentCli::Claude), ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(names(AgentCli::Grok), ["low", "medium", "high", "xhigh"]);
        assert_eq!(names(AgentCli::Agy), ["none", "low", "medium", "high", "xhigh", "max"]);
        assert_eq!(names(AgentCli::Codex), ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(names(AgentCli::Opencode), ["low", "medium", "high"]);
        assert!(names(AgentCli::Gemini).is_empty() && names(AgentCli::Copilot).is_empty());
        let claude = list_models(AgentCli::Claude).unwrap();
        assert_eq!(claude.efforts, ["low", "medium", "high", "xhigh", "max"]);
        let json = serde_json::to_value(&claude).unwrap();
        assert!(json.get("modelEfforts").is_none());
    }

    #[test]
    fn codex_models_survives_empty_or_invalid_cache() {
        let empty = parse_codex_models("", Some("model = \"o3\"\n"));
        assert_eq!(empty.default.as_deref(), Some("o3"));
        assert!(empty.models.is_empty());
        let bad = parse_codex_models("{nope", None);
        assert!(bad.models.is_empty());
        assert!(bad.default.is_none());
    }
}
