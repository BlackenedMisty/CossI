// SPDX-License-Identifier: MPL-2.0

//! Ollama transport: model discovery and streaming chat over native `/api/chat`.

use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolFunction {
    pub name: String,
    #[serde(default)]
    pub arguments: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolCall {
    pub function: ToolFunction,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChatMessage {
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".into(),
            content: content.into(),
            tool_calls: None,
            tool_name: None,
        }
    }

    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".into(),
            content: content.into(),
            tool_calls: None,
            tool_name: None,
        }
    }

    pub fn assistant_tool_calls(calls: Vec<ToolCall>) -> Self {
        Self {
            role: "assistant".into(),
            content: String::new(),
            tool_calls: Some(calls),
            tool_name: None,
        }
    }

    pub fn tool_result(name: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: "tool".into(),
            content: content.into(),
            tool_calls: None,
            tool_name: Some(name.into()),
        }
    }
}

#[derive(Debug)]
pub struct ChatRequest {
    pub endpoint: String,
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub context_size: u32,
    pub temperature: f32,
    pub top_p: f32,
    pub tools: Vec<serde_json::Value>,
}

#[derive(Debug)]
pub enum Event {
    Ready(mpsc::Sender<ChatRequest>),
    Delta(String),
    ToolCalls(Vec<ToolCall>),
    Done,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteModel {
    pub name: String,
    pub parameters: Option<String>,
    pub quantization: Option<String>,
    pub size: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct ModelChoice {
    pub lane: usize,
    pub name: String,
    pub label: String,
}

#[derive(Deserialize)]
struct TagsResponse {
    models: Vec<TagModel>,
}

#[derive(Deserialize)]
struct TagModel {
    name: String,
    size: Option<u64>,
    #[serde(default)]
    details: TagDetails,
}

#[derive(Deserialize, Default)]
struct TagDetails {
    parameter_size: Option<String>,
    quantization_level: Option<String>,
}

/// List the models available on a lane.
pub async fn list_models(endpoint: String) -> Result<Vec<RemoteModel>, String> {
    let url = format!("{}/api/tags", endpoint.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|why| why.to_string())?;

    let response = client
        .get(url)
        .send()
        .await
        .map_err(|why| format!("{why}"))?;

    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(format!("lane returned HTTP {status}: {text}"));
    }

    let tags: TagsResponse = response.json().await.map_err(|why| why.to_string())?;
    let mut models: Vec<RemoteModel> = tags
        .models
        .into_iter()
        .map(|model| RemoteModel {
            name: model.name,
            parameters: model.details.parameter_size,
            quantization: model.details.quantization_level,
            size: model.size,
        })
        .collect();
    models.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(models)
}

/// Choose a sensible chat model, preferring instruction-tuned coding models
/// over roleplay or embedding models that happen to sort first.
/// Lane label used in pickers and CLI output.
pub fn lane_label(lane: usize) -> &'static str {
    match lane {
        1 => "CPU",
        2 => "NAS",
        _ => "GPU",
    }
}

/// Strip store prefixes such as `nas:5001/models/` from a model tag.
pub fn short_model_name(name: &str) -> &str {
    name.rsplit_once("models/")
        .map(|(_, short)| short)
        .unwrap_or(name)
}

/// One combined list across GPU, CPU and NAS. Native tags win over prefixed
/// aliases, duplicates inside a lane collapse, and embedding-only models stay
/// out of the chat picker.
pub fn build_model_choices(lane_models: &[Vec<RemoteModel>]) -> Vec<ModelChoice> {
    let mut choices = Vec::new();
    for (lane, models) in lane_models.iter().enumerate() {
        let mut ordered: Vec<&RemoteModel> = models.iter().collect();
        ordered.sort_by(|a, b| {
            a.name
                .contains("models/")
                .cmp(&b.name.contains("models/"))
                .then(a.name.len().cmp(&b.name.len()))
                .then(a.name.cmp(&b.name))
        });

        let mut seen: Vec<String> = Vec::new();
        for model in ordered {
            let short = short_model_name(&model.name);
            if short.to_lowercase().contains("embed") {
                continue;
            }
            if seen.iter().any(|name| name == short) {
                continue;
            }
            seen.push(short.to_string());
            choices.push(ModelChoice {
                lane,
                name: model.name.clone(),
                label: format!("{short} · {}", lane_label(lane)),
            });
        }
    }

    choices.sort_by(|a, b| {
        a.label
            .to_lowercase()
            .cmp(&b.label.to_lowercase())
            .then(a.lane.cmp(&b.lane))
    });
    choices
}

