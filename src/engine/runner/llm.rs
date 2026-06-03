use serde::{Deserialize, Serialize};

use crate::models::{LlmConfig, WatcherError};

const DEFAULT_MAX_TOKENS: u32 = 8192;
const OPENAI_PROTOCOL_NAME: &str = "OpenAI-compatible";
const ANTHROPIC_PROTOCOL_NAME: &str = "Anthropic-compatible";
const LLM_MAX_RESPONSE_ATTEMPTS: usize = 2;

#[derive(Debug, Serialize)]
struct ChatRequest {
    model: String,
    messages: Vec<Message>,
    max_tokens: u32,
    temperature: f32,
}

#[derive(Debug, Serialize)]
struct AnthropicRequest {
    model: String,
    system: String,
    messages: Vec<Message>,
    max_tokens: u32,
    temperature: f32,
}

#[derive(Debug, Serialize)]
struct Message {
    role: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
}

#[derive(Debug, Deserialize)]
struct Choice {
    message: ChoiceMessage,
}

#[derive(Debug, Deserialize)]
struct ChoiceMessage {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AnthropicResponse {
    content: Vec<AnthropicContentBlock>,
    stop_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AnthropicContentBlock {
    #[serde(rename = "type")]
    block_type: String,
    text: Option<String>,
}

pub struct LlmClient {
    config: LlmConfig,
    http: reqwest::Client,
    protocol: LlmProtocol,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LlmProtocol {
    OpenAi,
    Anthropic,
}

impl LlmClient {
    pub fn new(mut config: LlmConfig) -> Result<Self, WatcherError> {
        if let Ok(env_key) = std::env::var("WATCHER_LLM_API_KEY") {
            config.api_key = env_key;
        }
        validate_base_url(&config.base_url)?;
        config.base_url = config.base_url.trim_end_matches('/').to_string();
        let protocol = detect_protocol(&config.base_url);
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(120))
            .no_gzip()
            .no_brotli()
            .no_zstd()
            .no_deflate()
            .build()
            .map_err(|e| {
                WatcherError::Config(format!("Failed to create LLM HTTP client: {}", e))
            })?;
        Ok(Self {
            config,
            http,
            protocol,
        })
    }

    pub async fn generate_summary(
        &self,
        system_prompt: &str,
        user_content: &str,
    ) -> Result<String, WatcherError> {
        match self.protocol {
            LlmProtocol::OpenAi => {
                self.generate_openai_summary(system_prompt, user_content)
                    .await
            }
            LlmProtocol::Anthropic => {
                self.generate_anthropic_summary(system_prompt, user_content)
                    .await
            }
        }
    }

    async fn generate_openai_summary(
        &self,
        system_prompt: &str,
        user_content: &str,
    ) -> Result<String, WatcherError> {
        let request = ChatRequest {
            model: self.config.model.clone(),
            messages: vec![
                Message {
                    role: "system".to_string(),
                    content: system_prompt.to_string(),
                },
                Message {
                    role: "user".to_string(),
                    content: user_content.to_string(),
                },
            ],
            max_tokens: DEFAULT_MAX_TOKENS,
            temperature: 0.3,
        };

        let url = format!(
            "{}/v1/chat/completions",
            self.config.base_url.trim_end_matches('/')
        );
        for attempt in 1..=LLM_MAX_RESPONSE_ATTEMPTS {
            let resp = match self
                .http
                .post(&url)
                .header("Authorization", format!("Bearer {}", self.config.api_key))
                .header("Content-Type", "application/json")
                .header("Accept-Encoding", "identity")
                .json(&request)
                .send()
                .await
            {
                Ok(resp) => resp,
                Err(e) => {
                    let err = WatcherError::Network(format!("LLM API request failed: {}", e));
                    if attempt < LLM_MAX_RESPONSE_ATTEMPTS {
                        retry_llm_attempt(OPENAI_PROTOCOL_NAME, attempt, &err).await;
                        continue;
                    }
                    return Err(err);
                }
            };

            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(WatcherError::Network(format!(
                    "LLM API POST {} returned HTTP {}. This request used the OpenAI-compatible protocol. {} Response preview: {}",
                    url,
                    status,
                    request_context(system_prompt, user_content),
                    response_preview(&body)
                )));
            }

            let body = match read_llm_response_body(
                resp,
                OPENAI_PROTOCOL_NAME,
                &url,
                system_prompt,
                user_content,
            )
            .await
            {
                Ok(body) => body,
                Err(err) => {
                    if attempt < LLM_MAX_RESPONSE_ATTEMPTS {
                        retry_llm_attempt(OPENAI_PROTOCOL_NAME, attempt, &err).await;
                        continue;
                    }
                    return Err(err);
                }
            };

            return parse_openai_content(&body);
        }

