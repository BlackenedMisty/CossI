// SPDX-License-Identifier: MPL-2.0

mod app;
mod config;
mod db;
mod editor;
mod i18n;
mod jobs;
mod notify;
mod ollama;
mod permissions;
mod rag;
mod roleplay;
mod skills;
mod stt;
mod tab;
mod tools;
mod tree;
mod voice;
mod watcher;

use clap::{Parser, Subcommand};

/// CossI - Cosmic AI coding workbench for local models.
#[derive(Parser, Debug, Clone)]
#[command(name = "cossi", version, about)]
pub struct Args {
    /// Project directory to open.
    pub path: Option<std::path::PathBuf>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Show and focus the running instance.
    Toggle,
    /// Ask the running instance to quit.
    Quit,
    /// List models on every configured lane.
    Lanes,
    /// List the combined chat model picker (GPU + CPU + NAS).
    Models,
    /// Speak text with Kokoro (writes and plays a WAV).
    Say {
        /// Text to speak.
        text: String,
        /// Voice name, e.g. af_heart.
        #[arg(long)]
        voice: Option<String>,
    },
    /// Record from the microphone and print the transcript.
    Listen {
        /// Seconds to record.
        #[arg(default_value_t = 4)]
        seconds: u64,
    },
    /// Transcribe an existing WAV file through the Whisper backend.
    Transcribe {
        /// Path to a 16-bit PCM WAV.
        path: std::path::PathBuf,
    },
    /// Build the retrieval index for a project.
    Index {
        /// Project directory (defaults to the current directory).
        path: Option<std::path::PathBuf>,
    },
    /// Send one prompt to a lane and stream the answer to stdout.
    Ask {
        /// Prompt text.
        prompt: String,
        /// Model name; defaults to the first model on the lane.
        #[arg(long)]
        model: Option<String>,
        /// Lane index: 0 gpu, 1 cpu, 2 nas.
        #[arg(long, default_value_t = 0)]
        lane: usize,
    },
}

impl std::fmt::Display for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Toggle => write!(f, "toggle"),
            Self::Quit => write!(f, "quit"),
            Self::Lanes => write!(f, "lanes"),
            Self::Models => write!(f, "models"),
            Self::Index { .. } => write!(f, "index"),
            Self::Transcribe { .. } => write!(f, "transcribe"),
            Self::Listen { .. } => write!(f, "listen"),
            Self::Say { .. } => write!(f, "say"),
            Self::Ask { .. } => write!(f, "ask"),
        }
    }
}

impl cosmic::app::CosmicFlags for Args {
    type SubCommand = Command;
    type Args = Vec<String>;

    fn action(&self) -> Option<&Self::SubCommand> {
        match &self.command {
            Some(command) => Some(command),
            // Bare `cossi` / `cossi PATH`: forward `path` to a running instance
            // so re-launching on a directory re-selects the project folder.
            None => Some(&Command::Toggle),
        }
    }

    fn args(&self) -> Vec<&str> {
        self.path
            .as_ref()
            .and_then(|path| path.to_str())
            .into_iter()
            .collect()
    }
}