pub fn pick_default_model(models: &[RemoteModel]) -> Option<String> {
    const PREFERRED: [&str; 6] = [
        "qwen3.5:4b",
        "qwen3.5",
        "qwen2.5-coder",
        "gemma4-128k",
        "deepseek",
        "gemma4",
    ];
    const AVOID: [&str; 5] = ["embed", "nsfw", "roleplay", "rp", "alice"];

    for wanted in PREFERRED {
        if let Some(model) = models.iter().find(|model| {
            model.name.contains(wanted)
                && !AVOID
                    .iter()
                    .any(|avoid| model.name.to_lowercase().contains(avoid))
        }) {
            return Some(model.name.clone());
        }
    }

    models
        .iter()
        .find(|model| {
            !AVOID
                .iter()
                .any(|avoid| model.name.to_lowercase().contains(avoid))
        })
        .or_else(|| models.first())
        .map(|model| model.name.clone())
}

impl fmt::Display for RemoteModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.name)
    }
}

/// A long-lived chat service. The UI receives `Event::Ready` with a request
/// sender, then every reply arrives as `Delta` events until `Done`.
pub fn service() -> impl futures::Stream<Item = Event> + Send + 'static {
    cosmic::iced::stream::channel(
        64,
        |mut output: futures::channel::mpsc::Sender<Event>| async move {
            let (tx, mut rx) = mpsc::channel::<ChatRequest>(8);
            if output.send(Event::Ready(tx)).await.is_err() {
                return;
            }

            let client = reqwest::Client::new();

            while let Some(request) = rx.recv().await {
                let mut body = serde_json::json!({
                    "model": request.model,
                    "messages": request.messages,
                    "stream": true,
                    "think": false,
                    "options": {
                        "num_ctx": request.context_size,
                        "temperature": request.temperature,
                        "top_p": request.top_p,
                    },
                });
                if !request.tools.is_empty() {
                    body["tools"] = serde_json::Value::Array(request.tools);
                }

                let url = format!("{}/api/chat", request.endpoint.trim_end_matches('/'));

                let response = match client.post(url).json(&body).send().await {
                    Ok(response) => response,
                    Err(why) => {
                        let _ = output.send(Event::Error(why.to_string())).await;
                        continue;
                    }
                };

                if !response.status().is_success() {
                    let status = response.status();
                    let text = response.text().await.unwrap_or_default();
                    let _ = output
                        .send(Event::Error(format!("HTTP {status}: {text}")))
                        .await;
                    continue;
                }

                let mut stream = response.bytes_stream();
                let mut buffer = String::new();

                while let Some(chunk) = stream.next().await {
                    let bytes = match chunk {
                        Ok(bytes) => bytes,
                        Err(why) => {
                            let _ = output
                                .send(Event::Error(format!("stream interrupted: {why}")))
                                .await;
                            break;
                        }
                    };
                    buffer.push_str(&String::from_utf8_lossy(&bytes));

                    while let Some(position) = buffer.find('\n') {
                        let line: String = buffer.drain(..=position).collect();
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                            continue;
                        };

                        if let Some(error) = value.get("error").and_then(|error| error.as_str()) {
                            let _ = output.send(Event::Error(error.to_string())).await;
                            continue;
                        }

                        if let Some(calls) = value
                            .get("message")
                            .and_then(|message| message.get("tool_calls"))
                            .and_then(|calls| {
                                serde_json::from_value::<Vec<ToolCall>>(calls.clone()).ok()
                            })
                        {
                            let _ = output.send(Event::ToolCalls(calls)).await;
                        }

                        if let Some(delta) = value
                            .get("message")
                            .and_then(|message| message.get("content"))
                            .and_then(|content| content.as_str())
                            && !delta.is_empty()
                        {
                            let _ = output.send(Event::Delta(delta.to_string())).await;
                        }

                        if value
                            .get("done")
                            .and_then(|done| done.as_bool())
                            .unwrap_or(false)
                        {
                            let _ = output.send(Event::Done).await;
                        }
                    }
                }
            }
        },
    )
}

