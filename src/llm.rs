use serde::{Deserialize, Serialize};

use crate::models::{LlmConfig, WatcherError};

#[derive(Debug, Serialize)]
struct ChatRequest {
    model: String,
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

pub struct LlmClient {
    config: LlmConfig,
    http: reqwest::Client,
}

impl LlmClient {
    pub fn new(mut config: LlmConfig) -> Result<Self, WatcherError> {
        if let Ok(env_key) = std::env::var("WATCHER_LLM_API_KEY") {
            config.api_key = env_key;
        }
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .map_err(|e| WatcherError::Config(format!("Failed to create LLM HTTP client: {}", e)))?;
        Ok(Self { config, http })
    }

    pub async fn generate_summary(&self, system_prompt: &str, user_content: &str) -> Result<String, WatcherError> {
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
            max_tokens: 2000,
            temperature: 0.3,
        };

        let url = format!("{}/v1/chat/completions", self.config.base_url.trim_end_matches('/'));
        let resp = self
            .http
            .post(&url)
            .header("Authorization", format!("Bearer {}", self.config.api_key))
            .header("Content-Type", "application/json")
            .json(&request)
            .send()
            .await
            .map_err(|e| WatcherError::Network(format!("LLM API request failed: {}", e)))?;

        if !resp.status().is_success() {
            let status = resp.status();
            return Err(WatcherError::Network(format!(
                "LLM API returned HTTP {}. Check your API key, base URL, and model name with 'watcher config get llm.provider'.",
                status
            )));
        }

        let body: ChatResponse = resp
            .json()
            .await
            .map_err(|e| WatcherError::Network(format!("Failed to parse LLM response: {}", e)))?;

        let content = body
            .choices
            .first()
            .and_then(|c| c.message.content.as_deref())
            .unwrap_or("")
            .trim()
            .to_string();

        if content.is_empty() {
            return Err(WatcherError::Network(
                "LLM returned an empty response. The model may not support the request format.".to_string(),
            ));
        }

        Ok(content)
    }
}