fn main() -> cosmic::iced::Result {
    let args = Args::parse();

    let requested_languages = i18n_embed::DesktopLanguageRequester::requested_languages();
    i18n::init(&requested_languages);

    let config = config::load();

    if let Some(command) = &args.command {
        match command {
            Command::Lanes => {
                let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
                runtime.block_on(async {
                    for (name, endpoint) in [
                        ("gpu", config.gpu_endpoint.clone()),
                        ("cpu", config.cpu_endpoint.clone()),
                        ("nas", config.nas_endpoint.clone()),
                    ] {
                        match ollama::list_models(endpoint.clone()).await {
                            Ok(models) => {
                                println!("{name} {endpoint}: {} models", models.len());
                                for model in models {
                                    let params = model.parameters.unwrap_or_default();
                                    let quant = model.quantization.unwrap_or_default();
                                    println!("  {}  {params} {quant}", model.name);
                                }
                            }
                            Err(why) => println!("{name} {endpoint}: ERROR {why}"),
                        }
                    }
                });
                return Ok(());
            }
            Command::Models => {
                let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
                runtime.block_on(async {
                    let endpoints = [
                        ("GPU", config.gpu_endpoint.clone()),
                        ("CPU", config.cpu_endpoint.clone()),
                        ("NAS", config.nas_endpoint.clone()),
                    ];
                    let mut lanes = Vec::new();
                    for (label, endpoint) in endpoints {
                        match ollama::list_models(endpoint).await {
                            Ok(models) => {
                                println!("{label}: {} models", models.len());
                                lanes.push(models);
                            }
                            Err(why) => {
                                println!("{label}: ERROR {why}");
                                lanes.push(Vec::new());
                            }
                        }
                    }

                    let choices = ollama::build_model_choices(&lanes);
                    println!(
                        "\n{} chat models across all lanes (embeddings hidden):",
                        choices.len()
                    );
                    for choice in choices {
                        println!("  {}", choice.label);
                    }
                });
                return Ok(());
            }
            Command::Say {
                text,
                voice: voice_name,
            } => {
                let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
                let voice_name = voice_name
                    .clone()
                    .unwrap_or_else(|| config.voice_name.clone());
                let path = std::env::temp_dir().join("cossi-say.wav");
                match runtime.block_on(voice::synth_to_file(
                    text.clone(),
                    voice_name.clone(),
                    config.voice_speed,
                    path.clone(),
                )) {
                    Ok(()) => {
                        println!("voice {voice_name} · {}", path.display());
                        let _ = std::process::Command::new("paplay").arg(&path).spawn();
                    }
                    Err(why) => eprintln!("error: {why}"),
                }
                return Ok(());
            }
            Command::Listen { seconds } => {
                let recorder = match stt::Recorder::start() {
                    Ok(recorder) => recorder,
                    Err(why) => {
                        eprintln!("microphone: {why}");
                        return Ok(());
                    }
                };
                println!("recording {seconds}s from the default microphone…");
                std::thread::sleep(std::time::Duration::from_secs(*seconds));
                let rate = recorder.rate();
                let samples = recorder.stop();
                println!("captured {} samples at {rate} Hz", samples.len());
                let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
                match runtime.block_on(stt::transcribe(samples, rate)) {
                    Ok(text) => println!("transcript: {text}"),
                    Err(why) => eprintln!("transcribe failed: {why}"),
                }
                return Ok(());
            }
            Command::Transcribe { path } => {
                let (samples, rate) = match stt::read_wav(path) {
                    Ok(value) => value,
                    Err(why) => {
                        eprintln!("wav: {why}");
                        return Ok(());
                    }
                };
                let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
                match runtime.block_on(stt::transcribe(samples, rate)) {
                    Ok(text) => println!("transcript: {text}"),
                    Err(why) => eprintln!("transcribe failed: {why}"),
                }
                return Ok(());
            }
            Command::Index { path } => {
                let root = path
                    .clone()
                    .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
                let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
                let endpoint = match config.embedding_lane {
                    1 => config.cpu_endpoint.clone(),
                    2 => config.nas_endpoint.clone(),
                    _ => config.gpu_endpoint.clone(),
                };
                let model = if config.embedding_lane == 0 {
                    config
                        .embedding_model
                        .rsplit('/')
                        .next()
                        .unwrap_or(&config.embedding_model)
                        .to_string()
                } else {
                    config.embedding_model.clone()
                };
                println!("embedding via {endpoint} · {model}");
                match runtime.block_on(rag::build(root, endpoint, model, false)) {
                    Ok(index) => println!(
                        "indexed {} chunks, {} dims, {} files",
                        index.chunks.len(),
                        index.dims,
                        index.dir.display()
                    ),
                    Err(why) => eprintln!("error: {why}"),
                }
                return Ok(());
            }
            Command::Ask {
                prompt,
                model,
                lane,
            } => {
                let endpoint = match lane {
                    1 => config.cpu_endpoint.clone(),
                    2 => config.nas_endpoint.clone(),
                    _ => config.gpu_endpoint.clone(),
                };
                let model = match model.clone() {
                    Some(model) => model,
                    None => {
                        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
                        let models = runtime
                            .block_on(ollama::list_models(endpoint.clone()))
                            .expect("failed to list models");
                        ollama::pick_default_model(&models).expect("lane has no models")
                    }
                };
                println!("[{endpoint} · {model}]");
                let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
                if let Err(why) =
                    runtime.block_on(ollama::ask_streaming(endpoint, model, prompt.clone()))
                {
                    eprintln!("error: {why}");
                }
                return Ok(());
            }
            _ => {}
        }
    }

    let theme = config.theme.resolve(&cosmic::theme::system_preference());

    let settings = cosmic::app::Settings::default()
        .client_decorations(true)
        .size(cosmic::iced::Size::new(1440.0, 900.0))
        .size_limits(
            cosmic::iced::Limits::NONE
                .min_width(900.0)
                .min_height(560.0),
        )
        .default_text_size(14.0)
        .scale_factor(1.0)
        .theme(theme)
        .exit_on_close(false);

    cosmic::app::run_single_instance::<app::AppModel>(settings, args)
}
