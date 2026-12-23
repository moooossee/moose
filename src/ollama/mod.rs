use crate::i18n::gettext;

use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};

pub mod manager;
pub mod releases;
pub mod service;
pub mod update;

use crate::{
    chat::{ChatRequest, ChatStreamEvent, ThinkingValue},
    error::{MooseError, Result},
    providers::{
        ProviderCaCertificate, is_loopback_url, tls, validate_base_url, validate_model_name,
    },
};

pub const DEFAULT_CONTEXT_WINDOW: i64 = 16_384;
pub const MAX_CONTEXT_WINDOW: i64 = 262_144;

pub fn effective_context_window(value: Option<i64>) -> i64 {
    value
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_CONTEXT_WINDOW)
        .min(MAX_CONTEXT_WINDOW)
}

#[derive(Clone)]
pub struct OllamaClient {
    client: reqwest::Client,
    base_url: reqwest::Url,
    request_timeout: Duration,
    stream_timeout: Duration,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OllamaHealth {
    pub available: bool,
    pub version: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OllamaModel {
    pub name: String,
    pub context_window: Option<usize>,
    pub digest: Option<String>,
    pub size_bytes: Option<u64>,
    pub family: Option<String>,
    pub families: Vec<String>,
    pub parameter_size: Option<String>,
    pub quantization_level: Option<String>,
    pub modified_at: Option<String>,
    pub supports_chat: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OllamaVersion {
    pub version: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OllamaPullProgress {
    pub status: String,
    pub digest: Option<String>,
    pub total_bytes: Option<u64>,
    pub completed_bytes: Option<u64>,
    pub done: bool,
}

#[derive(Debug, Serialize)]
struct PullRequest {
    model: String,
    stream: bool,
}

#[derive(Debug, Serialize)]
struct DeleteRequest {
    model: String,
}

#[derive(Debug, Deserialize)]
struct VersionResponse {
    version: String,
}

#[derive(Debug, Deserialize)]
struct TagsResponse {
    models: Vec<TagModel>,
}

#[derive(Debug, Deserialize)]
struct TagModel {
    name: String,
    modified_at: Option<String>,
    size: Option<u64>,
    digest: Option<String>,
    details: Option<TagModelDetails>,
}

#[derive(Debug, Deserialize)]
struct TagModelDetails {
    family: Option<String>,
    families: Option<Vec<String>>,
    parameter_size: Option<String>,
    quantization_level: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ErrorResponse {
    error: String,
}

#[derive(Debug, Deserialize)]
struct ChatLine {
    message: Option<ChatLineMessage>,
    #[serde(default)]
    done: bool,
    error: Option<String>,
    done_reason: Option<String>,
    prompt_eval_count: Option<usize>,
    eval_count: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct ChatLineMessage {
    #[serde(default)]
    tool_calls: Vec<crate::tools::ToolCall>,
    #[serde(default)]
    thinking: String,
    #[serde(default)]
    content: String,
}

#[derive(Debug, Deserialize)]
struct PullLine {
    status: String,
    digest: Option<String>,
    total: Option<u64>,
    completed: Option<u64>,
}

impl OllamaClient {
    pub fn new(base_url: &str) -> Result<Self> {
        Self::with_timeout(base_url, Duration::from_secs(30))
    }

    pub fn with_timeout(base_url: &str, timeout: Duration) -> Result<Self> {
        Self::build(base_url, timeout, None)
    }

    pub(crate) fn with_ca(base_url: &str, certificate: &ProviderCaCertificate) -> Result<Self> {
        Self::build(base_url, Duration::from_secs(30), Some(certificate))
    }

    fn build(
        base_url: &str,
        timeout: Duration,
        certificate: Option<&ProviderCaCertificate>,
    ) -> Result<Self> {
        let normalized_url = validate_base_url(base_url)?;
        let stream_timeout = Duration::from_secs(300);
        let base_url = reqwest::Url::parse(&normalized_url)?;
        let https = base_url.scheme() == "https";
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .https_only(https)
            .connect_timeout(timeout)
            .read_timeout(stream_timeout);
        if is_loopback_url(&base_url) {
            builder = builder.no_proxy();
        }
        if let Some(certificate) = certificate {
            if !https {
                return Err(MooseError::InvalidProviderUrl);
            }
            builder = certificate.configure_client(builder)?;
        }
        let client = builder.build()?;
        Ok(Self {
            client,
            base_url,
            request_timeout: timeout,
            stream_timeout,
        })
    }

    pub fn base_url(&self) -> &reqwest::Url {
        &self.base_url
    }

    pub async fn health(&self) -> OllamaHealth {
        match self.version().await {
            Ok(version) => OllamaHealth {
                available: true,
                version: Some(version.version.clone()),
                message: format!("Ollama {}", version.version),
            },
            Err(error) => OllamaHealth {
                available: false,
                version: None,
                message: error.to_string(),
            },
        }
    }

    pub async fn version(&self) -> Result<OllamaVersion> {
        let text = self.get_text("version").await?;
        parse_version_response(&text)
    }

    pub async fn list_models(&self) -> Result<Vec<OllamaModel>> {
        let text = self.get_text("tags").await?;
        parse_models_response(&text)
    }

    pub async fn pull_model<F>(&self, model: &str, mut on_progress: F) -> Result<()>
    where
        F: FnMut(OllamaPullProgress) + Send,
    {
        let request = PullRequest {
            model: validate_model_name(model)?,
            stream: true,
        };
        let response = self
            .client
            .post(self.endpoint("pull")?)
            .json(&request)
            .send()
            .await
            .map_err(request_error)?;

        if !response.status().is_success() {
            return Err(response_error(response).await);
        }

        let mut completed = false;
        self.stream_lines(response, |line| {
            if let Some(progress) = parse_pull_stream_line(line)? {
                completed = progress.done;
                on_progress(progress);
            }
            Ok(completed)
        })
        .await?;
        if !completed {
            return Err(MooseError::InvalidOllamaResponse(gettext(
                "The model download ended before completion",
            )));
        }
        Ok(())
    }

    pub async fn delete_model(&self, model: &str) -> Result<()> {
        let request = DeleteRequest {
            model: validate_model_name(model)?,
        };
        let response = self
            .client
            .delete(self.endpoint("delete")?)
            .timeout(self.request_timeout)
            .json(&request)
            .send()
            .await
            .map_err(request_error)?;

        if !response.status().is_success() {
            return Err(response_error(response).await);
        }

        Ok(())
    }

    pub async fn stream_chat<F>(&self, mut request: ChatRequest, on_event: F) -> Result<()>
    where
        F: FnMut(ChatStreamEvent) -> Result<()> + Send,
    {
        self.prepare_chat(&mut request).await?;
        self.stream_prepared_chat(request, on_event).await
    }

    pub(crate) async fn prepare_chat(
        &self,
        request: &mut ChatRequest,
    ) -> Result<crate::chat::context::ContextUsage> {
        use crate::chat::context;

        request.model = validate_model_name(&request.model)?;
        let options = request.options.get_or_insert_with(Default::default);
        let mut window = effective_context_window(options.num_ctx) as usize;
        options.num_ctx = Some(window as i64);
        let requested_limit = options
            .num_predict
            .filter(|limit| *limit > 0)
            .map(|limit| limit as usize);
        loop {
            let input_tokens = match self.count_input_tokens(request).await {
                Ok(tokens) => tokens,
                Err(error) => {
                    let message = match &error {
                        MooseError::HttpStatus { message, .. }
                        | MooseError::InvalidOllamaResponse(message) => {
                            message.to_ascii_lowercase()
                        }
                        _ => return Err(error),
                    };
                    if !((message.contains("prompt") || message.contains("input"))
                        && message.contains("context")
                        && (message.contains("exceed")
                            || message.contains("too long")
                            || message.contains("longer than")))
                    {
                        return Err(error);
                    }
                    if !context::shrink_request(request, (window / 4).max(128))? {
                        return Err(context::context_too_large());
                    }
                    continue;
                }
            };
            window = self.running_context_window(&request.model, window).await?;
            let margin = (window / 100).clamp(32, 256);
            let available = window.saturating_sub(input_tokens.saturating_add(margin));
            let reserve = requested_limit
                .unwrap_or_else(|| context::response_reserve(window))
                .min(context::response_reserve(window));
            if available < reserve && context::shrink_request(request, reserve - available)? {
                continue;
            }
            if available == 0 {
                return Err(context::context_too_large());
            }
            let limit = requested_limit.map_or(available, |limit| limit.min(available));
            let options = request.options.get_or_insert_with(Default::default);
            options.num_ctx = Some(window as i64);
            options.num_predict = Some(limit as i64);
            crate::logging::record(
                "INFO",
                "chat.context",
                &format!(
                    "context_tokens={window} input_tokens={input_tokens} output_limit={limit}"
                ),
            );
            return Ok(context::ContextUsage {
                tokens: input_tokens,
                window: Some(window),
                estimated: false,
                omitted_messages: 0,
            });
        }
    }

    async fn count_input_tokens(&self, request: &ChatRequest) -> Result<usize> {
        let mut body = serde_json::to_value(request)?;
        if request.tools_disabled {
            body.as_object_mut().unwrap().remove("tools");
        }
        body["stream"] = false.into();
        body["truncate"] = false.into();
        body["shift"] = false.into();
        body["keep_alive"] = 300.into();
        body["options"]["num_predict"] = 1.into();
        let response = self
            .client
            .post(self.endpoint("chat")?)
            .json(&body)
            .send()
            .await
            .map_err(request_error)?;
        if !response.status().is_success() {
            return Err(response_error(response).await);
        }
        let response: ChatLine = response.json().await?;
        if let Some(error) = response.error {
            return Err(MooseError::InvalidOllamaResponse(error));
        }
        if !response.done || response.eval_count.is_none_or(|tokens| tokens > 1) {
            return Err(MooseError::InvalidOllamaResponse(gettext(
                "Ollama did not respect the token counting limit. Update Ollama and try again.",
            )));
        }
        response
            .prompt_eval_count
            .filter(|tokens| *tokens > 0)
            .ok_or_else(|| {
                MooseError::InvalidOllamaResponse(gettext(
                    "Ollama did not report the input token count. Update Ollama and try again.",
                ))
            })
    }

    async fn running_context_window(&self, model: &str, configured: usize) -> Result<usize> {
        let response: serde_json::Value = serde_json::from_str(&self.get_text("ps").await?)?;
        Ok(response["models"]
            .as_array()
            .and_then(|models| {
                models.iter().find(|running| {
                    running["name"].as_str().is_some_and(|name| {
                        name.trim_end_matches(":latest") == model.trim_end_matches(":latest")
                    })
                })
            })
            .and_then(|running| running["context_length"].as_u64())
            .and_then(|window| usize::try_from(window).ok())
            .filter(|window| *window > 0)
            .map_or(configured, |window| configured.min(window)))
    }

    pub(crate) async fn stream_prepared_chat<F>(
        &self,
        request: ChatRequest,
        mut on_event: F,
    ) -> Result<()>
    where
        F: FnMut(ChatStreamEvent) -> Result<()> + Send,
    {
        let mut body = serde_json::to_value(&request)?;
        if request.tools_disabled {
            body.as_object_mut().unwrap().remove("tools");
        }
        body["keep_alive"] = serde_json::json!(300);
        body["truncate"] = false.into();
        body["shift"] = false.into();
        let response = self
            .client
            .post(self.endpoint("chat")?)
            .json(&body)
            .send()
            .await
            .map_err(request_error)?;

        if !response.status().is_success() {
            return Err(response_error(response).await);
        }

        let mut completed = false;
        self.stream_lines(response, |line| {
            for event in parse_chat_stream_events(line)? {
                if matches!(event, ChatStreamEvent::ResponseLimit) {
                    return Err(MooseError::ResponseLimit);
                }
                completed |= matches!(event, ChatStreamEvent::Done);
                on_event(event)?;
            }
            Ok(completed)
        })
        .await?;
        if !completed {
            return Err(MooseError::InvalidOllamaResponse(gettext(
                "The response ended before completion",
            )));
        }
        Ok(())
    }

    pub async fn supports_vision(&self, model: &str) -> Result<bool> {
        self.supports_capability(model, "vision").await
    }

    pub async fn supports_tools(&self, model: &str) -> Result<bool> {
        self.supports_capability(model, "tools").await
    }

    async fn supports_capability(&self, model: &str, capability: &str) -> Result<bool> {
        let response = self
            .client
            .post(self.endpoint("show")?)
            .timeout(self.request_timeout)
            .json(&serde_json::json!({"model": validate_model_name(model)?}))
            .send()
            .await
            .map_err(request_error)?;
        if !response.status().is_success() {
            return Err(response_error(response).await);
        }
        let response: serde_json::Value = response.json().await?;
        let capabilities = response
            .get("capabilities")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| {
                MooseError::InvalidOllamaResponse(gettext(
                    "Model capabilities are unavailable. Update Ollama to check model support.",
                ))
            })?;
        Ok(capabilities
            .iter()
            .any(|value| value.as_str() == Some(capability)))
    }

    pub async fn thinking_values(&self, model: &str) -> Result<Vec<ThinkingValue>> {
        let response = self
            .client
            .post(self.endpoint("show")?)
            .timeout(self.request_timeout)
            .json(&serde_json::json!({"model": validate_model_name(model)?}))
            .send()
            .await
            .map_err(request_error)?;
        if !response.status().is_success() {
            return Err(response_error(response).await);
        }
        let response: serde_json::Value = response.json().await?;
        let values = response
            .pointer("/thinking/values")
            .and_then(|values| serde_json::from_value::<Vec<ThinkingValue>>(values.clone()).ok())
            .unwrap_or_default();
        Ok(values)
    }

    async fn get_text(&self, endpoint: &str) -> Result<String> {
        let response = self
            .client
            .get(self.endpoint(endpoint)?)
            .timeout(self.request_timeout)
            .send()
            .await
            .map_err(request_error)?;
        if !response.status().is_success() {
            return Err(response_error(response).await);
        }
        response.text().await.map_err(Into::into)
    }

    fn endpoint(&self, endpoint: &str) -> Result<reqwest::Url> {
        let mut url = self.base_url.clone();
        let path = format!(
            "{}/{}",
            url.path().trim_end_matches('/'),
            endpoint.trim_start_matches('/')
        );
        url.set_path(&path);
        Ok(url)
    }

    async fn stream_lines<F>(&self, response: reqwest::Response, mut on_line: F) -> Result<()>
    where
        F: FnMut(&str) -> Result<bool>,
    {
        let mut stream = response.bytes_stream();
        let mut buffer = Vec::new();

        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|error| {
                if error.is_timeout() {
                    MooseError::StreamStalled {
                        seconds: self.stream_timeout.as_secs(),
                    }
                } else {
                    MooseError::Http(error)
                }
            })?;
            buffer.extend_from_slice(&chunk);

            while let Some(index) = buffer.iter().position(|byte| *byte == b'\n') {
                let line = buffer.drain(..=index).collect::<Vec<_>>();
                let line = std::str::from_utf8(&line[..line.len().saturating_sub(1)])?.trim();
                if on_line(line)? {
                    return Ok(());
                }
            }
        }

        let line = std::str::from_utf8(&buffer)?.trim();
        if !line.is_empty() {
            on_line(line)?;
        }

        Ok(())
    }
}

pub fn parse_version_response(input: &str) -> Result<OllamaVersion> {
    let response: VersionResponse = serde_json::from_str(input)?;
    Ok(OllamaVersion {
        version: response.version,
    })
}

pub fn parse_models_response(input: &str) -> Result<Vec<OllamaModel>> {
    let response: TagsResponse = serde_json::from_str(input)?;
    Ok(response
        .models
        .into_iter()
        .map(|model| {
            let details = model.details;
            let family = details.as_ref().and_then(|details| details.family.clone());
            let families = details
                .as_ref()
                .and_then(|details| details.families.clone())
                .unwrap_or_else(|| family.iter().cloned().collect());
            let supports_chat = supports_chat(&family, &families);
            OllamaModel {
                name: model.name,
                context_window: None,
                digest: model.digest,
                size_bytes: model.size,
                family,
                families,
                parameter_size: details
                    .as_ref()
                    .and_then(|details| details.parameter_size.clone()),
                quantization_level: details.and_then(|details| details.quantization_level),
                modified_at: model.modified_at,
                supports_chat,
            }
        })
        .collect())
}

pub fn parse_chat_stream_line(line: &str) -> Result<Option<ChatStreamEvent>> {
    Ok(parse_chat_stream_events(line)?.into_iter().next())
}

pub fn parse_chat_stream_events(line: &str) -> Result<Vec<ChatStreamEvent>> {
    if line.trim().is_empty() {
        return Ok(Vec::new());
    }
    let response: ChatLine = serde_json::from_str(line)?;
    if let Some(error) = response.error {
        return Err(MooseError::InvalidOllamaResponse(error));
    }
    let limited = response.done && response.done_reason.as_deref() == Some("length");
    let mut events = Vec::new();
    if let Some(message) = response.message {
        if !message.thinking.is_empty() {
            events.push(ChatStreamEvent::Thinking(message.thinking));
        }
        if !message.content.is_empty() {
            events.push(ChatStreamEvent::Token(message.content));
        }
        if !limited {
            events.extend(
                message
                    .tool_calls
                    .into_iter()
                    .map(ChatStreamEvent::ToolCall),
            );
        }
    }
    if response.done {
        events.push(if limited {
            ChatStreamEvent::ResponseLimit
        } else {
            ChatStreamEvent::Done
        });
    }
    Ok(events)
}

pub fn parse_pull_stream_line(line: &str) -> Result<Option<OllamaPullProgress>> {
    if line.trim().is_empty() {
        return Ok(None);
    }

    let value: serde_json::Value = serde_json::from_str(line)?;
    if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
        let message = error
            .as_str()
            .filter(|message| !message.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| gettext("Ollama returned an invalid model download error"));
        return Err(pull_error(&message));
    }
    let response: PullLine = serde_json::from_value(value)?;
    let status = response.status.trim().to_string();
    if status.is_empty() {
        return Err(MooseError::InvalidOllamaResponse(gettext(
            "missing pull status",
        )));
    }

    Ok(Some(OllamaPullProgress {
        done: status == "success",
        status,
        digest: response.digest,
        total_bytes: response.total,
        completed_bytes: response.completed,
    }))
}

fn request_error(error: reqwest::Error) -> MooseError {
    tls::certificate_error(&error).unwrap_or_else(|| error.without_url().into())
}

async fn response_error(response: reqwest::Response) -> MooseError {
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    let message = parse_error_body(&body).unwrap_or_else(|| status.to_string());
    if requires_ollama_update(&message) {
        return MooseError::OllamaUpdateRequired(format!("HTTP {status}: {message}"));
    }
    MooseError::HttpStatus { status, message }
}

pub fn requires_ollama_update(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("requires a newer version of ollama")
        || message.contains("ollama must be updated to download this model")
}

fn pull_error(message: &str) -> MooseError {
    if requires_ollama_update(message) {
        MooseError::OllamaUpdateRequired(message.to_string())
    } else {
        MooseError::InvalidOllamaResponse(message.to_string())
    }
}

fn parse_error_body(body: &str) -> Option<String> {
    serde_json::from_str::<ErrorResponse>(body)
        .ok()
        .map(|response| response.error)
        .or_else(|| {
            let trimmed = body.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })
}

fn supports_chat(family: &Option<String>, families: &[String]) -> bool {
    let has_unsupported_family = family
        .iter()
        .chain(families.iter())
        .map(|family| family.as_str())
        .any(|family| matches!(family, "bert" | "clip"));
    !has_unsupported_family
}

#[cfg(test)]
mod tests {
    use super::{
        OllamaClient, parse_chat_stream_line, parse_error_body, parse_models_response,
        parse_pull_stream_line, parse_version_response,
    };
    use crate::chat::ChatStreamEvent;

    #[test]
    fn ollama_client_rejects_invalid_urls() {
        assert!(OllamaClient::new("file:///tmp/ollama").is_err());
    }

    #[test]
    fn parse_version_reads_version() {
        let version = parse_version_response(r#"{"version":"0.5.1"}"#).unwrap();

        assert_eq!(version.version, "0.5.1");
    }

    #[test]
    fn parse_models_reads_tags_response() {
        let models = parse_models_response(
            r#"{
                "models": [
                    {
                        "name": "llama3.2:latest",
                        "modified_at": "2026-05-11T12:00:00Z",
                        "size": 2019393189,
                        "digest": "sha256:abc",
                        "details": {
                            "family": "llama",
                            "families": ["llama"],
                            "parameter_size": "3.2B",
                            "quantization_level": "Q4_K_M"
                        }
                    }
                ]
            }"#,
        )
        .unwrap();

        assert_eq!(models.len(), 1);
        assert_eq!(models[0].name, "llama3.2:latest");
        assert_eq!(models[0].size_bytes, Some(2019393189));
        assert_eq!(models[0].family.as_deref(), Some("llama"));
        assert!(models[0].supports_chat);
    }

    #[test]
    fn parse_models_marks_embedding_models_as_not_chat_capable() {
        let models = parse_models_response(
            r#"{
                "models": [
                    {
                        "name": "all-minilm:latest",
                        "size": 45960996,
                        "details": {
                            "family": "bert",
                            "families": ["bert"],
                            "parameter_size": "23M",
                            "quantization_level": "F16"
                        }
                    }
                ]
            }"#,
        )
        .unwrap();

        assert!(!models[0].supports_chat);
    }

    #[test]
    fn parse_models_rejects_invalid_json() {
        assert!(parse_models_response("{").is_err());
    }

    #[test]
    fn parse_chat_stream_reads_tokens_and_done() {
        let token = parse_chat_stream_line(
            r#"{"message":{"role":"assistant","content":"Hello"},"done":false}"#,
        )
        .unwrap();
        let done = parse_chat_stream_line(r#"{"done":true}"#).unwrap();

        assert_eq!(token, Some(ChatStreamEvent::Token("Hello".to_string())));
        assert_eq!(done, Some(ChatStreamEvent::Done));
    }

    #[test]
    fn parse_error_body_reads_ollama_error() {
        let message = parse_error_body(r#"{"error":"model does not support chat"}"#).unwrap();

        assert_eq!(message, "model does not support chat");
    }

    #[test]
    fn parse_pull_stream_reads_progress() {
        let progress = parse_pull_stream_line(
            r#"{"status":"downloading","digest":"sha256:abc","total":200,"completed":50}"#,
        )
        .unwrap()
        .unwrap();

        assert_eq!(progress.status, "downloading");
        assert_eq!(progress.digest.as_deref(), Some("sha256:abc"));
        assert_eq!(progress.total_bytes, Some(200));
        assert_eq!(progress.completed_bytes, Some(50));
        assert!(!progress.done);
    }

    #[test]
    fn parse_pull_stream_marks_success_done() {
        let progress = parse_pull_stream_line(r#"{"status":"success"}"#)
            .unwrap()
            .unwrap();

        assert_eq!(progress.status, "success");
        assert!(progress.done);
    }

    #[test]
    fn parse_pull_stream_rejects_missing_status() {
        assert!(parse_pull_stream_line(r#"{"completed":50}"#).is_err());
    }
}