        unreachable!("LLM response attempts loop must return")
    }

    async fn generate_anthropic_summary(
        &self,
        system_prompt: &str,
        user_content: &str,
    ) -> Result<String, WatcherError> {
        let request = AnthropicRequest {
            model: self.config.model.clone(),
            system: system_prompt.to_string(),
            messages: vec![Message {
                role: "user".to_string(),
                content: user_content.to_string(),
            }],
            max_tokens: DEFAULT_MAX_TOKENS,
            temperature: 0.3,
        };

        let url = format!("{}/v1/messages", self.config.base_url.trim_end_matches('/'));
        for attempt in 1..=LLM_MAX_RESPONSE_ATTEMPTS {
            let resp = match self
                .http
                .post(&url)
                .header("x-api-key", &self.config.api_key)
                .header("anthropic-version", "2023-06-01")
                .header("Content-Type", "application/json")
                .header("Accept-Encoding", "identity")
                .json(&request)
                .send()
                .await
            {
                Ok(resp) => resp,
                Err(e) => {
                    let err = WatcherError::Network(format!("LLM API request failed: {}", e));
                    if attempt < LLM_MAX_RESPONSE_ATTEMPTS {
                        retry_llm_attempt(ANTHROPIC_PROTOCOL_NAME, attempt, &err).await;
                        continue;
                    }
                    return Err(err);
                }
            };

            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(WatcherError::Network(format!(
                    "LLM API POST {} returned HTTP {}. This request used the Anthropic-compatible protocol. {} Response preview: {}",
                    url,
                    status,
                    request_context(system_prompt, user_content),
                    response_preview(&body)
                )));
            }

            let body = match read_llm_response_body(
                resp,
                ANTHROPIC_PROTOCOL_NAME,
                &url,
                system_prompt,
                user_content,
            )
            .await
            {
                Ok(body) => body,
                Err(err) => {
                    if attempt < LLM_MAX_RESPONSE_ATTEMPTS {
                        retry_llm_attempt(ANTHROPIC_PROTOCOL_NAME, attempt, &err).await;
                        continue;
                    }
                    return Err(err);
                }
            };

            return parse_anthropic_content(&body);
        }

        unreachable!("LLM response attempts loop must return")
    }
}

async fn retry_llm_attempt(protocol_name: &str, attempt: usize, err: &WatcherError) {
    let delay = std::time::Duration::from_millis(750 * attempt as u64);
    log::warn!(
        "    - {} LLM attempt {}/{} failed; retrying in {}ms: {}",
        protocol_name,
        attempt,
        LLM_MAX_RESPONSE_ATTEMPTS,
        delay.as_millis(),
        err
    );
    tokio::time::sleep(delay).await;
}

async fn read_llm_response_body(
    resp: reqwest::Response,
    protocol_name: &str,
    url: &str,
    system_prompt: &str,
    user_content: &str,
) -> Result<String, WatcherError> {
    let status = resp.status();
    let content_length = resp
        .content_length()
        .map(|len| len.to_string())
        .unwrap_or_else(|| "[not provided]".to_string());
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("[not provided]")
        .to_string();
    let content_encoding = resp
        .headers()
        .get("content-encoding")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("[not provided]")
        .to_string();

    resp.text().await.map_err(|e| {
        WatcherError::Network(format!(
            "Failed to read {} LLM response body from {} after HTTP {}: {}. {} Response metadata: content_type={}, content_encoding={}, content_length={}. This usually means the provider or proxy closed/truncated the response, returned invalid response encoding, or the request was too large for stable generation.",
            protocol_name,
            url,
            status,
            e,
            request_context(system_prompt, user_content),
            content_type,
            content_encoding,
            content_length
        ))
    })
}

fn parse_openai_content(body: &str) -> Result<String, WatcherError> {
    let parsed: ChatResponse = serde_json::from_str(body).map_err(|e| {
        WatcherError::Network(format!(
            "Failed to parse OpenAI-compatible LLM response: {}. Response preview: {}",
            e,
            response_preview(body)
        ))
    })?;

    let content = parsed
        .choices
        .first()
        .and_then(|c| c.message.content.as_deref())
        .unwrap_or("")
        .trim()
        .to_string();

    if content.is_empty() {
        return Err(WatcherError::Network(format!(
            "LLM returned an empty text response from the OpenAI-compatible protocol. This usually means the provider returned no assistant text, a non-chat response shape, or a model/protocol mismatch. Response preview: {}",
            response_preview(body)
        )));
    }

    Ok(content)
}

