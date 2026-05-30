use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::models::LlmConfig;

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
    content: String,
}

pub struct LlmClient {
    config: LlmConfig,
    http: reqwest::Client,
}

impl LlmClient {
    pub fn new(config: LlmConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .context("Failed to create LLM HTTP client")?;
        Ok(Self { config, http })
    }

    pub async fn generate_summary(&self, prompt: &str, delta_content: &str) -> Result<String> {
        let system_msg = format!(
            "You are a technical analyst tracking open-source project changes. {}\n\nAnalyze the following activity and generate a structured report in Markdown.",
            prompt
        );

        let request = ChatRequest {
            model: self.config.model.clone(),
            messages: vec![
                Message {
                    role: "system".to_string(),
                    content: system_msg,
                },
                Message {
                    role: "user".to_string(),
                    content: delta_content.to_string(),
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
            .with_context(|| format!("LLM API request failed: {}", url))?;

        if !resp.status().is_success() {
            let status = resp.status();
            return Err(anyhow::anyhow!(
                "LLM API returned HTTP {}. Check your API key, base URL, and model name.",
                status
            ));
        }

        let body: ChatResponse = resp
            .json()
            .await
            .context("Failed to parse LLM response")?;

        body.choices
            .first()
            .map(|c| c.message.content.clone())
            .ok_or_else(|| anyhow::anyhow!("LLM returned an empty response"))
    }
}
