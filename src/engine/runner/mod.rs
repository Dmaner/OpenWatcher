use std::future::Future;
use std::pin::Pin;

use crate::models::WatcherError;

pub mod llm;

pub trait TextGenerationRunner {
    fn generate_summary<'a>(
        &'a self,
        system_prompt: &'a str,
        user_content: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<String, WatcherError>> + Send + 'a>>;
}

impl TextGenerationRunner for llm::LlmClient {
    fn generate_summary<'a>(
        &'a self,
        system_prompt: &'a str,
        user_content: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<String, WatcherError>> + Send + 'a>> {
        Box::pin(async move { self.generate_summary(system_prompt, user_content).await })
    }
}