fn parse_anthropic_content(body: &str) -> Result<String, WatcherError> {
    let parsed: AnthropicResponse = serde_json::from_str(body).map_err(|e| {
        WatcherError::Network(format!(
            "Failed to parse Anthropic-compatible LLM response: {}. Response preview: {}",
            e,
            response_preview(body)
        ))
    })?;

    let content = parsed
        .content
        .iter()
        .filter(|block| block.block_type == "text")
        .filter_map(|block| block.text.as_deref())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string();

    if content.is_empty() {
        return Err(WatcherError::Network(format!(
            "LLM returned an empty text response from the Anthropic-compatible protocol. This usually means the provider returned no text blocks, only non-text blocks, or the configured model/protocol did not produce assistant text. stop_reason: {}. Response preview: {}",
            parsed.stop_reason.as_deref().unwrap_or("[not provided]"),
            response_preview(body)
        )));
    }

    Ok(content)
}

pub fn validate_base_url(base_url: &str) -> Result<(), WatcherError> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(WatcherError::Config(
            "LLM base URL cannot be empty.".to_string(),
        ));
    }

    let lower = trimmed.to_lowercase();
    if lower.ends_with("/v1")
        || lower.ends_with("/v1/chat/completions")
        || lower.ends_with("/v1/messages")
    {
        return Err(WatcherError::Config(format!(
            "Invalid LLM base URL '{}': provide the API root only because Watcher appends the protocol endpoint automatically.",
            base_url
        )));
    }

    Ok(())
}

fn detect_protocol(base_url: &str) -> LlmProtocol {
    if base_url.to_lowercase().contains("/anthropic") {
        LlmProtocol::Anthropic
    } else {
        LlmProtocol::OpenAi
    }
}

fn request_context(system_prompt: &str, user_content: &str) -> String {
    format!(
        "Request context: system_prompt={} chars, user_content={} chars.",
        system_prompt.len(),
        user_content.len()
    )
}

fn response_preview(body: &str) -> String {
    let mut preview = String::new();
    for ch in body.chars().take(500) {
        match ch {
            '\n' => preview.push_str("\\n"),
            '\r' => preview.push_str("\\r"),
            '\t' => preview.push_str("\\t"),
            c if c.is_control() => preview.push(' '),
            c => preview.push(c),
        }
    }
    if body.chars().count() > 500 {
        preview.push_str("...");
    }
    preview
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_base_url_accepts_api_root() {
        assert!(validate_base_url("https://api.deepseek.com").is_ok());
        assert!(validate_base_url("https://api.deepseek.com/anthropic").is_ok());
        assert!(validate_base_url("https://api.openai.com/").is_ok());
    }

    #[test]
    fn test_validate_base_url_rejects_full_paths() {
        assert!(validate_base_url("https://api.deepseek.com/v1").is_err());
        assert!(validate_base_url("https://api.deepseek.com/v1/chat/completions").is_err());
        assert!(validate_base_url("https://api.deepseek.com/anthropic/v1/messages").is_err());
    }

    #[test]
    fn test_detect_protocol_from_base_url() {
        assert_eq!(
            detect_protocol("https://api.deepseek.com"),
            LlmProtocol::OpenAi
        );
        assert_eq!(
            detect_protocol("https://api.deepseek.com/anthropic"),
            LlmProtocol::Anthropic
        );
    }

    #[test]
    fn test_parse_anthropic_empty_text_includes_response_preview() {
        let err =
            parse_anthropic_content(r#"{"content":[],"stop_reason":"end_turn"}"#).unwrap_err();

        let message = err.to_string();
        assert!(message.contains("empty text response"));
        assert!(message.contains("Anthropic-compatible protocol"));
        assert!(message.contains("stop_reason: end_turn"));
        assert!(message.contains("Response preview"));
    }

    #[test]
    fn test_parse_openai_empty_text_includes_response_preview() {
        let err = parse_openai_content(r#"{"choices":[{"message":{"content":""}}]}"#).unwrap_err();

        let message = err.to_string();
        assert!(message.contains("empty text response"));
        assert!(message.contains("OpenAI-compatible protocol"));
        assert!(message.contains("Response preview"));
    }
}