/// Headless helper used by `cossi ask` so the transport can be verified
/// without the GUI.
pub async fn ask_streaming(endpoint: String, model: String, prompt: String) -> Result<(), String> {
    let client = reqwest::Client::new();
    let body = serde_json::json!({
        "model": model,
        "messages": [ChatMessage::user(prompt)],
        "stream": true,
        "think": false,
    });

    let response = client
        .post(format!("{}/api/chat", endpoint.trim_end_matches('/')))
        .json(&body)
        .send()
        .await
        .map_err(|why| why.to_string())?;

    if !response.status().is_success() {
        return Err(format!(
            "HTTP {}: {}",
            response.status(),
            response.text().await.unwrap_or_default()
        ));
    }

    let mut stream = response.bytes_stream();
    let mut buffer = String::new();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|why| why.to_string())?;
        buffer.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(position) = buffer.find('\n') {
            let line: String = buffer.drain(..=position).collect();
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if let Some(delta) = value
                .get("message")
                .and_then(|message| message.get("content"))
                .and_then(|content| content.as_str())
            {
                print!("{delta}");
                use std::io::Write;
                let _ = std::io::stdout().flush();
            }
        }
    }
    println!();
    Ok(())
}

#[derive(Clone, Debug)]
pub struct RunningModel {
    pub name: String,
    pub size_vram: u64,
    pub expires_at: String,
}

pub async fn ps(endpoint: String) -> Result<Vec<RunningModel>, String> {
    let url = format!("{}/api/ps", endpoint.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|why| why.to_string())?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|why| why.to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(format!("lane returned HTTP {status}: {text}"));
    }
    let value: serde_json::Value = response.json().await.map_err(|why| why.to_string())?;
    let models = value
        .get("models")
        .and_then(|value| value.as_array())
        .map(|models| {
            models
                .iter()
                .filter_map(|model| {
                    Some(RunningModel {
                        name: model.get("name")?.as_str()?.to_string(),
                        size_vram: model.get("size_vram").and_then(|v| v.as_u64()).unwrap_or(0),
                        expires_at: model
                            .get("expires_at")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(models)
}

pub async fn unload(endpoint: String, model: String) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|why| why.to_string())?;
    client
        .post(format!("{}/api/generate", endpoint.trim_end_matches('/')))
        .json(&serde_json::json!({ "model": model, "keep_alive": 0 }))
        .send()
        .await
        .map_err(|why| why.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(name: &str) -> RemoteModel {
        RemoteModel {
            name: name.into(),
            parameters: None,
            quantization: None,
            size: None,
        }
    }

    #[test]
    fn combines_lanes_dedupes_and_hides_embeddings() {
        let lanes = vec![
            vec![
                model("nas:5001/models/qwen3.5:4b"),
                model("qwen3.5:4b"),
                model("qwen3-embedding:0.6b"),
                model("nomic-embed-text:latest"),
            ],
            vec![
                model("10.0.0.10:5001/models/alice:latest"),
                model("nas:5001/models/alice:latest"),
                model("nas:5001/models/qwen2.5-coder:14b"),
            ],
            vec![
                model("nas:5001/models/qwen2.5-coder:14b"),
                model("nas:5001/models/gemma4:latest"),
            ],
        ];

        let choices = build_model_choices(&lanes);
        let labels: Vec<&str> = choices.iter().map(|choice| choice.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "alice:latest · CPU",
                "gemma4:latest · NAS",
                "qwen2.5-coder:14b · CPU",
                "qwen2.5-coder:14b · NAS",
                "qwen3.5:4b · GPU",
            ]
        );

        // Native tags are preferred over store-prefixed aliases.
        assert!(
            choices
                .iter()
                .any(|choice| choice.lane == 0 && choice.name == "qwen3.5:4b")
        );
        let alice = choices
            .iter()
            .find(|choice| choice.lane == 1)
            .expect("cpu alice");
        assert_eq!(alice.name, "nas:5001/models/alice:latest");
    }
}
