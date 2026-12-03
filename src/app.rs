// SPDX-License-Identifier: MPL-2.0

//! CossI application shell: explorer, editor, chat dock and settings.

use crate::config::{
    self, CloseAction, Config, LeftView, NotifyPolicy, SYNTAX_THEMES, ThemeChoice,
};
use crate::db::{Assistant, Db, project_key};
use crate::editor::{self, EditorState};
use crate::jobs::{JobKind, Jobs};
use crate::notify;
use crate::ollama::{self, ChatMessage, ChatRequest, RemoteModel, RunningModel, ToolCall};
use crate::permissions::{self, Policy as PermPolicy};
use crate::rag;
use crate::roleplay::{self, Role as RoleplayRole, RoleplayState, Turn as RoleplayTurn};
use crate::stt;
use crate::tab::{self, Tab};
use crate::tools;
use crate::tree::Tree;
use crate::voice;
use crate::watcher::{self, FsWatcher};
use cosmic::app::context_drawer;
use cosmic::cosmic_config::CosmicConfigEntry;
use cosmic::iced::{Alignment, Length, Subscription, window};
use cosmic::prelude::*;
use cosmic::widget::{self, Toast, about::About, icon, toaster};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const APP_ICON: &[u8] =
    include_bytes!("../resources/icons/hicolor/scalable/apps/dev.nicky.CossI.svg");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const COMPOSER_ID: &str = "cossi-composer";
const CHAT_SCROLL_ID: &str = "cossi-chat-scroll";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelHealth {
    Unknown,
    Offline,
    Warm,
    Ready,
}

pub struct AppModel {
    core: cosmic::Core,
    about: About,
    context_page: ContextPage,
    config: Config,
    cfg_handle: Option<cosmic::cosmic_config::Config>,
    toasts: toaster::Toasts<Message>,
    jobs: Jobs,
    focused: bool,
    left_open: bool,
    right_open: bool,
    left_width: f32,
    editor_width: f32,
    left_view: LeftView,
    project: Option<PathBuf>,
    tree: Option<Tree>,
    git: HashMap<PathBuf, String>,
    watcher: Option<FsWatcher>,
    tabs: Vec<Tab>,
    active: Option<usize>,
    pending_close: Option<PendingClose>,
    open_select: Option<Select>,
    open_menu: Option<MenuId>,
    composer: String,
    db: Option<Db>,
    project_files: Vec<PathBuf>,
    attached: Vec<PathBuf>,
    attached_selection: Option<(String, String)>,
    mention: Option<(usize, String)>,
    mention_sel: usize,
    resizing: Option<Side>,
    window_width: f32,
    window_height: f32,
    chat_tx: Option<mpsc::Sender<ChatRequest>>,
    messages: Vec<DisplayMessage>,
    lane_models: Vec<Vec<RemoteModel>>,
    chat_lane: usize,
    chat_model: Option<String>,
    streaming: bool,
    chat_error: Option<String>,
    wire: Vec<ChatMessage>,
    tool_rounds: u8,
    tools_enabled: bool,
    pending_tools: Option<PendingTools>,
    pending_approval: Option<Approval>,
    editor_dialog: Option<EditorDialog>,
    editor_state: EditorState,
    explorer_dialog: Option<ExplorerDialog>,
    runtime: Vec<(usize, RunningModel)>,
    kill_at: HashMap<String, Instant>,
    pending_kill: Option<(usize, Vec<String>)>,
    runtime_tick: u8,
    assistants: Vec<Assistant>,
    active_assistant: Option<String>,
    editing_assistant: Option<Assistant>,
    allow_writes: bool,
    cursor: (usize, usize),
    rag: Option<rag::RagIndex>,
    knowledge: Option<rag::RagIndex>,
    last_action_tool: Option<String>,
    roleplay: RoleplayState,
    roleplay_tx: Option<mpsc::Sender<ChatRequest>>,
    index_job: Option<u64>,
    speaking: Option<std::process::Child>,
    tts_busy: bool,
    recording: bool,
    recorder: Option<stt::Recorder>,
    editor_hovered: bool,
    last_file_click: Option<(PathBuf, Instant)>,
    pending_file_click: Option<(PathBuf, u64)>,
    file_click_seq: u64,
    chat_follow: bool,
    chat_snapped: bool,
    mode: crate::skills::AppMode,
    permissions: permissions::Permissions,
    policy_store: permissions::Store,
    permissions_error: Option<String>,
    config_error: Option<String>,
    db_error: Option<String>,
    read_allow: HashMap<String, HashSet<PathBuf>>,
    attached_allow: HashSet<PathBuf>,
    model_health: ModelHealth,
    health_inflight: bool,
    selftest: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    Tool,
}

pub struct DisplayMessage {
    pub role: Role,
    pub content: String,
    pub items: Vec<cosmic::widget::markdown::Item>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    Theme,
    Assistant,
    AssistantLane,
    AssistantTools,
    AssistantVoiceName,
    EmbeddingLane,
    Voice,
    Syntax,
    CloseAction,
    Policy,
    Model,
    Mode,
    AssistantFallbackLane,
    RoleplayCharacter,
}

struct PendingTools {
    calls: Vec<ToolCall>,
    results: Vec<(String, String)>,
    index: usize,
}

enum ExplorerDialog {
    NewFile { name: String },
    NewFolder { name: String },
    Rename { from: PathBuf, name: String },
    Delete { path: PathBuf },
}

enum Approval {
    Write(tools::WritePlan),
    Action(tools::ActionPlan),
    Read(tools::ReadPlan),
}

enum EditorDialog {
    GoToLine {
        input: String,
    },
    Find {
        find: String,
        replace: String,
        status: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingClose {
    Tab(usize),
    QuitAll,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct TabsFile {
    paths: Vec<String>,
    active: usize,
}

#[derive(Debug, Clone)]
pub enum Message {
    SetMode(crate::skills::AppMode),
    OpenRoleplay,
    RoleplayReady(mpsc::Sender<ChatRequest>),
    RoleplayPick(usize),
    RoleplayComposer(String),
    RoleplayEmotion(usize, bool),
    RoleplayIntensity(usize, u8),
    RoleplayReset,
    RoleplaySend,
    RoleplayDelta(String),
    RoleplayDone,
    RoleplayError(String),
    AddCommand(String),
    AssistantFallbackLane(Option<usize>),
    UnloadAssistant,
    BuildKnowledge,
    RunSystemCheck,
    WebCrawlDone(String),
    KnowledgeBuilt(Result<rag::RagIndex, String>),
    SetProject(std::path::PathBuf),
    ToggleExplorer,
    SetLeftView(LeftView),
    ToggleChat,
    OpenSettings,
    OpenAbout,
    OpenPermissions,
    EditPermissions(bool),
    ReloadPermissions,
    ResetPermissions,
    CloseContext,
    SetTheme(usize),
    SetUiScale(f32),
    SetCloseAction(usize),
    SetNotifyPolicy(usize),
    ToggleNotifyAi(bool),
    ToggleNotifyJobs(bool),
    SetEditorFont(f32),
    SetChatFont(f32),
    SetSyntaxTheme(usize),
    TestNotification,
    TestJobDone,
    ToastClosed(toaster::ToastId),
    WindowFocus(bool),
    ToggleDir(PathBuf),
    OpenFile(PathBuf),
    FileClicked(PathBuf),
    FileClickSettled(PathBuf, u64),
    ReloadProject,
    SelectAll,
    CloseTab,
    NextTab,
    PrevTab,
    DialogSave,
    DialogDiscard,
    DialogCancel,
    ToggleSelect(Select),
    PickSelect(usize),
    ToggleMenu(MenuId),
    PickMention(usize),
    MentionAccept,
    MentionCancel,
    AttachSelection,
    RemoveAttach(usize),
    ClearSelection,
    NewChat,
    CloseMenu,
    MenuSelect(MenuAction),
    SaveDoc,
    CloseDoc(usize),
    ActivateDoc(usize),
    PollWatcher,
    GitStatus(HashMap<PathBuf, String>),
    ComposerChanged(String),
    SendChat,
    ChatReady(mpsc::Sender<ChatRequest>),
    ChatDelta(String),
    ChatScrolled(f32),
    JumpToLatest,
    ChatToolCalls(Vec<ToolCall>),
    ToggleTools,
    ApprovePending,
    OpenGoToLine,
    EditorKey(cosmic::iced::keyboard::Event),
    EditorWheel(i32),
    EditorClick(usize),
    EditorEnter,
    EditorLeave,
    EditorHover(usize, f32, f32),
    FocusEditor,
    FocusComposer,
    FetchRuntime,
    PollHealth,
    HealthLoaded(usize, bool, bool),
    ImageZoom(f32),
    OpenNewFile,
    OpenNewFolder,
    OpenRename,
    OpenDelete,
    ExplorerNameChanged(String),
    ExplorerConfirm,
    ExplorerCancel,
    ImageFit,
    NewAssistant,
    EditAssistant(String),
    DeleteAssistant(String),
    UseAssistant(String),
    AssistantName(String),
    AssistantModel(String),
    AssistantPrompt(String),
    AssistantSkills(String),
    AssistantLane(usize),
    AssistantTools(usize),
    AssistantVoice(bool),
    AssistantVoiceName(usize),
    AssistantTemp(f32),
    AssistantCtx(f32),
    AssistantSave,
    AssistantCancel,
    RuntimeLoaded(Vec<(usize, RunningModel)>),
    UnloadModel(usize, String),
    MarkKill(usize, String),
    ConfirmKill,
    CancelKill,
    OpenFind,
    DialogGoToChanged(String),
    DialogFindChanged(String),
    DialogReplaceChanged(String),
    DialogGoToSubmit,
    DialogReplaceAll,
    DialogReplaceOne,
    DialogEditorClose,
    DenyPending,
    ActionDone(String),
    SetEmbeddingLane(usize),
    ToggleAutoSpeak(bool),
    SetVoiceSpeed(f32),
    SpeakLast,
    StopSpeaking,
    TtsReady(Result<PathBuf, String>),
    TestVoice,
    Transcribed(Result<String, String>),
    IndexProject,
    RagBuilt(Result<rag::RagIndex, String>),
    ChatDone,
    ChatError(String),
    FetchModels,
    ModelsLoaded(usize, Result<Vec<RemoteModel>, String>),
    SetModel(usize),
    MicPressed,
    HideToBackground,
    OpenLink(String),
    BeginResize(Side),
    Resizing(f32),
    EndResize,
    ResetWidth(Side),
    Quit,
    Noop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Save,
    SelectAll,
    CloseTab,
    Files,
    EditorPane,
    ToggleChat,
    Permissions,
    ThemeSystem,
    ThemeDark,
    ThemeLight,
    Settings,
    IndexProject,
    FindReplace,
    GoToLine,
    About,
    Repository,
    Quit,
}

impl MenuAction {
    fn to_message(self) -> Message {
        match self {
            Self::Save => Message::SaveDoc,
            Self::SelectAll => Message::SelectAll,
            Self::CloseTab => Message::CloseTab,
            Self::Files => Message::SetLeftView(LeftView::Files),
            Self::EditorPane => Message::SetLeftView(LeftView::Editor),
            Self::ToggleChat => Message::ToggleChat,
            Self::Permissions => Message::OpenPermissions,
            Self::ThemeSystem => Message::SetTheme(0),
            Self::ThemeDark => Message::SetTheme(1),
            Self::ThemeLight => Message::SetTheme(2),
            Self::Settings => Message::OpenSettings,
            Self::IndexProject => Message::IndexProject,
            Self::FindReplace => Message::OpenFind,
            Self::GoToLine => Message::OpenGoToLine,
            Self::About => Message::OpenAbout,
            Self::Repository => Message::OpenLink(REPOSITORY.to_string()),
            Self::Quit => Message::Quit,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuId {
    File,
    Edit,
    Assistants,
    Models,
    Knowledge,
    Mode,
    View,
    Help,
}

enum MenuEntry {
    Action(&'static str, MenuAction),
    Dynamic(String, Message),
    Info(String),
    Divider,
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub enum ContextPage {
    #[default]
    Settings,
    About,
    Permissions,
    Roleplay,
}

impl cosmic::Application for AppModel {
    type Executor = cosmic::executor::Default;
    type Flags = crate::Args;
    type Message = Message;

    const APP_ID: &'static str = config::APP_ID;

    fn core(&self) -> &cosmic::Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut cosmic::Core {
        &mut self.core
    }

    fn init(
        mut core: cosmic::Core,
        flags: Self::Flags,
    ) -> (Self, Task<cosmic::Action<Self::Message>>) {
        core.set_header_title(String::new());
        core.set_show_context(false);

        let (config, config_error) = config::load_with_errors();
        let cfg_handle = config::handle();

        // Project root precedence: explicit `cossi PATH`, then the directory
        // you launched from (cwd), then the saved `last_project`. So opening
        // the app on a directory makes THAT directory the project folder.
        let project = flags
            .path
            .clone()
            .filter(|path| path.is_dir())
            .or_else(|| std::env::current_dir().ok().filter(|path| path.is_dir()))
            .or_else(|| {
                let last = PathBuf::from(&config.last_project);
                last.is_dir().then_some(last)
            })
            .map(|path| path.canonicalize().unwrap_or(path));

        let tree = project.as_ref().map(|root| Tree::load(root.clone()));
        let watcher = project
            .as_ref()
            .and_then(|root| watcher::spawn(root.clone()));

        let about = About::default()
            .name("CossI")
            .icon(widget::icon::from_svg_bytes(APP_ICON))
            .version(env!("CARGO_PKG_VERSION"))
            .links([("Repository".to_string(), REPOSITORY.to_string())])
            .license("MPL-2.0");

        let left_open = config.left_open;
        let right_open = config.right_open;
        let left_width = config.left_width;
        let editor_width = config.editor_width;
        let left_view = config.left_view;
        let chat_lane = config.chat_lane.min(2);
        let chat_model = if config.chat_model.is_empty() {
            None
        } else {
            Some(config.chat_model.clone())
        };

        let policy_store = permissions::Store::load(project.as_deref());
        let permissions_error = policy_store.error.clone();
        let permissions = if permissions_error.is_some() {
            permissions::Permissions::safe_defaults()
        } else {
            policy_store.effective(None)
        };

        let mode = config.mode;
        let app = Self {
            core,
            about,
            context_page: ContextPage::default(),
            config,
            cfg_handle,
            toasts: toaster::Toasts::new(Message::ToastClosed),
            jobs: Jobs::new(),
            focused: true,
            left_open,
            right_open,
            left_width,
            editor_width,
            left_view,
            project: project.clone(),
            tree,
            git: HashMap::new(),
            watcher,
            tabs: Vec::new(),
            active: None,
            pending_close: None,
            open_select: None,
            open_menu: None,
            composer: String::new(),
            db: None,
            project_files: Vec::new(),
            attached: Vec::new(),
            attached_selection: None,
            mention: None,
            mention_sel: 0,
            resizing: None,
            window_width: 1440.0,
            window_height: 900.0,
            chat_tx: None,
            messages: Vec::new(),
            lane_models: vec![Vec::new(), Vec::new(), Vec::new()],
            chat_lane,
            chat_model,
            streaming: false,
            chat_error: None,
            wire: Vec::new(),
            tool_rounds: 0,
            tools_enabled: true,
            pending_tools: None,
            pending_approval: None,
            editor_dialog: None,
            editor_state: EditorState::default(),
            explorer_dialog: None,
            runtime: Vec::new(),
            kill_at: HashMap::new(),
            pending_kill: None,
            runtime_tick: 0,
            assistants: Vec::new(),
            active_assistant: None,
            editing_assistant: None,
            allow_writes: true,
            cursor: (1, 1),
            rag: None,
            knowledge: None,
            last_action_tool: None,
            roleplay: RoleplayState::default(),
            roleplay_tx: None,
            index_job: None,
            speaking: None,
            tts_busy: false,
            recording: false,
            recorder: None,
            editor_hovered: false,
            last_file_click: None,
            pending_file_click: None,
            file_click_seq: 0,
            chat_follow: true,
            chat_snapped: false,
            permissions,
            policy_store,
            mode,
            permissions_error,
            config_error,
            db_error: None,
            read_allow: HashMap::new(),
            attached_allow: HashSet::new(),
            model_health: ModelHealth::Unknown,
            health_inflight: false,
            selftest: std::env::var("COSSI_SELFTEST").is_ok(),
        };

        let mut app = app;
        match Db::open_result() {
            Ok(db) => app.db = Some(db),
            Err(why) => {
                eprintln!("{why}");
                app.db = None;
                app.db_error = Some(why);
            }
        }
        if let Some(db) = &app.db {
            app.assistants = db.assistants();
            if app.assistants.is_empty() {
                let default = Assistant {
                    id: "cossi".into(),
                    name: "CossI".into(),
                    model: if app.config.chat_model.is_empty() {
                        "qwen3.5:4b".into()
                    } else {
                        app.config.chat_model.clone()
                    },
                    lane: app.config.chat_lane.min(2),
                    num_ctx: 32768,
                    temperature: 0.8,
                    top_p: 0.9,
                    system_prompt: String::new(),
                    skills: String::new(),
                    tools: "write".into(),
                    voice: app.config.auto_speak,
                    kokoro_voice: app.config.voice_name.clone(),
                    fallback_lane: None,
                    model_locked: true,
                    knowledge_paths: Vec::new(),
                    init_files: Vec::new(),
                };
                db.save_assistant(&default);
                app.assistants.push(default);
            }
        }
        if let Some(root) = app.project.clone() {
            let key = project_key(&root);
            app.project_files = collect_files(&root);
            app.rag = rag::load(&root);
            if let Some(db) = &app.db {
                db.touch_project(&key);
                for (role, content) in db.messages(&key) {
                    app.messages.push(DisplayMessage {
                        role: if role == "user" {
                            Role::User
                        } else {
                            Role::Assistant
                        },
                        items: cosmic::widget::markdown::parse(&content).collect(),
                        content,
                    });
                }
            }
        }
        let saved = load_tabs_file();
        for path in saved.paths {
            let path = PathBuf::from(path);
            if path.is_file()
                && let Ok(tab) = tab::load(&path)
            {
                app.tabs.push(tab);
            }
        }
        if !app.tabs.is_empty() {
            app.active = Some(saved.active.min(app.tabs.len() - 1));
        }

        let mut tasks = Vec::new();
        if app.config.theme != ThemeChoice::System {
            let theme = app.config.theme.resolve(app.core.system_theme());
            tasks.push(cosmic::command::set_theme::<Message>(theme));
        }
        tasks.push(app.fetch_all_models());
        tasks.push(app.update(Message::PollHealth));

        if let Some(root) = project {
            tasks.push(
                Task::perform(watcher::git_status(root), Message::GitStatus)
                    .map(cosmic::Action::App),
            );
        }

        (app, Task::batch(tasks))
    }

    fn context_drawer(&self) -> Option<context_drawer::ContextDrawer<'_, Self::Message>> {
        if !self.core.window.show_context {
            return None;
        }

        Some(match self.context_page {
            ContextPage::About => context_drawer::about(
                &self.about,
                |url| Message::OpenLink(url.to_string()),
                Message::CloseContext,
            ),
            ContextPage::Settings => context_drawer::context_drawer(
                widget::column::with_capacity(2)
                    .spacing(10)
                    .push(widget::text::title3("Settings").size(self.fs(20.0)))
                    .push(widget::scrollable(self.settings_view())),
                Message::CloseContext,
            ),
            ContextPage::Permissions => context_drawer::context_drawer(
                widget::column::with_capacity(2)
                    .spacing(10)
                    .push(widget::text::title3("Permissions").size(self.fs(20.0)))
                    .push(widget::scrollable(self.permissions_view())),
                Message::CloseContext,
            ),
            ContextPage::Roleplay => context_drawer::context_drawer(
                widget::column::with_capacity(2)
                    .spacing(10)
                    .push(widget::text::title3("Roleplay").size(self.fs(20.0)))
                    .push(widget::scrollable(self.roleplay_view())),
                Message::CloseContext,
            ),
        })
    }

    fn dialog(&self) -> Option<Element<'_, Self::Message>> {
        if let Some(dialog) = &self.explorer_dialog {
            return Some(match dialog {
                ExplorerDialog::NewFile { name } => widget::dialog()
                    .title("New file")
                    .body("Name, relative to the selected folder")
                    .control(
                        widget::text_input("filename", name)
                            .on_input(Message::ExplorerNameChanged)
                            .on_submit(|_| Message::ExplorerConfirm)
                            .size(self.fs(14.0))
                            .width(Length::Fixed(260.0)),
                    )
                    .primary_action(
                        widget::button::suggested("Create").on_press(Message::ExplorerConfirm),
                    )
                    .tertiary_action(
                        widget::button::standard("Cancel").on_press(Message::ExplorerCancel),
                    )
                    .into(),
                ExplorerDialog::NewFolder { name } => widget::dialog()
                    .title("New folder")
                    .body("Name, relative to the selected folder")
                    .control(
                        widget::text_input("folder name", name)
                            .on_input(Message::ExplorerNameChanged)
                            .on_submit(|_| Message::ExplorerConfirm)
                            .size(self.fs(14.0))
                            .width(Length::Fixed(260.0)),
                    )
                    .primary_action(
                        widget::button::suggested("Create").on_press(Message::ExplorerConfirm),
                    )
                    .tertiary_action(
                        widget::button::standard("Cancel").on_press(Message::ExplorerCancel),
                    )
                    .into(),
                ExplorerDialog::Rename { name, .. } => widget::dialog()
                    .title("Rename")
                    .body("New name")
                    .control(
                        widget::text_input("name", name)
                            .on_input(Message::ExplorerNameChanged)
                            .on_submit(|_| Message::ExplorerConfirm)
                            .size(self.fs(14.0))
                            .width(Length::Fixed(260.0)),
                    )
                    .primary_action(
                        widget::button::suggested("Rename").on_press(Message::ExplorerConfirm),
                    )
                    .tertiary_action(
                        widget::button::standard("Cancel").on_press(Message::ExplorerCancel),
                    )
                    .into(),
                ExplorerDialog::Delete { path } => widget::dialog()
                    .title("Delete permanently?")
                    .body(format!(
                        "{} will be removed from disk. This cannot be undone.",
                        path.display()
                    ))
                    .primary_action(
                        widget::button::destructive("Delete").on_press(Message::ExplorerConfirm),
                    )
                    .tertiary_action(
                        widget::button::standard("Cancel").on_press(Message::ExplorerCancel),
                    )
                    .into(),
            });
        }

        if let Some((lane, names)) = &self.pending_kill {
            let container = match lane {
                0 => "docker-gpu",
                1 => "docker-cpu",
                _ => "the NAS lane",
            };
            return Some(
                widget::dialog()
                    .title(format!("Kill models on {container}?"))
                    .body(format!(
                        "{} still loaded after 5 minutes: {}. Restarting the lane drops every model on it.",
                        names.len(),
                        names.join(", ")
                    ))
                    .primary_action(
                        widget::button::destructive("Restart lane")
                            .on_press(Message::ConfirmKill),
                    )
                    .tertiary_action(
                        widget::button::standard("Keep running")
                            .on_press(Message::CancelKill),
                    )
                    .into(),
            );
        }

        if let Some(dialog) = &self.editor_dialog {
            return Some(match dialog {
                EditorDialog::GoToLine { input } => widget::dialog()
                    .title("Go to line")
                    .body("Line number")
                    .control(
                        widget::text_input("e.g. 120", input)
                            .on_input(Message::DialogGoToChanged)
                            .on_submit(|_| Message::DialogGoToSubmit)
                            .size(self.fs(14.0)),
                    )
                    .primary_action(
                        widget::button::suggested("Go").on_press(Message::DialogGoToSubmit),
                    )
                    .tertiary_action(
                        widget::button::standard("Cancel").on_press(Message::DialogEditorClose),
                    )
                    .into(),
                EditorDialog::Find {
                    find,
                    replace,
                    status,
                } => {
                    let mut body = widget::column::with_capacity(3).spacing(8);
                    body = body
                        .push(
                            widget::text_input("Find", find)
                                .on_input(Message::DialogFindChanged)
                                .size(self.fs(14.0)),
                        )
                        .push(
                            widget::text_input("Replace with", replace)
                                .on_input(Message::DialogReplaceChanged)
                                .size(self.fs(14.0)),
                        );
                    if let Some(status) = status {
                        body = body.push(widget::text::caption(status.clone()).size(self.fs(12.0)));
                    }
                    widget::dialog()
                        .title("Find and replace")
                        .control(body)
                        .primary_action(
                            widget::button::suggested("Replace all")
                                .on_press(Message::DialogReplaceAll),
                        )
                        .secondary_action(
                            widget::button::standard("Replace one")
                                .on_press(Message::DialogReplaceOne),
                        )
                        .tertiary_action(
                            widget::button::standard("Close").on_press(Message::DialogEditorClose),
                        )
                        .into()
                }
            });
        }

        if let Some(approval) = &self.pending_approval {
            return Some(match approval {
                Approval::Write(plan) => {
                    let name = plan
                        .path
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let diff: String = plan.diff.lines().take(220).collect::<Vec<_>>().join("\n");
                    let body = if plan.reason.is_empty() {
                        "The model proposes this change. Nothing is written until you approve."
                            .to_string()
                    } else {
                        plan.reason.clone()
                    };

                    widget::dialog()
                        .title(format!("Apply change to {name}?"))
                        .body(body)
                        .control(
                            widget::scrollable(
                                widget::text(diff)
                                    .font(cosmic::font::mono())
                                    .size(self.fs(11.0))
                                    .wrapping(cosmic::iced::widget::text::Wrapping::None),
                            )
                            .height(Length::Fixed(320.0)),
                        )
                        .primary_action(
                            widget::button::suggested("Apply").on_press(Message::ApprovePending),
                        )
                        .secondary_action(
                            widget::button::destructive("Deny").on_press(Message::DenyPending),
                        )
                        .into()
                }
                Approval::Action(plan) => {
                    let body = if plan.reason.is_empty() {
                        "The model proposes this action. Nothing runs until you approve."
                            .to_string()
                    } else {
                        plan.reason.clone()
                    };

                    widget::dialog()
                        .title(plan.title())
                        .body(body)
                        .control(
                            widget::scrollable(
                                widget::text(plan.detail.clone())
                                    .font(cosmic::font::mono())
                                    .size(self.fs(11.0))
                                    .wrapping(cosmic::iced::widget::text::Wrapping::None),
                            )
                            .height(Length::Fixed(220.0)),
                        )
                        .primary_action(
                            widget::button::suggested(plan.confirm_label())
                                .on_press(Message::ApprovePending),
                        )
                        .secondary_action(
                            widget::button::destructive("Deny").on_press(Message::DenyPending),
                        )
                        .into()
                }
                Approval::Read(plan) => {
                    let body = if plan.reason.is_empty() {
                        "The model wants to read this file. Nothing is returned until you allow it."
                            .to_string()
                    } else {
                        plan.reason.clone()
                    };
                    let lines = match plan.end {
                        Some(end) => format!("{}-{end}", plan.start),
                        None => plan.start.to_string(),
                    };
                    let detail = format!("{}\nlines {lines}\nmatched rule: ask", plan.relative);

                    widget::dialog()
                        .title("Allow reading this file?")
                        .body(body)
                        .control(
                            widget::scrollable(
                                widget::text(detail)
                                    .font(cosmic::font::mono())
                                    .size(self.fs(12.0)),
                            )
                            .height(Length::Fixed(100.0)),
                        )
                        .primary_action(
                            widget::button::suggested("Allow for this session")
                                .on_press(Message::ApprovePending),
                        )
                        .secondary_action(
                            widget::button::destructive("Deny").on_press(Message::DenyPending),
                        )
                        .into()
                }
            });
        }

        let pending = self.pending_close?;

        let (title, body) = match pending {
            PendingClose::Tab(index) => {
                let name = self
                    .tabs
                    .get(index)
                    .map(Tab::title)
                    .unwrap_or_else(|| "this tab".into());
                (
                    format!("Save changes to {name}?"),
                    "This tab has unsaved changes.".to_string(),
                )
            }
            PendingClose::QuitAll => {
                let dirty = self.tabs.iter().filter(|tab| tab.is_dirty()).count();
                (
                    format!("Save {dirty} changed tab(s)?"),
                    "Quitting will discard unsaved changes.".to_string(),
                )
            }
        };

        Some(
            widget::dialog()
                .title(title)
                .body(body)
                .primary_action(widget::button::suggested("Save").on_press(Message::DialogSave))
                .secondary_action(
                    widget::button::destructive("Discard").on_press(Message::DialogDiscard),
                )
                .tertiary_action(widget::button::standard("Cancel").on_press(Message::DialogCancel))
                .into(),
        )
    }

    fn header_center(&self) -> Vec<Element<'_, Self::Message>> {
        vec![widget::text::title4("CossI").size(self.fs(16.0)).into()]
    }

    fn header_start(&self) -> Vec<Element<'_, Self::Message>> {
        let header = widget::row::with_capacity(3)
            .align_y(Alignment::Center)
            .spacing(8)
            .push(widget::icon(widget::icon::from_svg_bytes(APP_ICON)).size(22))
            .push(widget::text::title4("CossI").size(self.fs(18.0)));

        vec![header.into(), self.menu_bar()]
    }

    fn header_end(&self) -> Vec<Element<'_, Self::Message>> {
        vec![
            widget::button::icon(icon::from_name("sidebar-show-symbolic"))
                .on_press(Message::ToggleExplorer)
                .tooltip("Toggle explorer")
                .into(),
            widget::button::icon(icon::from_name("preferences-system-symbolic"))
                .on_press(Message::OpenSettings)
                .tooltip("Settings")
                .into(),
        ]
    }

    fn footer(&self) -> Option<Element<'_, Self::Message>> {
        Some(self.status_bar())
    }

    fn view(&self) -> Element<'_, Self::Message> {
        // Keep every slot present so stateful widgets (especially the chat
        // text input) are not shifted when panels collapse or attachments
        // appear. Iced reuses widget-tree state by child position.
        let left: Element<'_, Message> = if self.left_open {
            match self.left_view {
                LeftView::Files => self.explorer_pane(),
                LeftView::Editor => self.editor_pane(),
            }
        } else {
            widget::container(widget::space::horizontal())
                .width(Length::Fixed(0.0))
                .into()
        };

        let handle: Element<'_, Message> = if self.left_open && self.right_open {
            resize_handle(Side::Left, self.is_dark())
        } else {
            widget::container(widget::space::horizontal())
                .width(Length::Fixed(0.0))
                .into()
        };

        let chat_width = if self.right_open {
            Length::Fill
        } else {
            Length::Fixed(0.0)
        };
        let strip_width = if self.right_open {
            Length::Fixed(0.0)
        } else {
            Length::Fixed(44.0)
        };

        let body = widget::row::with_capacity(5)
            .push(self.left_rail())
            .push(left)
            .push(handle)
            .push(widget::container(self.chat_pane()).width(chat_width))
            .push(widget::container(self.chat_strip()).width(strip_width));

        widget::toaster(&self.toasts, body.width(Length::Fill).height(Length::Fill))
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        let mut subscriptions = vec![
            window::events().map(|(_id, event)| match event {
                window::Event::Focused => Message::WindowFocus(true),
                window::Event::Unfocused => Message::WindowFocus(false),
                _ => Message::Noop,
            }),
            cosmic::iced::time::every(Duration::from_millis(600)).map(|_| Message::PollWatcher),
            cosmic::iced::time::every(Duration::from_secs(5)).map(|_| Message::PollHealth),
            cosmic::iced::event::listen_with(key_handler),
            cosmic::iced::event::listen_with(wheel_handler),
            Subscription::run(ollama::service).map(|event| match event {
                ollama::Event::Ready(tx) => Message::ChatReady(tx),
                ollama::Event::Delta(delta) => Message::ChatDelta(delta),
                ollama::Event::ToolCalls(calls) => Message::ChatToolCalls(calls),
                ollama::Event::Done => Message::ChatDone,
                ollama::Event::Error(error) => Message::ChatError(error),
            }),
            // Independent, dedicated stream for the roleplay panel so its
            // conversation never mixes with the coding chat.
            Subscription::run(ollama::service).map(|event| match event {
                ollama::Event::Ready(tx) => Message::RoleplayReady(tx),
                ollama::Event::Delta(delta) => Message::RoleplayDelta(delta),
                ollama::Event::Done => Message::RoleplayDone,
                ollama::Event::Error(error) => Message::RoleplayError(error),
                ollama::Event::ToolCalls(_) => Message::Noop,
            }),
        ];
        if self.resizing.is_some() {
            subscriptions.push(cosmic::iced::event::listen_with(track_pointer));
        }

        Subscription::batch(subscriptions)
    }

    fn on_window_resize(&mut self, _id: window::Id, width: f32, height: f32) {
        self.window_width = width;
        self.window_height = height;
    }

    fn on_escape(&mut self) -> Task<cosmic::Action<Self::Message>> {
        self.set_show_context(false);
        self.editor_dialog = None;
        match self.pending_approval.take() {
            Some(Approval::Write(plan)) => {
                tools::audit(&plan, false);
                return self.finish_tool("change denied by the user".to_string());
            }
            Some(Approval::Action(plan)) => {
                tools::audit_action(&plan, false, "denied");
                return self.finish_tool("action denied by the user".to_string());
            }
            Some(Approval::Read(plan)) => {
                let key = self.assistant_key();
                tools::audit_read(
                    &key,
                    &plan.relative,
                    plan.start,
                    plan.end,
                    "ask",
                    "denied",
                    &plan.reason,
                );
                return self.finish_tool("read denied by the user".to_string());
            }
            None => {}
        }
        Task::none()
    }

    fn on_close_requested(&self, _id: window::Id) -> Option<Self::Message> {
        Some(match self.config.close_action {
            CloseAction::Background => Message::HideToBackground,
            CloseAction::Quit => Message::Quit,
        })
    }

    fn system_theme_update(
        &mut self,
        _keys: &[&'static str],
        _new_theme: &cosmic::cosmic_theme::Theme,
    ) -> Task<cosmic::Action<Self::Message>> {
        if self.config.theme == ThemeChoice::System {
            return cosmic::command::set_theme::<Message>(
                ThemeChoice::System.resolve(self.core.system_theme()),
            );
        }
        Task::none()
    }

    fn system_theme_mode_update(
        &mut self,
        _keys: &[&'static str],
        _new_theme: &cosmic::cosmic_theme::ThemeMode,
    ) -> Task<cosmic::Action<Self::Message>> {
        if self.config.theme == ThemeChoice::System {
            return cosmic::command::set_theme::<Message>(
                ThemeChoice::System.resolve(self.core.system_theme()),
            );
        }
        Task::none()
    }

    fn dbus_activation(
        &mut self,
        msg: cosmic::dbus_activation::Message,
    ) -> Task<cosmic::Action<Self::Message>> {
        use cosmic::dbus_activation::Details;
        match msg.msg {
            Details::Activate => {}
            Details::Open { url } => {
                if let Some(path) = url.iter().find_map(|u| u.to_file_path().ok()) {
                    return Task::done(cosmic::Action::App(Message::SetProject(path)));
                }
            }
            Details::ActivateAction { args, .. } => {
                // Relaunching on a directory makes it the project folder.
                if let Some(dir) = args
                    .iter()
                    .map(std::path::PathBuf::from)
                    .find(|p| p.is_dir())
                {
                    return Task::done(cosmic::Action::App(Message::SetProject(dir)));
                }
            }
        }
        Task::none()
    }

    fn update(&mut self, message: Self::Message) -> Task<cosmic::Action<Self::Message>> {
        match message {
            Message::Noop => Task::none(),

            Message::SetMode(mode) => {
                self.mode = mode;
                // Recompute from policy then apply mode (Plan->Build round-trips cleanly).
                self.reload_permissions();
                self.persist(move |config| config.mode = mode);
                Task::none()
            }

            Message::AddCommand(command) => {
                // "add this as a cmd": learn it. Remember it in the app's
                // global allowlist AND append it to the knowledge base.
                let command = command.trim().to_string();
                if !command.is_empty() {
                    let saved = command.clone();
                    self.persist(move |config| {
                        if !config.exec_allowlist.iter().any(|c| c == &saved) {
                            config.exec_allowlist.push(saved.clone());
                        }
                    });
                    // record as knowledge too
                    self.knowledge_add(&format!("cmd: {command}"));
                }
                Task::none()
            }

            Message::AssistantFallbackLane(lane) => {
                if let Some(assistant) = &mut self.editing_assistant {
                    assistant.fallback_lane = lane.map(|v| v.min(2));
                }
                Task::none()
            }

            Message::UnloadAssistant => {
                // Keep assistants running across swaps; only clear when unloading.
                self.wire.clear();
                self.messages.clear();
                self.attached.clear();
                self.attached_allow.clear();
                self.attached_selection = None;
                self.pending_tools = None;
                self.pending_approval = None;
                self.tool_rounds = 0;
                self.chat_error = None;
                if let Some(key) = self.project_key()
                    && let Some(db) = &self.db
                {
                    db.clear(&key);
                }
                self.active_assistant = None;
                Task::none()
            }

            Message::BuildKnowledge => {
                // Collect + embed knowledge (apps + apps2 + 3JS + scripts + plans/skills + per-assistant paths).
                let sources = self.knowledge_sources();
                let endpoint = self.embedding_endpoint();
                let model = self.embedding_model();
                let toast = self.toast("Building knowledge embeddings…");
                let build = Task::perform(
                    async move {
                        let dir = knowledge_dir();
                        let _ = std::fs::create_dir_all(&dir);
                        // merge collected sources under knowledge/collected for embedding
                        let mut roots = vec![dir.clone()];
                        roots.extend(sources.into_iter().map(std::path::PathBuf::from));
                        let mut acc: Option<rag::RagIndex> = None;
                        for root in roots {
                            if !root.exists() {
                                continue;
                            }
                            match rag::build(root, endpoint.clone(), model.clone(), false).await {
                                Ok(index) => {
                                    acc = Some(match acc {
                                        None => index,
                                        Some(a) => merge_rag(a, index),
                                    });
                                }
                                Err(_) => {}
                            }
                        }
                        acc.ok_or_else(|| "no knowledge sources to index".to_string())
                    },
                    |result| match result {
                        Ok(index) => Message::KnowledgeBuilt(Ok(index)),
                        Err(why) => Message::KnowledgeBuilt(Err(why)),
                    },
                )
                .map(cosmic::Action::App);
                return Task::batch([toast, build]);
            }

            Message::KnowledgeBuilt(result) => match result {
                Ok(index) => {
                    self.knowledge = Some(index);
                    self.toast("Knowledge embeddings ready")
                }
                Err(why) => self.toast(format!("Knowledge build failed: {why}")),
            },

            Message::RunSystemCheck => {
                // Read-only: shows real port/model state, never pulls/loads/starts anything.
                let root = self.project.clone().unwrap_or_default();
                let out = tools::execute(&root, "system.check", &serde_json::json!({}));
                self.messages.push(DisplayMessage {
                    role: Role::Tool,
                    content: format!("system.check\n{out}"),
                    items: Vec::new(),
                });
                Task::none()
            }

            Message::WebCrawlDone(result) => self.finish_tool(result),

            Message::SetProject(path) => {
                self.set_project(path);
                Task::none()
            }

            Message::OpenRoleplay => {
                self.blur_editor();
                let (characters, source, err) = roleplay::load();
                self.roleplay.characters = characters;
                self.roleplay.source = source;
                self.roleplay.load_error = err;
                if self.roleplay.active >= self.roleplay.characters.len() {
                    self.roleplay.active = 0;
                }
                if self.roleplay.turns.is_empty() {
                    self.roleplay.start_scene();
                }
                self.context_page = ContextPage::Roleplay;
                self.set_show_context(true);
                Task::none()
            }

            Message::RoleplayReady(sender) => {
                self.roleplay_tx = Some(sender);
                Task::none()
            }

            Message::RoleplayPick(index) => {
                self.roleplay.active = index;
                self.roleplay.start_scene();
                Task::none()
            }

            Message::RoleplayComposer(value) => {
                self.roleplay.composer = value;
                Task::none()
            }

            Message::RoleplayEmotion(index, enabled) => {
                if let Some(c) = self.roleplay.characters.get_mut(self.roleplay.active)
                    && let Some(e) = c.emotions.get_mut(index)
                {
                    e.enabled = enabled;
                }
                Task::none()
            }

            Message::RoleplayIntensity(index, value) => {
                if let Some(c) = self.roleplay.characters.get_mut(self.roleplay.active)
                    && let Some(e) = c.emotions.get_mut(index)
                {
                    e.intensity = value.min(100);
                }
                Task::none()
            }

            Message::RoleplayReset => {
                self.roleplay.composer.clear();
                self.roleplay.start_scene();
                Task::none()
            }

            Message::RoleplaySend => {
                let text = self.roleplay.composer.trim().to_string();
                if text.is_empty() || self.roleplay.streaming {
                    return Task::none();
                }
                let Some(character) = self.roleplay.character().cloned() else {
                    return Task::none();
                };
                let Some(sender) = self.roleplay_tx.clone() else {
                    self.roleplay.error = Some("roleplay chat service is starting".into());
                    return Task::none();
                };
                let model = if character.model.trim().is_empty() {
                    self.chat_model.clone().unwrap_or_default()
                } else {
                    character.model.clone()
                };
                if model.is_empty() {
                    self.roleplay.error = Some("no model configured for this character".into());
                    return Task::none();
                }
                self.roleplay.composer.clear();
                self.roleplay.error = None;
                self.roleplay.turns.push(RoleplayTurn {
                    role: RoleplayRole::User,
                    content: text.clone(),
                });
                let system = roleplay::build_system_prompt(&character);
                let mut wire = vec![ChatMessage::system(system)];
                let keep = character.turns.unwrap_or(10).max(1) * 2;
                let skip = self.roleplay.turns.len().saturating_sub(keep);
                for turn in &self.roleplay.turns[skip..] {
                    wire.push(ChatMessage {
                        role: match turn.role {
                            RoleplayRole::User => "user".into(),
                            RoleplayRole::Assistant => "assistant".into(),
                        },
                        content: turn.content.clone(),
                        tool_calls: None,
                        tool_name: None,
                    });
                }
                self.roleplay.turns.push(RoleplayTurn {
                    role: RoleplayRole::Assistant,
                    content: String::new(),
                });
                self.roleplay.streaming = true;
                let request = ChatRequest {
                    endpoint: self.endpoint_for(roleplay::lane_index(&character.lane)),
                    model,
                    messages: wire,
                    context_size: character.context_size.unwrap_or(32768).max(4096),
                    temperature: character.temperature.unwrap_or(0.8),
                    top_p: character.top_p.unwrap_or(0.9),
                    tools: Vec::new(),
                };
                Task::perform(
                    async move {
                        let _ = sender.send(request).await;
                    },
                    |()| Message::Noop,
                )
                .map(cosmic::Action::App)
            }

            Message::RoleplayDelta(delta) => {
                if let Some(last) = self.roleplay.turns.last_mut()
                    && last.role == RoleplayRole::Assistant
                {
                    last.content.push_str(&delta);
                }
                Task::none()
            }

            Message::RoleplayDone => {
                self.roleplay.streaming = false;
                Task::none()
            }

            Message::RoleplayError(error) => {
                self.roleplay.streaming = false;
                self.roleplay.error = Some(error.clone());
                Task::none()
            }

            Message::ToggleExplorer => {
                self.left_open = !self.left_open;
                let open = self.left_open;
                self.persist(move |config| config.left_open = open);
                Task::none()
            }

            Message::SetLeftView(view) => {
                self.left_view = view;
                self.left_open = true;
                let open = self.left_open;
                self.persist(move |config| {
                    config.left_view = view;
                    config.left_open = open;
                });
                Task::none()
            }

            Message::ToggleChat => {
                self.right_open = !self.right_open;
                let open = self.right_open;
                self.persist(move |config| config.right_open = open);
                Task::none()
            }

            Message::OpenSettings => {
                self.blur_editor();
                self.context_page = ContextPage::Settings;
                self.set_show_context(true);
                self.update(Message::FetchRuntime)
            }

            Message::OpenPermissions => {
                self.blur_editor();
                self.reload_permissions();
                self.context_page = ContextPage::Permissions;
                self.set_show_context(true);
                Task::none()
            }

            Message::EditPermissions(project_scope) => {
                let path = if project_scope {
                    self.policy_store.project_path.clone()
                } else {
                    Some(self.policy_store.global_path.clone())
                };
                let Some(path) = path else {
                    return self.toast("Open a project first");
                };
                if !path.is_file()
                    && let Err(why) = permissions::write_default(&path, project_scope)
                {
                    return self.toast(format!("Cannot create permissions file: {why}"));
                }
                self.set_show_context(false);
                self.editor_state.focused = true;
                cosmic::widget::text_input::notify_focus_change();
                self.update(Message::OpenFile(path))
            }

            Message::ReloadPermissions => {
                self.reload_permissions();
                if let Some(error) = &self.permissions_error {
                    self.toast(format!("Permissions error: {error}"))
                } else {
                    self.toast("Permissions reloaded")
                }
            }

            Message::ResetPermissions => {
                match permissions::write_default(&self.policy_store.global_path, false) {
                    Ok(()) => {
                        self.reload_permissions();
                        self.toast("Global permissions reset to safe defaults")
                    }
                    Err(why) => self.toast(format!("Reset failed: {why}")),
                }
            }

            Message::OpenAbout => {
                self.context_page = ContextPage::About;
                self.set_show_context(true);
                Task::none()
            }

            Message::CloseContext => {
                self.set_show_context(false);
                Task::none()
            }

            Message::SetTheme(index) => {
                let choice = ThemeChoice::from_index(index);
                self.persist(|config| config.theme = choice);
                cosmic::command::set_theme::<Message>(choice.resolve(self.core.system_theme()))
            }

            Message::SetUiScale(scale) => {
                let scale = scale.clamp(0.85, 1.4);
                self.persist(|config| config.ui_scale = scale);
                Task::none()
            }

            Message::SetCloseAction(index) => {
                let action = CloseAction::from_index(index);
                self.persist(|config| config.close_action = action);
                Task::none()
            }

            Message::SetNotifyPolicy(index) => {
                let policy = NotifyPolicy::from_index(index);
                self.persist(|config| config.notify_policy = policy);
                Task::none()
            }

            Message::ToggleNotifyAi(value) => {
                self.persist(|config| config.notify_ai = value);
                Task::none()
            }

            Message::ToggleNotifyJobs(value) => {
                self.persist(|config| config.notify_jobs = value);
                Task::none()
            }

            Message::SetEditorFont(size) => {
                let size = size.clamp(10.0, 28.0);
                self.persist(|config| config.editor_font_size = size);
                Task::none()
            }

            Message::SetChatFont(size) => {
                let size = size.clamp(10.0, 24.0);
                self.persist(|config| config.chat_font_size = size);
                Task::none()
            }

            Message::SetSyntaxTheme(index) => {
                let theme = SYNTAX_THEMES
                    .get(index)
                    .copied()
                    .unwrap_or(SYNTAX_THEMES[0])
                    .to_string();
                self.persist(|config| config.syntax_theme = theme);
                Task::none()
            }

            Message::TestNotification => {
                self.jobs.start(JobKind::Other, "Test notification");
                let task = self.toast("Test job started — this will notify when it finishes");
                let finish = Task::perform(
                    async {
                        tokio::time::sleep(Duration::from_millis(1200)).await;
                    },
                    |()| Message::TestJobDone,
                )
                .map(cosmic::Action::App);
                Task::batch([task, finish])
            }

            Message::TestJobDone => {
                if let Some(job) = self.jobs.running().last().cloned() {
                    self.jobs.finish(job.id, "Completed");
                }
                self.jobs.prune();
                if self.config.notify_jobs
                    && notify::allowed(self.config.notify_policy, self.focused)
                {
                    notify::send(
                        "CossI — job complete",
                        "Test notification finished successfully",
                        false,
                    );
                }
                self.toast("Test job complete — notifications are working")
            }

            Message::ToastClosed(id) => {
                self.toasts.remove(id);
                Task::none()
            }

            Message::WindowFocus(focused) => {
                self.focused = focused;
                Task::none()
            }

            Message::ToggleDir(path) => {
                if let Some(tree) = &mut self.tree {
                    tree.toggle(&path);
                }
                Task::none()
            }

            Message::OpenFile(path) => {
                self.left_view = LeftView::Editor;
                self.left_open = true;
                self.editor_state.focused = true;
                cosmic::widget::text_input::notify_focus_change();
                let (view, open) = (self.left_view, self.left_open);
                self.persist(move |config| {
                    config.left_view = view;
                    config.left_open = open;
                });

                if let Some(index) = self.tabs.iter().position(|tab| tab.path() == path) {
                    self.active = Some(index);
                    if let Some(tree) = &mut self.tree {
                        tree.select(path);
                    }
                    self.persist_tabs();
                    return Task::none();
                }

                match tab::load(&path) {
                    Ok(tab) => {
                        self.tabs.push(tab);
                        self.active = Some(self.tabs.len() - 1);
                        if let Some(tree) = &mut self.tree {
                            tree.select(path);
                        }
                        self.persist_tabs();
                        Task::none()
                    }
                    Err(why) => self.toast(format!("Cannot open file: {why}")),
                }
            }

            Message::FileClicked(path) => {
                if let Some(tree) = &mut self.tree {
                    tree.select(path.clone());
                }
                let now = Instant::now();
                let is_double = self.last_file_click.as_ref().is_some_and(|(last, at)| {
                    last == &path && now.duration_since(*at) <= Duration::from_millis(400)
                });
                self.last_file_click = Some((path.clone(), now));

                if is_double {
                    self.pending_file_click = None;
                    self.file_click_seq += 1;
                    return self.update(Message::OpenFile(path));
                }

                self.file_click_seq += 1;
                let seq = self.file_click_seq;
                self.pending_file_click = Some((path.clone(), seq));
                let pending = path.clone();
                Task::perform(tokio::time::sleep(Duration::from_millis(450)), move |_| {
                    Message::FileClickSettled(pending, seq)
                })
                .map(cosmic::Action::App)
            }

            Message::FileClickSettled(path, seq) => {
                if self.pending_file_click.as_ref() != Some(&(path.clone(), seq)) {
                    return Task::none();
                }
                self.pending_file_click = None;
                if !is_attachable(&path) {
                    return self.toast("Not attaching a binary or oversized file");
                }
                let root = self.project.clone().unwrap_or_default();
                let relative = path
                    .strip_prefix(&root)
                    .unwrap_or(&path)
                    .display()
                    .to_string()
                    .replace('\\', "/");

                if !self.attached.contains(&path) {
                    if !self.composer.is_empty()
                        && !self
                            .composer
                            .chars()
                            .last()
                            .is_some_and(char::is_whitespace)
                    {
                        self.composer.push(' ');
                    }
                    self.composer.push('@');
                    self.composer.push_str(&relative);
                    self.composer.push(' ');
                    self.attached.push(path.clone());
                    self.attached_allow.insert(path);
                }

                self.editor_state.focused = false;
                if !self.right_open {
                    self.right_open = true;
                    self.persist(|config| config.right_open = true);
                }
                let focus: Task<cosmic::Action<Message>> =
                    cosmic::widget::text_input::focus(cosmic::iced::widget::Id::new(COMPOSER_ID))
                        .map(cosmic::Action::App);
                focus
            }

            Message::ReloadProject => self.reload_project(),

            Message::SaveDoc => self.save_active(),

            Message::SelectAll => {
                if let Some(index) = self.active
                    && let Some(doc) = self.tabs.get_mut(index).and_then(Tab::doc_mut)
                {
                    doc.buffer.select_all();
                }
                Task::none()
            }

            Message::CloseTab => {
                if let Some(index) = self.active {
                    return self.update(Message::CloseDoc(index));
                }
                Task::none()
            }

            Message::CloseDoc(index) => {
                if index >= self.tabs.len() {
                    return Task::none();
                }
                if self.tabs[index].is_dirty() {
                    self.pending_close = Some(PendingClose::Tab(index));
                    return Task::none();
                }
                self.close_tab(index);
                Task::none()
            }

            Message::ActivateDoc(index) => {
                if index < self.tabs.len() {
                    self.active = Some(index);
                    self.set_show_context(false);
                    self.persist_tabs();
                }
                Task::none()
            }

            Message::NextTab | Message::PrevTab => {
                if self.tabs.is_empty() {
                    return Task::none();
                }
                let current = self.active.unwrap_or(0);
                let len = self.tabs.len();
                let next = if matches!(message, Message::NextTab) {
                    (current + 1) % len
                } else {
                    (current + len - 1) % len
                };
                self.active = Some(next);
                self.persist_tabs();
                Task::none()
            }

            Message::DialogSave => {
                match self.pending_close.take() {
                    Some(PendingClose::Tab(index)) => {
                        if self.save_tab(index).is_ok() {
                            self.close_tab(index);
                        }
                    }
                    Some(PendingClose::QuitAll) => {
                        for index in 0..self.tabs.len() {
                            if self.tabs[index].is_dirty() {
                                let _ = self.save_tab(index);
                            }
                        }
                        std::process::exit(0);
                    }
                    None => {}
                }
                Task::none()
            }

            Message::DialogDiscard => {
                match self.pending_close.take() {
                    Some(PendingClose::Tab(index)) => self.close_tab(index),
                    Some(PendingClose::QuitAll) => std::process::exit(0),
                    None => {}
                }
                Task::none()
            }

            Message::DialogCancel => {
                self.pending_close = None;
                Task::none()
            }

            Message::PollWatcher => {
                if let Some(child) = &mut self.speaking
                    && matches!(child.try_wait(), Ok(Some(_)))
                {
                    self.speaking = None;
                }
                let changed = self.watcher.as_ref().map(FsWatcher::drain).unwrap_or(false);

                if !changed {
                    return Task::none();
                }

                if let Some(tree) = &mut self.tree {
                    tree.reload_preserving();
                }

                self.reload_clean_docs();

                self.runtime_tick = self.runtime_tick.wrapping_add(1);
                if self.core.window.show_context && self.runtime_tick % 6 == 0 {
                    let gpu = self.config.gpu_endpoint.clone();
                    let cpu = self.config.cpu_endpoint.clone();
                    let nas = self.config.nas_endpoint.clone();
                    return Task::perform(
                        async move {
                            let mut all = Vec::new();
                            for (endpoint, lane) in [(gpu, 0usize), (cpu, 1), (nas, 2)] {
                                if let Ok(models) = ollama::ps(endpoint).await {
                                    for model in models {
                                        all.push((lane, model));
                                    }
                                }
                            }
                            all
                        },
                        Message::RuntimeLoaded,
                    )
                    .map(cosmic::Action::App);
                }

                if let Some(root) = &self.project {
                    return Task::perform(watcher::git_status(root.clone()), Message::GitStatus)
                        .map(cosmic::Action::App);
                }
                Task::none()
            }

            Message::GitStatus(status) => {
                self.git = status;
                Task::none()
            }

            Message::NewAssistant => {
                self.blur_editor();
                self.editing_assistant = Some(Assistant {
                    id: format!("assistant-{}", self.assistants.len() + 1),
                    name: "New assistant".into(),
                    model: self
                        .chat_model
                        .clone()
                        .unwrap_or_else(|| "qwen3.5:4b".into()),
                    lane: self.chat_lane,
                    num_ctx: 32768,
                    temperature: 0.2,
                    top_p: 0.9,
                    system_prompt: String::new(),
                    skills: String::new(),
                    tools: "read".into(),
                    voice: false,
                    kokoro_voice: self.config.voice_name.clone(),
                    fallback_lane: None,
                    model_locked: false,
                    knowledge_paths: Vec::new(),
                    init_files: Vec::new(),
                });
                Task::none()
            }

            Message::EditAssistant(id) => {
                self.blur_editor();
                self.editing_assistant = self
                    .assistants
                    .iter()
                    .find(|assistant| assistant.id == id)
                    .cloned();
                Task::none()
            }

            Message::DeleteAssistant(id) => {
                if let Some(db) = &self.db {
                    db.delete_assistant(&id);
                }
                self.assistants.retain(|assistant| assistant.id != id);
                if self.active_assistant.as_deref() == Some(id.as_str()) {
                    self.active_assistant = None;
                }
                if self
                    .editing_assistant
                    .as_ref()
                    .is_some_and(|assistant| assistant.id == id)
                {
                    self.editing_assistant = None;
                }
                self.toast("Assistant deleted")
            }

            Message::UseAssistant(id) => {
                self.active_assistant = Some(id.clone());
                if let Some(assistant) = self
                    .assistants
                    .iter()
                    .find(|assistant| assistant.id == id)
                    .cloned()
                {
                    self.chat_lane = assistant.lane.min(2);
                    self.chat_model = Some(assistant.model.clone());
                    self.tools_enabled = assistant.tools != "none";
                    self.allow_writes = assistant.tools == "write";
                    self.persist(move |config| {
                        config.chat_lane = assistant.lane.min(2);
                        config.chat_model = assistant.model.clone();
                    });
                    if assistant.voice {
                        self.persist(move |config| {
                            config.voice_name = assistant.kokoro_voice.clone();
                        });
                    }
                    self.reload_permissions();
                    self.model_health = ModelHealth::Unknown;
                    self.toast(format!("Assistant: {}", assistant.name))
                } else {
                    Task::none()
                }
            }

            Message::AssistantName(value) => {
                if let Some(assistant) = &mut self.editing_assistant {
                    assistant.name = value;
                }
                Task::none()
            }

            Message::AssistantModel(value) => {
                // Model is locked at creation; it cannot be changed afterward.
                if let Some(assistant) = &mut self.editing_assistant
                    && !assistant.model_locked
                {
                    assistant.model = value;
                }
                Task::none()
            }

            Message::AssistantPrompt(value) => {
                if let Some(assistant) = &mut self.editing_assistant {
                    assistant.system_prompt = value;
                }
                Task::none()
            }

            Message::AssistantSkills(value) => {
                if let Some(assistant) = &mut self.editing_assistant {
                    assistant.skills = value;
                }
                Task::none()
            }

            Message::AssistantLane(lane) => {
                if let Some(assistant) = &mut self.editing_assistant {
                    assistant.lane = lane.min(2);
                }
                Task::none()
            }

            Message::AssistantTools(index) => {
                if let Some(assistant) = &mut self.editing_assistant {
                    assistant.tools = match index {
                        0 => "none",
                        1 => "read",
                        _ => "write",
                    }
                    .into();
                }
                Task::none()
            }

            Message::AssistantVoice(value) => {
                if let Some(assistant) = &mut self.editing_assistant {
                    assistant.voice = value;
                }
                Task::none()
            }

            Message::AssistantVoiceName(index) => {
                let names = voice::voices();
                if let Some(assistant) = &mut self.editing_assistant
                    && let Some(name) = names.get(index)
                {
                    assistant.kokoro_voice = name.clone();
                }
                Task::none()
            }

            Message::AssistantTemp(value) => {
                if let Some(assistant) = &mut self.editing_assistant {
                    assistant.temperature = value;
                }
                Task::none()
            }

            Message::AssistantCtx(value) => {
                if let Some(assistant) = &mut self.editing_assistant {
                    assistant.num_ctx = value as u32;
                }
                Task::none()
            }

            Message::AssistantSave => {
                let Some(assistant) = self.editing_assistant.clone() else {
                    return Task::none();
                };
                if let Some(db) = &self.db {
                    db.save_assistant(&assistant);
                }
                let mut assistant = assistant;
                assistant.model_locked = true;
                if let Some(db) = &self.db {
                    db.save_assistant(&assistant);
                }
                if let Some(existing) = self
                    .assistants
                    .iter_mut()
                    .find(|existing| existing.id == assistant.id)
                {
                    *existing = assistant.clone();
                } else {
                    self.assistants.push(assistant.clone());
                }
                self.assistants.sort_by(|a, b| a.name.cmp(&b.name));
                self.editing_assistant = None;
                self.toast(format!("Saved assistant {}", assistant.name))
            }

            Message::AssistantCancel => {
                self.editing_assistant = None;
                Task::none()
            }

            Message::OpenNewFile => {
                self.blur_editor();
                self.explorer_dialog = Some(ExplorerDialog::NewFile {
                    name: String::new(),
                });
                Task::none()
            }

            Message::OpenNewFolder => {
                self.blur_editor();
                self.explorer_dialog = Some(ExplorerDialog::NewFolder {
                    name: String::new(),
                });
                Task::none()
            }

            Message::OpenRename => {
                self.blur_editor();
                let Some(path) = self.tree.as_ref().and_then(|tree| tree.selected.clone()) else {
                    return self.toast("Select a file or folder first");
                };
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                self.explorer_dialog = Some(ExplorerDialog::Rename { from: path, name });
                Task::none()
            }

            Message::OpenDelete => {
                let Some(path) = self.tree.as_ref().and_then(|tree| tree.selected.clone()) else {
                    return self.toast("Select a file or folder first");
                };
                self.explorer_dialog = Some(ExplorerDialog::Delete { path });
                Task::none()
            }

            Message::ExplorerNameChanged(value) => {
                match &mut self.explorer_dialog {
                    Some(ExplorerDialog::NewFile { name })
                    | Some(ExplorerDialog::NewFolder { name })
                    | Some(ExplorerDialog::Rename { name, .. }) => *name = value,
                    _ => {}
                }
                Task::none()
            }

            Message::ExplorerCancel => {
                self.explorer_dialog = None;
                Task::none()
            }

            Message::ExplorerConfirm => {
                let Some(dialog) = self.explorer_dialog.take() else {
                    return Task::none();
                };
                let Some(root) = self.project.clone() else {
                    return Task::none();
                };
                let selected = self.tree.as_ref().and_then(|tree| tree.selected.clone());

                let base = selected
                    .as_ref()
                    .map(|path| {
                        if path.is_dir() {
                            path.clone()
                        } else {
                            path.parent().map(Path::to_path_buf).unwrap_or(root.clone())
                        }
                    })
                    .unwrap_or(root.clone());

                let outcome: Result<(), String> = match dialog {
                    ExplorerDialog::NewFile { name } => {
                        let name = name.trim();
                        if name.is_empty() {
                            return self.toast("Enter a name");
                        }
                        let target = base.join(name);
                        if !target.starts_with(&root) || target.exists() {
                            return self.toast("Invalid or existing path");
                        }
                        std::fs::write(&target, "").map_err(|why| why.to_string())
                    }
                    ExplorerDialog::NewFolder { name } => {
                        let name = name.trim();
                        if name.is_empty() {
                            return self.toast("Enter a name");
                        }
                        let target = base.join(name);
                        if !target.starts_with(&root) || target.exists() {
                            return self.toast("Invalid or existing path");
                        }
                        std::fs::create_dir(&target).map_err(|why| why.to_string())
                    }
                    ExplorerDialog::Rename { from, name } => {
                        let name = name.trim();
                        if name.is_empty() {
                            return self.toast("Enter a name");
                        }
                        let Some(parent) = from.parent() else {
                            return self.toast("Cannot rename this path");
                        };
                        let target = parent.join(name);
                        if !target.starts_with(&root) || target.exists() {
                            return self.toast("Invalid or existing path");
                        }
                        std::fs::rename(&from, &target).map_err(|why| why.to_string())
                    }
                    ExplorerDialog::Delete { path } => {
                        if path.is_dir() {
                            std::fs::remove_dir_all(&path).map_err(|why| why.to_string())
                        } else {
                            std::fs::remove_file(&path).map_err(|why| why.to_string())
                        }
                    }
                };

                match outcome {
                    Ok(()) => {
                        if let Some(tree) = &mut self.tree {
                            tree.reload_preserving();
                        }
                        self.toast("Done")
                    }
                    Err(why) => self.toast(format!("Failed: {why}")),
                }
            }

            Message::ImageZoom(delta) => {
                if let Some(index) = self.active
                    && let Some(Tab::Image { dims, zoom, .. }) = self.tabs.get_mut(index)
                {
                    let base = if *zoom <= 0.0 { 1.0 } else { *zoom };
                    let next = (base + delta).clamp(0.1, 8.0);
                    let _ = dims;
                    *zoom = next;
                }
                Task::none()
            }

            Message::ImageFit => {
                if let Some(index) = self.active
                    && let Some(Tab::Image { zoom, .. }) = self.tabs.get_mut(index)
                {
                    *zoom = 0.0;
                }
                Task::none()
            }

            Message::PollHealth => {
                if self.health_inflight {
                    return Task::none();
                }
                self.health_inflight = true;
                let endpoint = self.lane_endpoint();
                let lane = self.chat_lane;
                let model = self.chat_model.clone();
                Task::perform(
                    async move {
                        match ollama::ps(endpoint).await {
                            Ok(models) => {
                                let loaded = model.as_ref().is_some_and(|name| {
                                    models.iter().any(|running| &running.name == name)
                                });
                                (lane, true, loaded)
                            }
                            Err(_) => (lane, false, false),
                        }
                    },
                    |(lane, online, loaded)| Message::HealthLoaded(lane, online, loaded),
                )
                .map(cosmic::Action::App)
            }

            Message::HealthLoaded(lane, online, loaded) => {
                self.health_inflight = false;
                if lane == self.chat_lane {
                    self.model_health = if !online {
                        ModelHealth::Offline
                    } else if loaded {
                        ModelHealth::Ready
                    } else {
                        ModelHealth::Warm
                    };
                }
                Task::none()
            }

            Message::FetchRuntime => {
                let endpoints = [
                    ("gpu", self.config.gpu_endpoint.clone(), 0usize),
                    ("cpu", self.config.cpu_endpoint.clone(), 1),
                    ("nas", self.config.nas_endpoint.clone(), 2),
                ];
                Task::perform(
                    async move {
                        let mut all = Vec::new();
                        for (_label, endpoint, lane) in endpoints {
                            if let Ok(models) = ollama::ps(endpoint).await {
                                for model in models {
                                    all.push((lane, model));
                                }
                            }
                        }
                        all
                    },
                    Message::RuntimeLoaded,
                )
                .map(cosmic::Action::App)
            }

            Message::RuntimeLoaded(models) => {
                self.runtime = models;
                let now = Instant::now();
                if let Some((lane, names)) = self.pending_kill.clone() {
                    let still: Vec<String> = self
                        .runtime
                        .iter()
                        .filter(|(model_lane, model)| {
                            *model_lane == lane && names.contains(&model.name)
                        })
                        .map(|(_, model)| model.name.clone())
                        .collect();
                    if still.is_empty() {
                        self.pending_kill = None;
                    }
                }
                self.kill_at.retain(|name, deadline| {
                    if *deadline <= now {
                        return self.runtime.iter().any(|(_, model)| &model.name == name);
                    }
                    true
                });
                if self.pending_kill.is_none() && !self.kill_at.is_empty() {
                    for (name, deadline) in &self.kill_at {
                        if *deadline <= now
                            && let Some((lane, _)) =
                                self.runtime.iter().find(|(_, model)| &model.name == name)
                        {
                            let names = self.kill_at.keys().cloned().collect::<Vec<_>>();
                            self.pending_kill = Some((*lane, names));
                            break;
                        }
                    }
                }
                Task::none()
            }

            Message::UnloadModel(lane, model) => {
                let endpoint = match lane {
                    1 => self.config.cpu_endpoint.clone(),
                    2 => self.config.nas_endpoint.clone(),
                    _ => self.config.gpu_endpoint.clone(),
                };
                let toast = self.toast(format!("Unloading {model}…"));
                let task = Task::perform(
                    async move {
                        let _ = ollama::unload(endpoint, model).await;
                    },
                    |()| Message::FetchRuntime,
                )
                .map(cosmic::Action::App);
                Task::batch([toast, task])
            }

            Message::MarkKill(lane, model) => {
                self.kill_at
                    .insert(model.clone(), Instant::now() + Duration::from_secs(300));
                let _ = lane;
                self.toast(format!(
                    "{model} will be killed in 5 minutes if still loaded"
                ))
            }

            Message::CancelKill => {
                self.pending_kill = None;
                self.kill_at.clear();
                Task::none()
            }

            Message::ConfirmKill => {
                if let Some((lane, names)) = self.pending_kill.take() {
                    let container = match lane {
                        0 => "docker-gpu",
                        1 => "docker-cpu",
                        _ => "",
                    };
                    if container.is_empty() {
                        return self.toast("NAS lane is not a local container");
                    }
                    self.kill_at.clear();
                    let container = container.to_string();
                    let toast = self.toast(format!("Restarting {container}…"));
                    let task = Task::perform(
                        async move {
                            let _ = tokio::process::Command::new("docker")
                                .args(["restart", &container])
                                .output()
                                .await;
                        },
                        |()| Message::FetchRuntime,
                    )
                    .map(cosmic::Action::App);
                    let _ = names;
                    return Task::batch([toast, task]);
                }
                Task::none()
            }

            Message::OpenGoToLine => {
                self.blur_editor();
                self.editor_dialog = Some(EditorDialog::GoToLine {
                    input: String::new(),
                });
                Task::none()
            }

            Message::EditorKey(event) => {
                if !self.editor_state.focused {
                    return Task::none();
                }
                let rows = self.editor_rows();
                let Some(index) = self.active else {
                    return Task::none();
                };
                let is_code = self.tabs.get(index).map(Tab::is_code).unwrap_or(false);
                if !is_code {
                    return Task::none();
                }
                let font_size = self.fs(self.config.editor_font_size);
                let pane_width = self.editor_pane_width();
                let line_count = self
                    .tabs
                    .get(index)
                    .and_then(Tab::doc)
                    .map(|doc| doc.buffer.line_count())
                    .unwrap_or(1);
                let chars_per_line = editor::chars_per_line(pane_width, line_count, font_size);
                let Some(doc) = self.tabs.get_mut(index).and_then(Tab::doc_mut) else {
                    return Task::none();
                };
                let changed = editor::handle_key(
                    &mut doc.buffer,
                    &mut self.editor_state,
                    &event,
                    rows,
                    chars_per_line,
                );
                if changed {
                    doc.dirty = true;
                }
                self.cursor = (doc.buffer.cursor.0 + 1, doc.buffer.cursor.1 + 1);
                editor::keep_visible_wrapped(
                    &doc.buffer,
                    &mut self.editor_state,
                    rows,
                    chars_per_line,
                );
                Task::none()
            }

            Message::EditorWheel(delta) => {
                if self.editor_state.focused && self.editor_hovered {
                    let rows = self.editor_rows();
                    let max = self
                        .active
                        .and_then(|index| self.tabs.get(index))
                        .and_then(Tab::doc)
                        .map(|doc| doc.buffer.line_count().saturating_sub(rows))
                        .unwrap_or(0);
                    let next = (self.editor_state.scroll as i32 + delta).clamp(0, max as i32);
                    self.editor_state.scroll = next as usize;
                }
                Task::none()
            }

            Message::EditorHover(line, x, y) => {
                self.editor_state.hover = Some((line, x, y));
                Task::none()
            }

            Message::EditorEnter => {
                self.editor_hovered = true;
                Task::none()
            }

            Message::EditorLeave => {
                self.editor_hovered = false;
                self.editor_state.hover = None;
                Task::none()
            }

            Message::EditorClick(line) => {
                self.editor_state.focused = true;
                cosmic::widget::text_input::notify_focus_change();
                let font_size = self.fs(self.config.editor_font_size);
                let char_width = (font_size * 0.6).max(5.0);
                let line_height = editor::line_height(font_size);
                let line_count = self
                    .active
                    .and_then(|index| self.tabs.get(index))
                    .and_then(Tab::doc)
                    .map(|doc| doc.buffer.line_count())
                    .unwrap_or(1);
                let chars_per_line =
                    editor::chars_per_line(self.editor_pane_width(), line_count, font_size);
                let digits = editor::gutter_width(line_count, font_size);
                let column = match self.editor_state.hover {
                    Some((hover_line, x, y)) if hover_line == line => {
                        let visual_row = (y / line_height).floor().max(0.0) as usize;
                        let code_x = (x - digits - 6.0).max(0.0);
                        visual_row * chars_per_line + (code_x / char_width) as usize
                    }
                    _ => 0,
                };
                if let Some(index) = self.active
                    && let Some(doc) = self.tabs.get_mut(index).and_then(Tab::doc_mut)
                {
                    doc.buffer.click(line, column);
                    self.cursor = (doc.buffer.cursor.0 + 1, doc.buffer.cursor.1 + 1);
                }
                Task::none()
            }

            Message::FocusEditor => {
                self.editor_state.focused = true;
                self.editor_hovered = true;
                cosmic::widget::text_input::notify_focus_change();
                Task::none()
            }

            Message::FocusComposer => {
                self.editor_state.focused = false;
                Task::none()
            }

            Message::OpenFind => {
                self.blur_editor();
                self.editor_dialog = Some(EditorDialog::Find {
                    find: String::new(),
                    replace: String::new(),
                    status: None,
                });
                Task::none()
            }

            Message::DialogGoToChanged(value) => {
                if let Some(EditorDialog::GoToLine { input }) = &mut self.editor_dialog {
                    *input = value;
                }
                Task::none()
            }

            Message::DialogFindChanged(value) => {
                if let Some(EditorDialog::Find { find, .. }) = &mut self.editor_dialog {
                    *find = value;
                }
                Task::none()
            }

            Message::DialogReplaceChanged(value) => {
                if let Some(EditorDialog::Find { replace, .. }) = &mut self.editor_dialog {
                    *replace = value;
                }
                Task::none()
            }

            Message::DialogEditorClose => {
                self.editor_dialog = None;
                Task::none()
            }

            Message::DialogGoToSubmit => {
                let Some(EditorDialog::GoToLine { input }) = &self.editor_dialog else {
                    return Task::none();
                };
                let Ok(line) = input.trim().parse::<usize>() else {
                    if let Some(EditorDialog::GoToLine { input }) = &mut self.editor_dialog {
                        let value = input.clone();
                        *input = value;
                    }
                    return self.toast("Enter a line number");
                };
                let Some(index) = self.active else {
                    return Task::none();
                };
                let rows = self.editor_rows();
                let font_size = self.fs(self.config.editor_font_size);
                let pane_width = self.editor_pane_width();
                let line_count = self
                    .tabs
                    .get(index)
                    .and_then(Tab::doc)
                    .map(|doc| doc.buffer.line_count())
                    .unwrap_or(1);
                let chars_per_line = editor::chars_per_line(pane_width, line_count, font_size);
                let Some(doc) = self.tabs.get_mut(index).and_then(Tab::doc_mut) else {
                    return Task::none();
                };
                let total = doc.buffer.line_count().max(1);
                let target = line.clamp(1, total);
                doc.buffer.goto_line(target);
                self.cursor = (target, 1);
                editor::keep_visible_wrapped(
                    &doc.buffer,
                    &mut self.editor_state,
                    rows,
                    chars_per_line,
                );
                self.editor_dialog = None;
                Task::none()
            }

            Message::DialogReplaceAll | Message::DialogReplaceOne => {
                let Some(EditorDialog::Find { find, replace, .. }) = &self.editor_dialog else {
                    return Task::none();
                };
                let find = find.clone();
                let replace = replace.clone();
                if find.is_empty() {
                    return self.toast("Type something to find");
                }
                let Some(index) = self.active else {
                    return Task::none();
                };
                let Some(doc) = self.tabs.get_mut(index).and_then(Tab::doc_mut) else {
                    return Task::none();
                };

                let count = if matches!(message, Message::DialogReplaceAll) {
                    doc.buffer.replace_all(&find, &replace)
                } else {
                    doc.buffer.replace_first(&find, &replace)
                };
                if count == 0 {
                    if let Some(EditorDialog::Find { status, .. }) = &mut self.editor_dialog {
                        *status = Some("No matches".into());
                    }
                    return Task::none();
                }
                doc.dirty = true;

                if let Some(EditorDialog::Find { status, .. }) = &mut self.editor_dialog {
                    *status = Some(format!("{count} match(es)"));
                }
                Task::none()
            }

            Message::ChatReady(sender) => {
                self.chat_tx = Some(sender);
                self.maybe_selftest()
            }

            Message::ChatDelta(delta) => {
                if let Some(last) = self.messages.last_mut() {
                    last.content.push_str(&delta);
                    if last.role == Role::Assistant {
                        last.items = cosmic::widget::markdown::parse(&last.content).collect();
                    }
                }
                self.snap_chat()
            }

            Message::ChatScrolled(offset) => {
                if offset.is_finite() {
                    if offset >= 0.99 {
                        self.chat_follow = true;
                    } else if self.chat_snapped {
                        self.chat_follow = false;
                    }
                }
                Task::none()
            }

            Message::JumpToLatest => {
                self.chat_follow = true;
                self.snap_chat()
            }

            Message::ToggleAutoSpeak(value) => {
                self.persist(|config| config.auto_speak = value);
                Task::none()
            }

            Message::SetVoiceSpeed(speed) => {
                let speed = speed.clamp(0.6, 1.6);
                self.persist(|config| config.voice_speed = speed);
                Task::none()
            }

            Message::SpeakLast | Message::TestVoice => {
                if self.tts_busy {
                    return self.toast("Still synthesizing the previous line");
                }
                let text = if matches!(message, Message::TestVoice) {
                    "CossI voice check. Kokoro is running locally.".to_string()
                } else {
                    let Some(last) = self
                        .messages
                        .iter()
                        .rev()
                        .find(|message| message.role == Role::Assistant)
                    else {
                        return self.toast("No reply to speak yet");
                    };
                    voice::speakable(&last.content)
                };
                if text.trim().is_empty() {
                    return self.toast("Nothing speakable in that reply");
                }
                let voice_name = self.config.voice_name.clone();
                let speed = self.config.voice_speed;
                self.tts_busy = true;
                Task::perform(
                    voice::synth_to_file(
                        text,
                        voice_name,
                        speed,
                        std::env::temp_dir().join("cossi-tts.wav"),
                    ),
                    |result| {
                        Message::TtsReady(
                            result.map(|()| std::env::temp_dir().join("cossi-tts.wav")),
                        )
                    },
                )
                .map(cosmic::Action::App)
            }

            Message::TtsReady(result) => {
                self.tts_busy = false;
                match result {
                    Ok(path) => self.play_file(path),
                    Err(why) => self.toast(format!("Kokoro: {why}")),
                }
            }

            Message::StopSpeaking => {
                self.stop_speaking();
                Task::none()
            }

            Message::SetEmbeddingLane(index) => {
                let lane = index.min(2);
                self.persist(move |config| config.embedding_lane = lane);
                self.toast("Embedding lane changed — re-index to apply")
            }

            Message::IndexProject => {
                let Some(root) = self.project.clone() else {
                    return self.toast("Open a project before indexing");
                };
                let id = self.jobs.start(JobKind::Index, "Indexing project");
                self.index_job = Some(id);
                let endpoint = self.embedding_endpoint();
                let model = self.embedding_model();
                let task = self.toast("Indexing project — this runs in the background");
                let build =
                    Task::perform(rag::build(root, endpoint, model, false), Message::RagBuilt)
                        .map(cosmic::Action::App);
                Task::batch([task, build])
            }

            Message::RagBuilt(result) => {
                let job = self.index_job.take();
                match result {
                    Ok(index) => {
                        let chunks = index.chunks.len();
                        self.rag = Some(index);
                        if let Some(id) = job {
                            // Verify before marking done: an index with no chunks
                            // means nothing was actually indexed.
                            self.jobs.mark_verifying(id, format!("{chunks} chunks"));
                            if chunks == 0 {
                                self.jobs.fail(
                                    id,
                                    "no chunks were indexed — nothing verified".to_string(),
                                );
                            } else {
                                self.jobs.finish(id, format!("{chunks} chunks verified"));
                            }
                        }
                        self.jobs.prune();
                        if self.config.notify_jobs
                            && notify::allowed(self.config.notify_policy, self.focused)
                        {
                            notify::send(
                                "CossI — index ready",
                                &format!("{chunks} chunks indexed"),
                                false,
                            );
                        }
                        self.toast(format!("Indexed {chunks} chunks"))
                    }
                    Err(why) => {
                        if let Some(id) = job {
                            self.jobs.fail(id, why.clone());
                        }
                        self.jobs.prune();
                        if self.config.notify_jobs
                            && notify::allowed(self.config.notify_policy, self.focused)
                        {
                            notify::send("CossI — indexing failed", &why, true);
                        }
                        self.toast(format!("Indexing failed: {why}"))
                    }
                }
            }

            Message::ToggleTools => {
                self.tools_enabled = !self.tools_enabled;
                self.toast(if self.tools_enabled {
                    "Read tools enabled — the model can inspect the project"
                } else {
                    "Read tools disabled"
                })
            }

            Message::ChatToolCalls(calls) => {
                if !self.tools_enabled || self.pending_tools.is_some() {
                    return Task::none();
                }
                if self.tool_rounds >= 5 {
                    self.streaming = false;
                    self.chat_error = Some("Stopped after 5 tool rounds".into());
                    return self.toast("Tool loop limit reached");
                }
                self.tool_rounds += 1;

                if self.messages.last().is_some_and(|message| {
                    message.role == Role::Assistant && message.content.trim().is_empty()
                }) {
                    self.messages.pop();
                }

                if self.project.is_none() {
                    return self.toast("No project root for tool calls");
                }

                self.pending_tools = Some(PendingTools {
                    calls,
                    results: Vec::new(),
                    index: 0,
                });
                self.advance_tools()
            }

            Message::ApprovePending => {
                match self.pending_approval.take() {
                    Some(Approval::Write(plan)) => {
                        let outcome = match tools::apply(&plan) {
                            Ok(()) => {
                                tools::audit(&plan, true);
                                for tab in &mut self.tabs {
                                    if tab.path() == plan.path
                                        && let Some(doc) = tab.doc_mut()
                                    {
                                        tab::reload_if_clean(doc);
                                    }
                                }
                                format!("applied ({} bytes written)", plan.new.len())
                            }
                            Err(why) => {
                                tools::audit(&plan, false);
                                format!("error: {why}")
                            }
                        };
                        // Remember this approval in global config (auditable + revocable).
                        let global = self.policy_store.global_path.clone();
                        let _ = permissions::grant_policy(&global, "write", "allow");
                        self.reload_permissions();
                        self.finish_tool(outcome)
                    }
                    Some(Approval::Action(plan)) => {
                        let label = plan.tool.clone();
                        self.last_action_tool = Some(label.clone());
                        // Remember exec vs git approval in global config.
                        let key = match label.as_str() {
                            "shell.exec" => "exec",
                            _ => "git",
                        };
                        let global = self.policy_store.global_path.clone();
                        let _ = permissions::grant_policy(&global, key, "allow");
                        self.reload_permissions();
                        let toast = self.toast(format!("Running {label}…"));
                        let task = Task::perform(tools::run_action(plan), Message::ActionDone)
                            .map(cosmic::Action::App);
                        Task::batch([toast, task])
                    }
                    Some(Approval::Read(plan)) => {
                        self.approve_read_path(&plan.path, &plan.relative);
                        let key = self.assistant_key();
                        tools::audit_read(
                            &key,
                            &plan.relative,
                            plan.start,
                            plan.end,
                            "ask",
                            "approved",
                            &plan.reason,
                        );
                        let result =
                            tools::read_plan(&plan).unwrap_or_else(|why| format!("error: {why}"));
                        self.finish_tool(result)
                    }
                    None => Task::none(),
                }
            }

            Message::DenyPending => match self.pending_approval.take() {
                Some(Approval::Write(plan)) => {
                    tools::audit(&plan, false);
                    self.finish_tool("change denied by the user".to_string())
                }
                Some(Approval::Action(plan)) => {
                    tools::audit_action(&plan, false, "denied");
                    self.finish_tool("action denied by the user".to_string())
                }
                Some(Approval::Read(plan)) => {
                    let key = self.assistant_key();
                    tools::audit_read(
                        &key,
                        &plan.relative,
                        plan.start,
                        plan.end,
                        "ask",
                        "denied",
                        &plan.reason,
                    );
                    self.finish_tool("read denied by the user".to_string())
                }
                None => Task::none(),
            },

            Message::ActionDone(result) => {
                let tool = self.last_action_tool.take();
                let task = self.finish_tool(result);
                // git.commit / git.add / git.push -> update embeddings too.
                if let Some(tool) = tool
                    && matches!(tool.as_str(), "git.commit" | "git.add" | "git.push")
                {
                    let reindex = self.update(Message::IndexProject);
                    return Task::batch([task, reindex]);
                }
                task
            }

            Message::ChatDone => {
                self.streaming = false;
                let assistant_voice = self.assistant().map(|a| a.voice).unwrap_or(false);
                if (self.config.auto_speak || assistant_voice)
                    && let Some(last) = self
                        .messages
                        .iter()
                        .rev()
                        .find(|message| message.role == Role::Assistant)
                {
                    let text = voice::speakable(&last.content);
                    if !text.trim().is_empty() && !self.tts_busy {
                        let voice_name = self.config.voice_name.clone();
                        let speed = self.config.voice_speed;
                        self.tts_busy = true;
                        return Task::perform(
                            voice::synth_to_file(
                                text,
                                voice_name,
                                speed,
                                std::env::temp_dir().join("cossi-tts.wav"),
                            ),
                            |result| {
                                Message::TtsReady(
                                    result.map(|()| std::env::temp_dir().join("cossi-tts.wav")),
                                )
                            },
                        )
                        .map(cosmic::Action::App);
                    }
                }
                if let (Some(key), Some(db)) = (self.project_key(), &self.db)
                    && let Some(last) = self.messages.last()
                    && !last.content.trim().is_empty()
                {
                    db.add(&key, "assistant", &last.content);
                }
                if self.config.notify_ai && notify::allowed(self.config.notify_policy, self.focused)
                {
                    let preview: String = self
                        .messages
                        .last()
                        .map(|m| m.content.chars().take(160).collect())
                        .unwrap_or_default();
                    notify::send("CossI — reply ready", &preview, false);
                }
                Task::none()
            }

            Message::ChatError(error) => {
                self.streaming = false;
                self.chat_error = Some(error.clone());
                self.toast(format!("Chat error: {error}"))
            }

            Message::FetchModels => self.fetch_all_models(),

            Message::ModelsLoaded(lane, result) => {
                match result {
                    Ok(models) => {
                        if self.lane_models.len() <= lane {
                            self.lane_models.resize_with(lane + 1, Vec::new);
                        }
                        self.lane_models[lane] = models;

                        if lane == self.chat_lane {
                            self.chat_error = None;
                            let preferred = self.chat_model.clone().filter(|name| {
                                self.lane_models[lane]
                                    .iter()
                                    .any(|model| &model.name == name)
                            });
                            self.chat_model = preferred
                                .or_else(|| ollama::pick_default_model(&self.lane_models[lane]));
                        }
                    }
                    Err(why) => {
                        if lane == self.chat_lane {
                            self.chat_error =
                                Some(format!("{} lane: {why}", ollama::lane_label(lane)));
                        }
                    }
                }

                self.maybe_selftest()
            }

            Message::SetModel(index) => {
                let Some(choice) = self.model_choices().get(index).cloned() else {
                    return Task::none();
                };
                self.chat_lane = choice.lane;
                self.chat_model = Some(choice.name.clone());
                self.chat_error = None;
                let (lane, name) = (choice.lane, choice.name);
                self.persist(move |config| {
                    config.chat_lane = lane;
                    config.chat_model = name;
                });
                self.model_health = ModelHealth::Unknown;
                self.update(Message::PollHealth)
            }

            Message::ToggleMenu(id) => {
                self.open_menu = if self.open_menu == Some(id) {
                    None
                } else {
                    Some(id)
                };
                Task::none()
            }

            Message::CloseMenu => {
                self.open_menu = None;
                Task::none()
            }

            Message::MenuSelect(action) => {
                self.open_menu = None;
                self.update(action.to_message())
            }

            Message::ToggleSelect(select) => {
                self.open_select = if self.open_select == Some(select) {
                    None
                } else {
                    Some(select)
                };
                Task::none()
            }

            Message::PickSelect(index) => {
                let selected = self.open_select.take();
                match selected {
                    Some(Select::Theme) => return self.update(Message::SetTheme(index)),
                    Some(Select::Syntax) => {
                        return self.update(Message::SetSyntaxTheme(index));
                    }
                    Some(Select::CloseAction) => {
                        return self.update(Message::SetCloseAction(index));
                    }
                    Some(Select::Policy) => {
                        return self.update(Message::SetNotifyPolicy(index));
                    }
                    Some(Select::Assistant) => {
                        if let Some(assistant) = self.assistants.get(index) {
                            let id = assistant.id.clone();
                            return self.update(Message::UseAssistant(id));
                        }
                        return Task::none();
                    }
                    Some(Select::AssistantLane) => {
                        return self.update(Message::AssistantLane(index));
                    }
                    Some(Select::AssistantTools) => {
                        return self.update(Message::AssistantTools(index));
                    }
                    Some(Select::AssistantVoiceName) => {
                        return self.update(Message::AssistantVoiceName(index));
                    }
                    Some(Select::Voice) => {
                        let value = index;
                        self.persist(move |config| {
                            let names = voice::voices();
                            if let Some(name) = names.get(value) {
                                config.voice_name = name.clone();
                            }
                        });
                        return Task::none();
                    }
                    Some(Select::EmbeddingLane) => {
                        return self.update(Message::SetEmbeddingLane(index));
                    }
                    Some(Select::Model) => return self.update(Message::SetModel(index)),
                    Some(Select::RoleplayCharacter) => {
                        return self.update(Message::RoleplayPick(index));
                    }
                    Some(Select::AssistantFallbackLane) => {
                        let lane = match index {
                            1 => Some(0),
                            2 => Some(1),
                            3 => Some(2),
                            _ => None,
                        };
                        return self.update(Message::AssistantFallbackLane(lane));
                    }
                    Some(Select::Mode) => {
                        let mode = if index == 1 {
                            crate::skills::AppMode::Build
                        } else {
                            crate::skills::AppMode::Plan
                        };
                        return self.update(Message::SetMode(mode));
                    }
                    None => {}
                }
                Task::none()
            }

            Message::ComposerChanged(value) => {
                self.mention = mention_query(&value).map(|(start, query)| (start, query));
                self.mention_sel = 0;
                self.composer = value;
                Task::none()
            }

            Message::PickMention(index) => {
                self.mention_sel = index;
                self.accept_mention();
                Task::none()
            }

            Message::MentionAccept => {
                self.accept_mention();
                Task::none()
            }

            Message::MentionCancel => {
                self.mention = None;
                Task::none()
            }

            Message::AttachSelection => {
                let selection = self
                    .active
                    .and_then(|index| self.tabs.get(index))
                    .and_then(Tab::doc)
                    .and_then(|doc| {
                        doc.buffer.selection_text().map(|text| {
                            (
                                doc.path
                                    .file_name()
                                    .map(|name| name.to_string_lossy().to_string())
                                    .unwrap_or_default(),
                                text,
                            )
                        })
                    });
                match selection {
                    Some((name, text)) if !text.trim().is_empty() => {
                        if let Some(path) = self
                            .active
                            .and_then(|index| self.tabs.get(index))
                            .map(|tab| tab.path().to_path_buf())
                        {
                            self.attached_allow.insert(path);
                        }
                        self.attached_selection = Some((name, text));
                        self.toast("Selection attached to the next message")
                    }
                    _ => self.toast("Select some text in the editor first"),
                }
            }

            Message::RemoveAttach(index) => {
                if index < self.attached.len() {
                    let path = self.attached.remove(index);
                    self.attached_allow.remove(&path);
                }
                Task::none()
            }

            Message::ClearSelection => {
                self.attached_selection = None;
                Task::none()
            }

            Message::NewChat => {
                if let Some(key) = self.project_key() {
                    if let Some(db) = &self.db {
                        db.clear(&key);
                    }
                    self.messages.clear();
                    self.attached.clear();
                    self.attached_allow.clear();
                    self.attached_selection = None;
                    self.chat_error = None;
                    self.chat_follow = true;
                    self.toast("New conversation started")
                } else {
                    Task::none()
                }
            }

            Message::SendChat => {
                let text = self.composer.trim().to_string();
                if text.is_empty() || self.streaming {
                    return Task::none();
                }
                // "add this as a cmd: <command>" (or `add this as a cmd <command>`)
                if let Some(command) = parse_add_cmd(&text) {
                    self.composer.clear();
                    return self.update(Message::AddCommand(command));
                }
                let Some(sender) = self.chat_tx.clone() else {
                    return self.toast("Chat service is starting — try again in a moment");
                };
                let Some(fallback_model) = self.chat_model.clone() else {
                    return self.toast("No model selected on this lane");
                };

                let (lane, model, num_ctx, temperature, top_p) =
                    if let Some(assistant) = self.assistant() {
                        (
                            self.active_lane(),
                            assistant.model.clone(),
                            assistant.num_ctx.max(4096),
                            assistant.temperature,
                            assistant.top_p,
                        )
                    } else {
                        (self.active_lane(), fallback_model, 32768, 0.8, 0.9)
                    };

                self.composer.clear();
                self.mention = None;
                self.chat_error = None;

                if let (Some(key), Some(db)) = (self.project_key(), &self.db) {
                    db.add(&key, "user", &text);
                }

                self.messages.push(DisplayMessage {
                    role: Role::User,
                    content: text,
                    items: Vec::new(),
                });
                self.messages.push(DisplayMessage {
                    role: Role::Assistant,
                    content: String::new(),
                    items: Vec::new(),
                });
                self.streaming = true;

                let system = format!("{}\n\n{}", self.system_prompt(), self.context_block());
                let mut wire = vec![ChatMessage::system(system)];
                for message in &self.messages {
                    if message.content.is_empty() || message.role == Role::Tool {
                        continue;
                    }
                    wire.push(ChatMessage {
                        role: match message.role {
                            Role::User => "user".into(),
                            Role::Assistant => "assistant".into(),
                            Role::Tool => "tool".into(),
                        },
                        content: message.content.clone(),
                        tool_calls: None,
                        tool_name: None,
                    });
                }

                self.wire = wire.clone();
                self.tool_rounds = 0;

                let definitions = self.tool_definitions();

                let request = ChatRequest {
                    endpoint: self.endpoint_for(lane),
                    model,
                    messages: wire,
                    context_size: num_ctx,
                    temperature,
                    top_p,
                    tools: definitions,
                };

                let send = Task::perform(
                    async move {
                        let _ = sender.send(request).await;
                    },
                    |()| Message::Noop,
                )
                .map(cosmic::Action::App);
                self.chat_follow = true;
                Task::batch([self.snap_chat(), send])
            }

            Message::MicPressed => {
                if let Some(recorder) = self.recorder.take() {
                    self.recording = false;
                    let rate = recorder.rate();
                    let samples = recorder.stop();
                    return Task::perform(stt::transcribe(samples, rate), Message::Transcribed)
                        .map(cosmic::Action::App);
                }

                if !stt::available() {
                    return self.toast("Whisper backend is not running");
                }

                match stt::Recorder::start() {
                    Ok(recorder) => {
                        self.recorder = Some(recorder);
                        self.recording = true;
                        self.toast("Listening… press the mic again to transcribe")
                    }
                    Err(why) => self.toast(format!("Microphone: {why}")),
                }
            }

            Message::Transcribed(result) => {
                self.recording = false;
                match result {
                    Ok(text) if !text.trim().is_empty() => {
                        if !self.composer.is_empty() && !self.composer.ends_with(' ') {
                            self.composer.push(' ');
                        }
                        self.composer.push_str(text.trim());
                        self.toast("Transcription added to the composer")
                    }
                    Ok(_) => self.toast("Heard nothing"),
                    Err(why) => self.toast(format!("STT: {why}")),
                }
            }

            Message::BeginResize(side) => {
                self.resizing = Some(side);
                Task::none()
            }

            Message::Resizing(x) => {
                if self.resizing.is_none() {
                    return Task::none();
                }
                let max = (self.window_width - 44.0 - 480.0).max(260.0);
                let width = x.clamp(260.0, max.min(900.0));
                match self.left_view {
                    LeftView::Files => self.left_width = width,
                    LeftView::Editor => self.editor_width = width,
                }
                Task::none()
            }

            Message::ResetWidth(_side) => {
                match self.left_view {
                    LeftView::Files => self.left_width = 280.0,
                    LeftView::Editor => self.editor_width = 600.0,
                }
                let left = self.left_width;
                let editor = self.editor_width;
                self.persist(move |config| {
                    config.left_width = left;
                    config.editor_width = editor;
                });
                Task::none()
            }

            Message::EndResize => {
                self.resizing = None;
                let left = self.left_width;
                let editor = self.editor_width;
                self.persist(move |config| {
                    config.left_width = left;
                    config.editor_width = editor;
                });
                Task::none()
            }

            Message::HideToBackground => self.minimize(),

            Message::OpenLink(url) => {
                let _ = open::that_detached(url);
                Task::none()
            }

            Message::Quit => {
                if self.tabs.iter().any(Tab::is_dirty) {
                    self.pending_close = Some(PendingClose::QuitAll);
                    Task::none()
                } else {
                    std::process::exit(0);
                }
            }
        }
    }
}

impl AppModel {
    fn persist(&mut self, change: impl FnOnce(&mut Config)) {
        change(&mut self.config);
        if let Some(handle) = &self.cfg_handle
            && let Err(why) = self.config.write_entry(handle)
        {
            eprintln!("failed to save config: {why}");
        }
    }

    fn play_file(&mut self, path: PathBuf) -> Task<cosmic::Action<Message>> {
        self.stop_speaking();
        match std::process::Command::new("paplay").arg(&path).spawn() {
            Ok(child) => {
                self.speaking = Some(child);
                Task::none()
            }
            Err(why) => self.toast(format!("Playback failed: {why}")),
        }
    }

    fn stop_speaking(&mut self) {
        if let Some(mut child) = self.speaking.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn voice_names(&self) -> Vec<String> {
        let names = voice::voices();
        if names.is_empty() {
            vec!["af_heart".to_string()]
        } else {
            names
        }
    }

    fn assistant(&self) -> Option<&Assistant> {
        let id = self.active_assistant.as_ref()?;
        self.assistants.iter().find(|assistant| &assistant.id == id)
    }

    /// Effective lane, falling back (e.g. NAS->local) when the primary is offline.
    fn active_lane(&self) -> usize {
        let primary = self.chat_lane.min(2);
        if self.model_health == ModelHealth::Offline
            && let Some(fallback) = self.assistant().and_then(|a| a.fallback_lane)
        {
            return fallback.min(2);
        }
        primary
    }

    fn endpoint_for(&self, lane: usize) -> String {
        match lane {
            1 => self.config.cpu_endpoint.clone(),
            2 => self.config.nas_endpoint.clone(),
            _ => self.config.gpu_endpoint.clone(),
        }
    }

    fn tool_definitions(&self) -> Vec<serde_json::Value> {
        if !self.tools_enabled {
            return Vec::new();
        }
        let allow_writes = self.effective_allow_writes();
        let build = self.mode.is_build();
        tools::definitions()
            .into_iter()
            .filter(|definition| {
                let name = definition["function"]["name"].as_str().unwrap_or("");
                // Plan mode: read-limited tools only.
                if !build {
                    return crate::skills::READ_ONLY_TOOLS.contains(&name);
                }
                if allow_writes {
                    return true;
                }
                !tools::is_gated_tool(name)
            })
            .collect()
    }

    fn editor_rows(&self) -> usize {
        let line_height = (self.fs(self.config.editor_font_size) * 1.45).max(14.0);
        (((self.window_height - 200.0) / line_height).floor() as usize).clamp(8, 200)
    }

    fn embedding_endpoint(&self) -> String {
        match self.config.embedding_lane {
            1 => self.config.cpu_endpoint.clone(),
            2 => self.config.nas_endpoint.clone(),
            _ => self.config.gpu_endpoint.clone(),
        }
    }

    fn embedding_model(&self) -> String {
        if self.config.embedding_lane == 0 {
            self.config
                .embedding_model
                .rsplit('/')
                .next()
                .unwrap_or(&self.config.embedding_model)
                .to_string()
        } else {
            self.config.embedding_model.clone()
        }
    }

    fn embedding_lane_labels(&self) -> Vec<String> {
        vec![
            format!("GPU · {}", short_endpoint(&self.config.gpu_endpoint)),
            format!("CPU · {}", short_endpoint(&self.config.cpu_endpoint)),
            format!("NAS · {}", short_endpoint(&self.config.nas_endpoint)),
        ]
    }

    fn rag_search(&self, args: &serde_json::Value) -> String {
        if self.permissions.search == permissions::SearchMode::Deny {
            return "error: the permission policy denies search".into();
        }
        let Some(index) = &self.rag else {
            return "No project index yet. Tell the owner to run View → Index project.".into();
        };
        let query = args
            .get("query")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if query.is_empty() {
            return "error: query is required".into();
        }
        let k = args
            .get("top_k")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(4)
            .clamp(1, 10) as usize;

        let vector =
            match rag::embed_blocking(&self.embedding_endpoint(), &self.embedding_model(), query) {
                Ok(vector) => vector,
                Err(why) => return format!("error: embedding failed ({why})"),
            };

        let hits = rag::search_with(index, &vector, query, k);
        if hits.is_empty() {
            return "no matches".into();
        }

        let mut out = String::new();
        for (score, slot) in hits {
            let chunk = &index.chunks[slot];
            if self.permissions.search_allows_content() {
                let snippet: String = chunk.text.chars().take(600).collect();
                out.push_str(&format!(
                    "{}:{}-{} ({score:.2})\n{}\n\n",
                    chunk.path, chunk.start_line, chunk.end_line, snippet
                ));
            } else {
                out.push_str(&format!(
                    "{}:{}-{} ({score:.2})\n",
                    chunk.path, chunk.start_line, chunk.end_line
                ));
            }
        }
        out
    }

    fn finish_tool(&mut self, result: String) -> Task<cosmic::Action<Message>> {
        let Some(pending) = &mut self.pending_tools else {
            return Task::none();
        };
        let index = pending.index;
        let Some(call) = pending.calls.get(index).cloned() else {
            return Task::none();
        };
        let name = call.function.name.clone();
        self.messages.push(DisplayMessage {
            role: Role::Tool,
            // Show the FULL result (and output) so you can see what it did,
            // not just "a command ran". `pending.results` keeps it for the model.
            content: format!("{name}\n{result}"),
            items: Vec::new(),
        });
        if let Some(pending) = &mut self.pending_tools {
            pending.results.push((name, result));
            pending.index += 1;
        }
        self.advance_tools()
    }

    fn advance_tools(&mut self) -> Task<cosmic::Action<Message>> {
        loop {
            let Some(pending) = &self.pending_tools else {
                return Task::none();
            };
            if pending.index >= pending.calls.len() {
                break;
            }
            let call = pending.calls[pending.index].clone();
            let name = call.function.name.clone();
            let args = call.function.arguments.clone();

            if tools::is_gated_tool(&name) && !self.effective_allow_writes() {
                return self.finish_tool(
                    "error: writes and commands are disabled for this assistant".to_string(),
                );
            }

            if !self.mode.is_build() && !crate::skills::READ_ONLY_TOOLS.contains(&name.as_str()) {
                return self.finish_tool(format!(
                    "error: tool `{name}` is not available in Plan mode; switch to Build to make changes"
                ));
            }

            if name == "file.read" {
                let Some(root) = self.project.clone() else {
                    return self.toast("No project root for tool calls");
                };
                let plan = match tools::prepare_read(&root, &args) {
                    Ok(plan) => plan,
                    Err(why) => return self.finish_tool(format!("error: {why}")),
                };
                let key = self.assistant_key();
                match self.permissions.read_decision(&plan.relative) {
                    PermPolicy::Deny => {
                        tools::audit_read(
                            &key,
                            &plan.relative,
                            plan.start,
                            plan.end,
                            "deny",
                            "policy-deny",
                            &plan.reason,
                        );
                        return self.finish_tool(format!(
                            "error: the permission policy denies reading {}",
                            plan.relative
                        ));
                    }
                    PermPolicy::Allow => {
                        tools::audit_read(
                            &key,
                            &plan.relative,
                            plan.start,
                            plan.end,
                            "allow",
                            "policy-allow",
                            &plan.reason,
                        );
                        let result =
                            tools::read_plan(&plan).unwrap_or_else(|why| format!("error: {why}"));
                        return self.finish_tool(result);
                    }
                    PermPolicy::Ask => {
                        if self.mode.is_build() {
                            tools::audit_read(
                                &key,
                                &plan.relative,
                                plan.start,
                                plan.end,
                                "ask",
                                "build-mode",
                                &plan.reason,
                            );
                            let result = tools::read_plan(&plan)
                                .unwrap_or_else(|why| format!("error: {why}"));
                            return self.finish_tool(result);
                        }
                        if self.is_read_allowed(&plan.path) {
                            tools::audit_read(
                                &key,
                                &plan.relative,
                                plan.start,
                                plan.end,
                                "ask",
                                "session-allow",
                                &plan.reason,
                            );
                            let result = tools::read_plan(&plan)
                                .unwrap_or_else(|why| format!("error: {why}"));
                            return self.finish_tool(result);
                        }
                        self.pending_approval = Some(Approval::Read(plan));
                        return Task::none();
                    }
                }
            }

            if name == "dir.list" && self.permissions.deny_listing() {
                return self.finish_tool(
                    "error: the permission policy denies listing directories".to_string(),
                );
            }

            if tools::is_write_tool(&name) && self.permissions.write == PermPolicy::Deny {
                return self
                    .finish_tool("error: the permission policy denies file changes".to_string());
            }

            if tools::is_action_tool(&name) {
                let denied = match name.as_str() {
                    "shell.exec" => self.permissions.exec == PermPolicy::Deny,
                    _ => self.permissions.git == PermPolicy::Deny,
                };
                if denied {
                    return self.finish_tool(
                        "error: the permission policy denies that command".to_string(),
                    );
                }
            }

            if tools::is_write_tool(&name) {
                let Some(root) = self.project.clone() else {
                    return self.toast("No project root for tool calls");
                };
                match tools::prepare_write(&root, &name, &args) {
                    Ok(plan) => {
                        // Saved "always allow" in global config: apply without
                        // re-asking, but still validate + audit every change.
                        if self.permissions.write == PermPolicy::Allow {
                            let outcome = match tools::apply(&plan) {
                                Ok(()) => {
                                    tools::audit(&plan, true);
                                    for tab in &mut self.tabs {
                                        if tab.path() == plan.path
                                            && let Some(doc) = tab.doc_mut()
                                        {
                                            tab::reload_if_clean(doc);
                                        }
                                    }
                                    format!("applied ({} bytes written)", plan.new.len())
                                }
                                Err(why) => {
                                    tools::audit(&plan, false);
                                    format!("error: {why}")
                                }
                            };
                            return self.finish_tool(outcome);
                        }
                        self.pending_approval = Some(Approval::Write(plan));
                        return Task::none();
                    }
                    Err(why) => {
                        return self.finish_tool(format!("error: {why}"));
                    }
                }
            }

            if tools::is_action_tool(&name) {
                let Some(root) = self.project.clone() else {
                    return self.toast("No project root for tool calls");
                };
                match tools::prepare_action(&root, &name, &args) {
                    Ok(plan) => {
                        // Saved "always allow" in global config: run without
                        // re-asking, but still validate + audit every action.
                        let allowed = match name.as_str() {
                            "shell.exec" => self.permissions.exec == PermPolicy::Allow,
                            _ => self.permissions.git == PermPolicy::Allow,
                        };
                        if allowed {
                            self.last_action_tool = Some(name.clone());
                            return Task::perform(tools::run_action(plan), Message::ActionDone)
                                .map(cosmic::Action::App);
                        }
                        self.pending_approval = Some(Approval::Action(plan));
                        return Task::none();
                    }
                    Err(why) => {
                        return self.finish_tool(format!("error: {why}"));
                    }
                }
            }

            // Global tools (no project root needed).
            if name == "web.crawl"
                && args
                    .get("deep")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(true)
            {
                // Deep crawl via gpt-crawler runs off the UI thread.
                let deep_args = args.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || tools::deep_crawl(&deep_args))
                            .await
                            .unwrap_or_else(|why| format!("error: crawl task failed: {why}"))
                    },
                    Message::WebCrawlDone,
                )
                .map(cosmic::Action::App);
            }
            if matches!(
                name.as_str(),
                "web.search" | "web.fetch" | "web.crawl" | "system.check"
            ) {
                return self.finish_tool(tools::execute(
                    &self.project.clone().unwrap_or_default(),
                    &name,
                    &args,
                ));
            }

            let result = if name == "rag.search" {
                self.rag_search(&args)
            } else if name == "knowledge.search" {
                self.knowledge_search(&args)
            } else if name == "knowledge.get" {
                // Fetch a knowledge doc; contained to project unless it's a
                // system-knowledge path already inside the knowledge index.
                let path = args
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let root = self.project.clone().unwrap_or_default();
                tools::execute(&root, "file.read", &serde_json::json!({"path": path}))
            } else {
                let Some(root) = self.project.clone() else {
                    return self.toast("No project root for tool calls");
                };
                match name.as_str() {
                    "search.text" if self.permissions.search == permissions::SearchMode::Deny => {
                        "error: the permission policy denies search".to_string()
                    }
                    "search.text" if !self.permissions.search_allows_content() => {
                        tools::search_locations(&root, &args)
                            .unwrap_or_else(|why| format!("error: {why}"))
                    }
                    "git.diff" if !self.permissions.read_is_open() => {
                        tools::git_diff_stat(&root, &args)
                            .unwrap_or_else(|why| format!("error: {why}"))
                    }
                    _ => tools::execute(&root, &name, &args),
                }
            };
            return self.finish_tool(result);
        }

        // All calls resolved: send the results back to the model.
        let Some(pending) = self.pending_tools.take() else {
            return Task::none();
        };
        for (index, call) in pending.calls.iter().enumerate() {
            let name = call.function.name.clone();
            let result = pending
                .results
                .get(index)
                .map(|(_, result)| result.clone())
                .unwrap_or_default();
            self.wire
                .push(ChatMessage::assistant_tool_calls(vec![call.clone()]));
            self.wire.push(ChatMessage::tool_result(name, result));
        }

        self.messages.push(DisplayMessage {
            role: Role::Assistant,
            content: String::new(),
            items: Vec::new(),
        });
        self.streaming = true;

        let Some(sender) = self.chat_tx.clone() else {
            return Task::none();
        };
        let Some(model) = self.chat_model.clone() else {
            return Task::none();
        };
        let (lane, num_ctx, temperature, top_p) = self
            .assistant()
            .map(|assistant| {
                (
                    assistant.lane.min(2),
                    assistant.num_ctx.max(4096),
                    assistant.temperature,
                    assistant.top_p,
                )
            })
            .unwrap_or((self.chat_lane, 32768, 0.8, 0.9));
        let request = ChatRequest {
            endpoint: self.endpoint_for(lane),
            model,
            messages: self.wire.clone(),
            context_size: num_ctx,
            temperature,
            top_p,
            tools: self.tool_definitions(),
        };
        Task::perform(
            async move {
                let _ = sender.send(request).await;
            },
            |()| Message::Noop,
        )
        .map(cosmic::Action::App)
    }

    fn maybe_selftest(&mut self) -> Task<cosmic::Action<Message>> {
        if !self.selftest
            || !self.messages.is_empty()
            || self.chat_tx.is_none()
            || self.chat_model.is_none()
        {
            return Task::none();
        }
        let custom = std::env::var("COSSI_SELFTEST_PROMPT").ok();
        if custom.is_none()
            && let Some(path) = self
                .project_files
                .iter()
                .find(|path| path.ends_with("README.md"))
                .cloned()
        {
            self.attached.push(path);
        }
        self.composer = custom.unwrap_or_else(|| {
            "Using the attached file, describe this project in one sentence.".to_string()
        });
        <Self as cosmic::Application>::update(self, Message::SendChat)
    }

    fn project_key(&self) -> Option<String> {
        self.project.as_ref().map(project_key)
    }

    fn mention_suggestions(&self) -> Vec<PathBuf> {
        let Some((_, query)) = &self.mention else {
            return Vec::new();
        };
        let root = self.project.clone().unwrap_or_default();
        let needle = query.to_lowercase();

        let mut matches: Vec<(u8, usize, PathBuf)> = self
            .project_files
            .iter()
            .filter_map(|path| {
                let relative = path
                    .strip_prefix(&root)
                    .unwrap_or(path)
                    .display()
                    .to_string()
                    .replace('\\', "/");
                let lower = relative.to_lowercase();
                if !lower.contains(&needle) {
                    return None;
                }
                let rank = if needle.is_empty() {
                    2
                } else if lower.rsplit('/').next().unwrap_or("").starts_with(&needle) {
                    0
                } else if lower.starts_with(&needle) {
                    1
                } else {
                    2
                };
                Some((rank, relative.len(), path.clone()))
            })
            .collect();

        matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        matches
            .into_iter()
            .take(8)
            .map(|(_, _, path)| path)
            .collect()
    }

    fn accept_mention(&mut self) {
        let Some((start, _)) = self.mention.clone() else {
            return;
        };
        let suggestions = self.mention_suggestions();
        let Some(path) = suggestions.get(self.mention_sel).cloned() else {
            return;
        };
        let root = self.project.clone().unwrap_or_default();
        let relative = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .display()
            .to_string();

        let end = start + 1 + self.mention.as_ref().map(|(_, q)| q.len()).unwrap_or(0);
        let end = end.min(self.composer.len());
        let mut composer = String::new();
        composer.push_str(&self.composer[..start]);
        composer.push('@');
        composer.push_str(&relative);
        composer.push(' ');
        composer.push_str(&self.composer[end..]);
        self.composer = composer;

        if !self.attached.contains(&path) {
            self.attached.push(path.clone());
        }
        self.attached_allow.insert(path);
        self.mention = None;
    }

    fn context_block(&self) -> String {
        const PER_FILE: usize = 24_000;
        const TOTAL: usize = 72_000;

        let mut out = String::new();
        let mut budget = TOTAL;

        if let Some(root) = &self.project {
            out.push_str(&format!("Project root: {}\nTop level: ", root.display()));
            let mut names: Vec<String> = self
                .tree
                .as_ref()
                .map(|tree| {
                    tree.entries
                        .iter()
                        .filter(|entry| entry.depth == 0)
                        .map(|entry| {
                            if entry.is_dir {
                                format!("{}/", entry.name)
                            } else {
                                entry.name.clone()
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            names.truncate(40);
            out.push_str(&names.join(", "));
            out.push('\n');
        }

        if let Some((name, text)) = &self.attached_selection {
            let snippet: String = text.chars().take(PER_FILE.min(budget)).collect();
            budget = budget.saturating_sub(snippet.len());
            out.push_str(&format!(
                "\nSelected text from {name}:\n```\n{snippet}\n```\n"
            ));
        }

        for path in &self.attached {
            if budget == 0 {
                break;
            }
            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            let snippet: String = text.chars().take(PER_FILE.min(budget)).collect();
            budget = budget.saturating_sub(snippet.len());
            let relative = self
                .project
                .as_ref()
                .and_then(|root| path.strip_prefix(root).ok())
                .unwrap_or(path)
                .display();
            out.push_str(&format!("\nFile: {relative}\n```\n{snippet}\n```\n"));
        }

        out
    }

    fn context_tokens(&self) -> usize {
        (self.context_block().len() + self.composer.len()) / 4
    }

    fn toast(&mut self, text: impl Into<String>) -> Task<cosmic::Action<Message>> {
        self.toasts
            .push(Toast::new(text).duration(Duration::from_secs(5)))
            .map(cosmic::Action::App)
    }

    fn reload_project(&mut self) -> Task<cosmic::Action<Message>> {
        if let Some(root) = &self.project {
            self.tree = Some(Tree::load(root.clone()));
            self.git.clear();
            return Task::perform(watcher::git_status(root.clone()), Message::GitStatus)
                .map(cosmic::Action::App);
        }
        Task::none()
    }

    fn reload_clean_docs(&mut self) {
        for tab in &mut self.tabs {
            if let Some(doc) = tab.doc_mut() {
                tab::reload_if_clean(doc);
            }
        }
    }

    fn save_tab(&mut self, index: usize) -> Result<String, String> {
        let Some(path) = self.tabs.get(index).map(|tab| tab.path().to_path_buf()) else {
            return Err("no such tab".into());
        };
        let result = {
            let Some(tab) = self.tabs.get_mut(index) else {
                return Err("no such tab".into());
            };
            let Some(doc) = tab.doc_mut() else {
                return Ok(String::new());
            };
            let name = doc
                .path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            tab::save(doc).map(|()| name).map_err(|why| why.to_string())
        };
        if result.is_ok() && self.is_policy_path(&path) {
            self.reload_permissions();
        }
        result
    }

    fn save_active(&mut self) -> Task<cosmic::Action<Message>> {
        let Some(index) = self.active else {
            return Task::none();
        };
        match self.save_tab(index) {
            Ok(name) => self.toast(format!("Saved {name}")),
            Err(why) => self.toast(format!("Save failed: {why}")),
        }
    }

    fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        self.active = match self.active {
            Some(active) if active > index => Some(active - 1),
            Some(active) if active == index => {
                if self.tabs.is_empty() {
                    None
                } else {
                    Some(active.min(self.tabs.len() - 1))
                }
            }
            other => other,
        };
        self.persist_tabs();
    }

    fn persist_tabs(&self) {
        let file = TabsFile {
            paths: self
                .tabs
                .iter()
                .map(|tab| tab.path().display().to_string())
                .collect(),
            active: self.active.unwrap_or(0),
        };
        let Some(dir) = dirs::data_dir().map(|dir| dir.join("cossi")) else {
            return;
        };
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        if let Ok(json) = serde_json::to_string_pretty(&file) {
            let _ = std::fs::write(dir.join("tabs.json"), json);
        }
    }

    /// Global text scale applied to every widget we render ourselves.
    fn fs(&self, base: f32) -> f32 {
        (base * self.config.ui_scale).clamp(8.0, 48.0)
    }

    /// A scaled replacement for `widget::dropdown`, whose value text is fixed
    /// at 14 px by libcosmic and does not follow the app text size.
    fn select(
        &self,
        id: Select,
        options: Vec<String>,
        selected: usize,
    ) -> Element<'static, Message> {
        let size = self.fs(13.0);
        let current = options.get(selected).cloned().unwrap_or_default();

        let button = widget::button::custom(
            widget::row::with_capacity(2)
                .align_y(Alignment::Center)
                .spacing(6)
                .push(widget::text(current).size(size))
                .push(
                    widget::icon(icon::from_name("pan-down-symbolic").into())
                        .size(self.fs(12.0) as u16),
                ),
        )
        .class(cosmic::style::Button::Standard)
        .on_press(Message::ToggleSelect(id));

        let mut column = widget::column::with_capacity(options.len() + 1)
            .spacing(2)
            .push(button);

        if self.open_select == Some(id) {
            for (index, option) in options.into_iter().enumerate() {
                column = column.push(
                    widget::button::custom(widget::text(option).size(size))
                        .width(Length::Fill)
                        .class(if index == selected {
                            cosmic::style::Button::Suggested
                        } else {
                            cosmic::style::Button::Text
                        })
                        .on_press(Message::PickSelect(index)),
                );
            }
        }

        column.into()
    }

    fn menu_bar(&self) -> Element<'_, Message> {
        // Grouped by function (see apps2/docs/apps/menubar.md as the template).
        let roots = [
            (MenuId::File, "File"),
            (MenuId::Edit, "Edit"),
            (MenuId::Assistants, "Assistants"),
            (MenuId::Models, "Models"),
            (MenuId::Knowledge, "Knowledge"),
            (MenuId::Mode, "Mode"),
            (MenuId::View, "View"),
            (MenuId::Help, "Help"),
        ];

        let mut row = widget::row::with_capacity(8).spacing(2);

        for (id, label) in roots {
            let button = widget::button::custom(widget::text(label).size(self.fs(14.0)))
                .class(cosmic::style::Button::MenuRoot)
                .on_press(Message::ToggleMenu(id));

            let element: Element<'_, Message> = if self.open_menu == Some(id) {
                widget::popover(button)
                    .position(widget::popover::Position::Bottom)
                    .popup(self.menu_panel(id))
                    .on_close(Message::CloseMenu)
                    .into()
            } else {
                button.into()
            };

            row = row.push(element);
        }

        row.into()
    }

    fn menu_entries(&self, id: MenuId) -> Vec<MenuEntry> {
        use crate::skills::AppMode;
        match id {
            MenuId::File => vec![
                MenuEntry::Action("Save", MenuAction::Save),
                MenuEntry::Divider,
                MenuEntry::Action("Close tab", MenuAction::CloseTab),
                MenuEntry::Divider,
                MenuEntry::Action("Quit", MenuAction::Quit),
            ],
            MenuId::Edit => vec![
                MenuEntry::Action("Save", MenuAction::Save),
                MenuEntry::Action("Select all", MenuAction::SelectAll),
                MenuEntry::Divider,
                MenuEntry::Action("Find and replace", MenuAction::FindReplace),
                MenuEntry::Action("Go to line", MenuAction::GoToLine),
            ],
            // Assistants: each entry shows the assistant AND its locked model;
            // settings for that assistant live in the settings page.
            MenuId::Assistants => {
                let mut v = vec![MenuEntry::Info(
                    "Switch assistant (model locked)".to_string(),
                )];
                for a in &self.assistants {
                    let active = self.active_assistant.as_deref() == Some(a.id.as_str());
                    v.push(MenuEntry::Dynamic(
                        format!(
                            "{} {} · {}",
                            if active { "✓" } else { " " },
                            a.name,
                            a.model
                        ),
                        Message::UseAssistant(a.id.clone()),
                    ));
                }
                v.push(MenuEntry::Divider);
                v.push(MenuEntry::Dynamic(
                    "New assistant".to_string(),
                    Message::NewAssistant,
                ));
                v.push(MenuEntry::Dynamic(
                    "Assistant settings…".to_string(),
                    Message::OpenSettings,
                ));
                v.push(MenuEntry::Dynamic(
                    "Roleplay panel".to_string(),
                    Message::OpenRoleplay,
                ));
                v.push(MenuEntry::Dynamic(
                    "Unload assistant".to_string(),
                    Message::UnloadAssistant,
                ));
                v
            }
            // Models: base attrs + where it runs (no model swapping).
            MenuId::Models => vec![
                MenuEntry::Info("Model is locked at assistant creation".to_string()),
                MenuEntry::Dynamic("Model / lane settings…".to_string(), Message::OpenSettings),
                MenuEntry::Dynamic("Refresh runtime".to_string(), Message::FetchRuntime),
                MenuEntry::Dynamic(
                    "System check (ports + loaded models)".to_string(),
                    Message::RunSystemCheck,
                ),
                MenuEntry::Info("Only pull/load/start models when told".to_string()),
            ],
            MenuId::Knowledge => vec![
                MenuEntry::Dynamic("Build knowledge".to_string(), Message::BuildKnowledge),
                MenuEntry::Action("Index project (embeddings)", MenuAction::IndexProject),
                MenuEntry::Divider,
                MenuEntry::Action("Permissions", MenuAction::Permissions),
                MenuEntry::Info("web.search = DuckDuckGo · web.crawl = gpt-crawler".to_string()),
            ],
            MenuId::Mode => vec![
                MenuEntry::Dynamic(
                    format!(
                        "{} Plan — read-only + approvals",
                        if !self.mode.is_build() { "✓" } else { " " }
                    ),
                    Message::SetMode(AppMode::Plan),
                ),
                MenuEntry::Dynamic(
                    format!(
                        "{} Build — full access in project",
                        if self.mode.is_build() { "✓" } else { " " }
                    ),
                    Message::SetMode(AppMode::Build),
                ),
            ],
            MenuId::View => vec![
                MenuEntry::Action("Files", MenuAction::Files),
                MenuEntry::Action("Editor", MenuAction::EditorPane),
                MenuEntry::Action("Chat", MenuAction::ToggleChat),
                MenuEntry::Divider,
                MenuEntry::Action("System theme", MenuAction::ThemeSystem),
                MenuEntry::Action("Dark theme", MenuAction::ThemeDark),
                MenuEntry::Action("Light theme", MenuAction::ThemeLight),
                MenuEntry::Divider,
                MenuEntry::Action("Full settings", MenuAction::Settings),
            ],
            MenuId::Help => vec![
                MenuEntry::Action("About CossI", MenuAction::About),
                MenuEntry::Action("Repository", MenuAction::Repository),
            ],
        }
    }

    fn menu_panel(&self, id: MenuId) -> Element<'static, Message> {
        let size = self.fs(13.0);
        let mut column = widget::column::with_capacity(12)
            .spacing(2)
            .padding(6)
            .width(Length::Fixed(230.0));

        for entry in self.menu_entries(id) {
            match entry {
                MenuEntry::Divider => {
                    column = column.push(widget::divider::horizontal::light());
                }
                MenuEntry::Action(label, action) => {
                    column = column.push(
                        widget::button::custom(widget::text(label).size(size))
                            .width(Length::Fill)
                            .class(cosmic::style::Button::MenuItem)
                            .on_press(Message::MenuSelect(action)),
                    );
                }
                MenuEntry::Dynamic(label, message) => {
                    column = column.push(
                        widget::button::custom(widget::text(label.clone()).size(size))
                            .width(Length::Fill)
                            .class(cosmic::style::Button::MenuItem)
                            .on_press(message),
                    );
                }
                MenuEntry::Info(label) => {
                    column = column.push(widget::text::caption(label.clone()).size(self.fs(11.0)));
                }
            }
        }

        widget::container(column)
            .class(cosmic::style::Container::Card)
            .into()
    }

    fn left_rail(&self) -> Element<'_, Message> {
        let files_active = self.left_open && self.left_view == LeftView::Files;
        let editor_active = self.left_open && self.left_view == LeftView::Editor;
        let files_message = if files_active {
            Message::ToggleExplorer
        } else {
            Message::SetLeftView(LeftView::Files)
        };
        let editor_message = if editor_active {
            Message::ToggleExplorer
        } else {
            Message::SetLeftView(LeftView::Editor)
        };

        widget::container(
            widget::column::with_capacity(3)
                .spacing(6)
                .padding([8, 4])
                .align_x(Alignment::Center)
                .push(
                    widget::button::icon(icon::from_name("folder-symbolic"))
                        .on_press(files_message)
                        .tooltip("Files")
                        .class(if files_active {
                            cosmic::style::Button::Suggested
                        } else {
                            cosmic::style::Button::Text
                        }),
                )
                .push(
                    widget::button::icon(icon::from_name("document-edit-symbolic"))
                        .on_press(editor_message)
                        .tooltip("Editor")
                        .class(if editor_active {
                            cosmic::style::Button::Suggested
                        } else {
                            cosmic::style::Button::Text
                        }),
                ),
        )
        .class(cosmic::style::Container::Secondary)
        .width(Length::Fixed(44.0))
        .height(Length::Fill)
        .into()
    }

    fn left_view_width(&self) -> f32 {
        match self.left_view {
            LeftView::Files => self.left_width,
            LeftView::Editor => self.editor_width,
        }
    }

    fn editor_pane_width(&self) -> f32 {
        if self.right_open {
            self.left_view_width()
        } else {
            (self.window_width - 44.0 - 44.0).max(360.0)
        }
    }

    fn left_pane_width(&self) -> Length {
        if self.right_open {
            Length::Fixed(self.left_view_width())
        } else {
            Length::Fill
        }
    }

    fn editor_pane(&self) -> Element<'_, Message> {
        widget::container(self.center_pane())
            .width(self.left_pane_width())
            .height(Length::Fill)
            .into()
    }

    fn explorer_pane(&self) -> Element<'_, Message> {
        let mut column = widget::column::with_capacity(4).spacing(6).padding(10);

        column = column.push(
            widget::row::with_capacity(3)
                .align_y(Alignment::Center)
                .push(widget::text::heading("Files").size(self.fs(16.0)))
                .push(widget::space::horizontal())
                .push(
                    widget::button::icon(icon::from_name("document-new-symbolic"))
                        .on_press(Message::OpenNewFile)
                        .tooltip("New file"),
                )
                .push(
                    widget::button::icon(icon::from_name("folder-new-symbolic"))
                        .on_press(Message::OpenNewFolder)
                        .tooltip("New folder"),
                )
                .push(
                    widget::button::icon(icon::from_name("document-edit-symbolic"))
                        .on_press(Message::OpenRename)
                        .tooltip("Rename"),
                )
                .push(
                    widget::button::icon(icon::from_name("edit-delete-symbolic"))
                        .on_press(Message::OpenDelete)
                        .tooltip("Delete"),
                )
                .push(
                    widget::button::icon(icon::from_name("view-refresh-symbolic"))
                        .on_press(Message::ReloadProject)
                        .tooltip("Reload"),
                )
                .push(
                    widget::button::icon(icon::from_name("go-previous-symbolic"))
                        .on_press(Message::ToggleExplorer)
                        .tooltip("Collapse"),
                ),
        );

        column = column.push(widget::divider::horizontal::light());

        if let Some(tree) = &self.tree {
            let changed = self.git.len();
            let mut meta = widget::row::with_capacity(2).spacing(8);
            meta = meta
                .push(widget::text::caption(tree.root.display().to_string()).size(self.fs(12.0)));
            if changed > 0 {
                meta = meta
                    .push(widget::text::caption(format!("{changed} changed")).size(self.fs(12.0)));
            }
            column = column.push(meta);

            let mut list = widget::column::with_capacity(tree.entries.len()).spacing(1);
            for entry in &tree.entries {
                let badge = self.git.get(&entry.path).map(|code| git_letter(code));
                list = list.push(tree_row(
                    entry,
                    tree.selected.as_deref(),
                    badge,
                    self.config.ui_scale,
                ));
            }
            column = column.push(widget::scrollable(list).height(Length::Fill));
        } else {
            column = column.push(widget::text::caption("No project open").size(self.fs(12.0)));
        }

        widget::container(column)
            .class(cosmic::style::Container::Primary)
            .width(self.left_pane_width())
            .height(Length::Fill)
            .into()
    }

    fn center_pane(&self) -> Element<'_, Message> {
        let Some(tab) = self.active.and_then(|index| self.tabs.get(index)) else {
            return widget::container(self.welcome_pane())
                .class(cosmic::style::Container::Background)
                .width(Length::Fill)
                .height(Length::Fill)
                .into();
        };

        let tab_bar = self.tab_bar();

        let (header_right, body): (Option<Element<Message>>, Element<Message>) = match tab {
            Tab::Code { doc } => {
                let extension = doc
                    .path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or("txt")
                    .to_string();

                let view = editor::view(
                    &doc.buffer,
                    &self.editor_state,
                    self.fs(self.config.editor_font_size),
                    self.editor_pane_width(),
                    self.editor_rows(),
                    self.is_dark(),
                    &extension,
                );

                (
                    Some(
                        widget::button::icon(icon::from_name("document-save-symbolic"))
                            .on_press(Message::SaveDoc)
                            .tooltip("Save (Ctrl+S)")
                            .into(),
                    ),
                    widget::mouse_area(view)
                        .on_press(Message::FocusEditor)
                        .on_enter(Message::EditorEnter)
                        .on_exit(Message::EditorLeave)
                        .into(),
                )
            }
            Tab::Image {
                handle, dims, zoom, ..
            } => {
                let zoom = *zoom;
                let toolbar = widget::row::with_capacity(4)
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .push(widget::button::standard("−").on_press(Message::ImageZoom(-0.25)))
                    .push(
                        widget::text::caption(if zoom <= 0.0 {
                            "fit".to_string()
                        } else {
                            format!("{:.0}%", zoom * 100.0)
                        })
                        .size(self.fs(11.0)),
                    )
                    .push(widget::button::standard("+").on_press(Message::ImageZoom(0.25)))
                    .push(widget::button::standard("Fit").on_press(Message::ImageFit));

                let body: Element<Message> = if zoom <= 0.0 {
                    widget::container(
                        cosmic::iced::widget::image(handle.clone())
                            .content_fit(cosmic::iced::ContentFit::Contain)
                            .width(Length::Fill)
                            .height(Length::Fill),
                    )
                    .padding(12)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
                } else {
                    let width = (dims.0 as f32 * zoom).max(16.0);
                    let height = (dims.1 as f32 * zoom).max(16.0);
                    widget::scrollable(
                        widget::container(
                            cosmic::iced::widget::image(handle.clone())
                                .content_fit(cosmic::iced::ContentFit::Fill)
                                .width(Length::Fixed(width))
                                .height(Length::Fixed(height)),
                        )
                        .padding(12),
                    )
                    .height(Length::Fill)
                    .into()
                };

                (
                    None,
                    widget::column::with_capacity(2)
                        .spacing(6)
                        .padding(8)
                        .push(toolbar)
                        .push(body)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into(),
                )
            }
        };

        let mut header = widget::row::with_capacity(3)
            .align_y(Alignment::Center)
            .spacing(8)
            .padding([6, 12])
            .push(widget::text::caption(tab.tooltip()).size(self.fs(12.0)))
            .push(widget::space::horizontal());

        if let Some(control) = header_right {
            header = header.push(control);
        }

        widget::container(
            widget::column::with_capacity(4)
                .push(tab_bar)
                .push(widget::divider::horizontal::light())
                .push(header)
                .push(body),
        )
        .class(cosmic::style::Container::Background)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    fn tab_bar(&self) -> Element<'_, Message> {
        let mut row = widget::row::with_capacity(self.tabs.len() + 1)
            .spacing(2)
            .padding([4, 6]);

        for (index, tab) in self.tabs.iter().enumerate() {
            let label = if tab.is_dirty() {
                format!("{} •", tab.title())
            } else {
                tab.title()
            };

            let active = self.active == Some(index);
            let content = widget::row::with_capacity(2)
                .align_y(Alignment::Center)
                .spacing(4)
                .push(widget::icon(icon::from_name(tab.icon()).into()).size(self.fs(13.0) as u16))
                .push(widget::text(label).size(self.fs(12.0)));

            let button = widget::button::custom(content)
                .on_press(Message::ActivateDoc(index))
                .class(if active {
                    cosmic::style::Button::Suggested
                } else {
                    cosmic::style::Button::Text
                });

            row = row.push(button).push(
                widget::button::icon(icon::from_name("window-close-symbolic"))
                    .on_press(Message::CloseDoc(index))
                    .tooltip("Close (Ctrl+W)"),
            );
        }

        row.push(widget::space::horizontal()).into()
    }

    fn welcome_pane(&self) -> Element<'_, Message> {
        let project_line = self
            .project
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "No project selected".to_string());

        let files = self.tree.as_ref().map(Tree::top_level_count).unwrap_or(0);

        let body = widget::column::with_capacity(8)
            .spacing(14)
            .padding(48)
            .max_width(680.0)
            .push(widget::text::title1("CossI").size(self.fs(30.0)))
            .push(widget::text::body(
                "A workbench for coding with local models. Files and the editor live on the left; chat is in the centre.",
            )
            .size(self.fs(14.0)))
            .push(widget::divider::horizontal::light())
            .push(
                widget::row::with_capacity(2)
                    .spacing(12)
                    .push(widget::text::caption("Project").size(self.fs(12.0)))
                    .push(widget::text(project_line)),
            )
            .push(
                widget::row::with_capacity(2)
                    .spacing(12)
                    .push(widget::text::caption("Top level").size(self.fs(12.0)))
                    .push(widget::text(format!("{files} entries"))),
            )
            .push(widget::text::caption(
                "Pick a file in the explorer to edit it. Ctrl+S saves; the explorer updates as files change on disk.",
            )
            .size(self.fs(12.0)));

        widget::container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    }

    fn chat_strip(&self) -> Element<'_, Message> {
        widget::container(
            widget::column::with_capacity(2)
                .spacing(8)
                .padding(6)
                .align_x(Alignment::Center)
                .push(self.model_status())
                .push(
                    widget::button::icon(icon::from_name("chat-symbolic"))
                        .on_press(Message::ToggleChat)
                        .tooltip("Show chat"),
                ),
        )
        .class(cosmic::style::Container::Secondary)
        .width(Length::Fixed(44.0))
        .height(Length::Fill)
        .into()
    }

    fn chat_pane(&self) -> Element<'_, Message> {
        let choices = self.model_choices();
        let model_names: Vec<String> = choices.iter().map(|choice| choice.label.clone()).collect();
        let model_index = choices
            .iter()
            .position(|choice| {
                choice.lane == self.chat_lane
                    && self.chat_model.as_deref() == Some(choice.name.as_str())
            })
            .or(if model_names.is_empty() {
                None
            } else {
                Some(0)
            });

        let header = widget::row::with_capacity(4)
            .align_y(Alignment::Center)
            .spacing(6)
            .push(self.model_status())
            .push(widget::text::heading("Chat").size(self.fs(16.0)))
            .push(widget::space::horizontal())
            .push(
                widget::button::icon(icon::from_name("go-next-symbolic"))
                    .on_press(Message::ToggleChat)
                    .tooltip("Collapse"),
            );

        let assistant_names: Vec<String> = self
            .assistants
            .iter()
            .map(|assistant| assistant.name.clone())
            .collect();
        let assistant_index = self.active_assistant.as_ref().and_then(|id| {
            self.assistants
                .iter()
                .position(|assistant| &assistant.id == id)
        });

        let pickers = widget::row::with_capacity(4)
            .align_y(Alignment::Center)
            .spacing(6)
            .push(self.select(
                Select::Assistant,
                assistant_names,
                assistant_index.unwrap_or(0),
            ))
            .push(self.select(Select::Model, model_names, model_index.unwrap_or(0)))
            .push(
                widget::button::icon(icon::from_name("view-refresh-symbolic"))
                    .on_press(Message::FetchModels)
                    .tooltip("Refresh models"),
            )
            .push(
                widget::button::icon(icon::from_name("view-list-symbolic"))
                    .on_press(Message::IndexProject)
                    .tooltip(match &self.rag {
                        Some(index) => format!("Re-index ({} chunks)", index.chunks.len()),
                        None => "Index project".to_string(),
                    }),
            )
            .push(
                widget::button::icon(icon::from_name("audio-speakers-symbolic"))
                    .on_press(Message::SpeakLast)
                    .tooltip("Speak last reply (Kokoro)"),
            )
            .push(if self.speaking.is_some() {
                widget::button::icon(icon::from_name("media-playback-stop-symbolic"))
                    .on_press(Message::StopSpeaking)
                    .tooltip("Stop speaking")
            } else {
                widget::button::icon(icon::from_name("media-playback-stop-symbolic"))
                    .on_press(Message::StopSpeaking)
                    .tooltip("Nothing playing")
            })
            .push(
                widget::button::icon(icon::from_name("system-run-symbolic"))
                    .on_press(Message::ToggleTools)
                    .tooltip("Read tools")
                    .class(if self.tools_enabled {
                        cosmic::style::Button::Suggested
                    } else {
                        cosmic::style::Button::Text
                    }),
            );

        let mut list = widget::column::with_capacity(self.messages.len() + 2)
            .spacing(10)
            .padding([8, 4]);

        if self.messages.is_empty() {
            list = list
                .push(
                    widget::text::body("Ask about the project, or paste an error.")
                        .size(self.fs(14.0)),
                )
                .push(
                    widget::text::caption(format!(
                        "{} · {} · {}",
                        ollama::short_model_name(self.chat_model.as_deref().unwrap_or("no model")),
                        ollama::lane_label(self.chat_lane),
                        self.lane_endpoint()
                    ))
                    .size(self.fs(12.0)),
                );
        }

        for message in &self.messages {
            list = list.push(message_bubble(
                message,
                self.fs(self.config.chat_font_size),
                self.fs(12.0),
                self.is_dark(),
            ));
        }

        if self.streaming {
            list = list.push(widget::text::caption("CossI is thinking…").size(self.fs(12.0)));
        }

        if let Some(error) = &self.chat_error {
            list = list.push(widget::text::caption(format!("Error: {error}")).size(self.fs(12.0)));
        }

        let mut composer = widget::column::with_capacity(5).spacing(6).padding(10);

        {
            let mut chips: Vec<Element<Message>> = Vec::with_capacity(self.attached.len() + 2);

            for (index, path) in self.attached.iter().enumerate() {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                chips.push(
                    widget::container(
                        widget::row::with_capacity(2)
                            .align_y(Alignment::Center)
                            .spacing(2)
                            .push(widget::text(name).size(self.fs(11.0)))
                            .push(
                                widget::button::icon(icon::from_name("window-close-symbolic"))
                                    .on_press(Message::RemoveAttach(index))
                                    .tooltip("Remove"),
                            ),
                    )
                    .class(cosmic::style::Container::Card)
                    .padding([0u16, 4])
                    .into(),
                );
            }

            if let Some((name, text)) = &self.attached_selection {
                chips.push(
                    widget::container(
                        widget::row::with_capacity(2)
                            .align_y(Alignment::Center)
                            .spacing(2)
                            .push(
                                widget::text(format!("{} · {} chars", name, text.len()))
                                    .size(self.fs(11.0)),
                            )
                            .push(
                                widget::button::icon(icon::from_name("window-close-symbolic"))
                                    .on_press(Message::ClearSelection)
                                    .tooltip("Remove"),
                            ),
                    )
                    .class(cosmic::style::Container::Card)
                    .padding([0u16, 4])
                    .into(),
                );
            }

            composer = composer.push(widget::row::with_children(chips).spacing(4).wrap());
        }

        let suggestions = self.mention_suggestions();
        let show_suggestions = self.mention.is_some() && !suggestions.is_empty();
        let mut panel = widget::column::with_capacity(suggestions.len()).spacing(1);
        if show_suggestions {
            panel = panel.padding(4);
            let root = self.project.clone().unwrap_or_default();

            for (index, path) in suggestions.iter().enumerate() {
                let relative = path
                    .strip_prefix(&root)
                    .unwrap_or(path)
                    .display()
                    .to_string();
                panel = panel.push(
                    widget::button::custom(widget::text(relative).size(self.fs(12.0)))
                        .width(Length::Fill)
                        .class(if index == self.mention_sel {
                            cosmic::style::Button::Suggested
                        } else {
                            cosmic::style::Button::Text
                        })
                        .on_press(Message::PickMention(index)),
                );
            }
        }

        composer = composer.push(
            widget::container(panel)
                .class(cosmic::style::Container::Card)
                .width(Length::Fill),
        );

        composer = composer.push(
            widget::text_input("Message CossI…  (@ to attach a file)", &self.composer)
                .id(cosmic::iced::widget::Id::new(COMPOSER_ID))
                .on_input(Message::ComposerChanged)
                .on_focus(Message::FocusComposer)
                .on_submit(|_| {
                    if self.mention.is_some() {
                        Message::MentionAccept
                    } else {
                        Message::SendChat
                    }
                })
                .size(self.fs(14.0))
                .width(Length::Fill),
        );

        composer = composer.push(
            widget::row::with_capacity(6)
                .align_y(Alignment::Center)
                .spacing(6)
                .push(self.select(
                    Select::Mode,
                    vec!["Plan".to_string(), "Build".to_string()],
                    if self.mode.is_build() { 1 } else { 0 },
                ))
                .push(
                    widget::button::icon(icon::from_name(if self.recording {
                        "media-record-symbolic"
                    } else {
                        "audio-input-microphone-symbolic"
                    }))
                    .on_press(Message::MicPressed)
                    .tooltip(if self.recording {
                        "Stop recording (Super STT)"
                    } else {
                        "Dictate (Super STT)"
                    }),
                )
                .push(
                    widget::button::icon(icon::from_name("mail-attachment-symbolic"))
                        .on_press(Message::AttachSelection)
                        .tooltip("Attach editor selection"),
                )
                .push(
                    widget::button::icon(icon::from_name("edit-clear-symbolic"))
                        .on_press(Message::NewChat)
                        .tooltip("New conversation"),
                )
                .push(widget::space::horizontal())
                .push(
                    widget::text::caption(format!("~{} tokens", self.context_tokens()))
                        .size(self.fs(10.0)),
                )
                .push(widget::button::suggested("Send").on_press(Message::SendChat)),
        );

        let mut transcript = widget::column::with_capacity(2).spacing(4).push(
            widget::scrollable(list)
                .id(cosmic::iced::widget::Id::new(CHAT_SCROLL_ID))
                .on_scroll(|viewport| Message::ChatScrolled(viewport.relative_offset().y))
                .height(Length::Fill),
        );
        if !self.chat_follow {
            transcript = transcript.push(
                widget::container(
                    widget::button::standard("Jump to latest ↓").on_press(Message::JumpToLatest),
                )
                .padding([0, 0, 6, 0])
                .align_x(Alignment::Center)
                .width(Length::Fill),
            );
        }

        widget::container(
            widget::column::with_capacity(9)
                .spacing(6)
                .padding(10)
                .push(header)
                .push(widget::divider::horizontal::light())
                .push(pickers)
                .push(widget::divider::horizontal::light())
                .push(transcript)
                .push(widget::divider::horizontal::light())
                .push(composer),
        )
        .class(cosmic::style::Container::Background)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    fn model_choices(&self) -> Vec<ollama::ModelChoice> {
        ollama::build_model_choices(&self.lane_models)
    }

    fn model_status(&self) -> Element<'_, Message> {
        if self.streaming {
            return widget::tooltip::tooltip(
                widget::progress_bar::indeterminate_circular().size(16.0),
                widget::text("Thinking").size(self.fs(11.0)),
                widget::tooltip::Position::Bottom,
            )
            .into();
        }

        let (color, label) = match self.model_health {
            ModelHealth::Ready => (
                cosmic::iced::Color::from_rgb(0.30, 0.78, 0.45),
                "Model ready",
            ),
            ModelHealth::Warm => (
                cosmic::iced::Color::from_rgb(0.95, 0.75, 0.25),
                "Model warm — not loaded",
            ),
            ModelHealth::Offline => (
                cosmic::iced::Color::from_rgb(0.92, 0.35, 0.35),
                "Model offline",
            ),
            ModelHealth::Unknown => (
                cosmic::iced::Color::from_rgb(0.55, 0.57, 0.62),
                "Checking model…",
            ),
        };

        let dot = widget::container(widget::space::horizontal())
            .width(Length::Fixed(10.0))
            .height(Length::Fixed(10.0))
            .style(
                move |_theme: &cosmic::Theme| cosmic::iced::widget::container::Style {
                    background: Some(color.into()),
                    border: cosmic::iced::Border {
                        radius: 10.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            );

        widget::tooltip::tooltip(
            dot,
            widget::text(label).size(self.fs(11.0)),
            widget::tooltip::Position::Bottom,
        )
        .into()
    }

    fn assistant_key(&self) -> String {
        self.active_assistant
            .clone()
            .unwrap_or_else(|| "default".to_string())
    }

    fn reload_permissions(&mut self) {
        let store = permissions::Store::load(self.project.as_deref());
        let assistant = self.active_assistant.clone();
        if store.error.is_none() {
            self.permissions = store.effective(assistant.as_deref());
            self.permissions_error = None;
        } else {
            self.permissions_error = store.error.clone();
        }
        self.policy_store = store;
        self.apply_mode();
    }

    /// Apply `AppMode` on top of policy-derived permissions.
    /// Plan: force write/exec/git deny. Build: upgrade ask->allow but never
    /// override an explicit deny. Root-containment + secrets stay regardless.
    fn apply_mode(&mut self) {
        use permissions::Policy;
        match self.mode {
            crate::skills::AppMode::Plan => {
                self.permissions.write = Policy::Deny;
                self.permissions.exec = Policy::Deny;
                self.permissions.git = Policy::Deny;
            }
            crate::skills::AppMode::Build => {
                if self.permissions.write != Policy::Deny {
                    self.permissions.write = Policy::Allow;
                }
                if self.permissions.exec != Policy::Deny {
                    self.permissions.exec = Policy::Allow;
                }
                if self.permissions.git != Policy::Deny {
                    self.permissions.git = Policy::Allow;
                }
                self.permissions.list = Policy::Allow;
                // Build: reads allowed too (secret-like files + explicit deny still win).
                self.permissions.read.default = Policy::Allow;
            }
        }
    }

    /// Append a learned item to the app's global knowledge store.
    fn knowledge_add(&mut self, item: &str) {
        let Some(dir) = dirs::data_dir().map(|d| d.join("cossi").join("knowledge")) else {
            return;
        };
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("learned.md");
        if let Ok(mut existing) = std::fs::read_to_string(&path) {
            existing.push_str(&format!("\n- {item}\n"));
            let _ = std::fs::write(&path, existing);
        } else {
            let _ = std::fs::write(&path, format!("# Learned\n\n- {item}\n"));
        }
    }

    /// Sources to embed for knowledge: per-assistant + playground + opencode + skills + gpt-crawler.
    fn knowledge_sources(&self) -> Vec<String> {
        let mut v = Vec::new();
        if let Some(a) = self.assistant() {
            v.extend(a.knowledge_paths.clone());
        }
        if let Ok(home) = std::env::var("HOME") {
            // Curated sublist — NOT all ~900 skills, NOT 3JS/3dApps (left for later).
            for sub in [
                "coder",
                "manager",
                "manager-web",
                "media_gen",
                "multi_chat",
                "talk2me",
                "vstudio",
            ] {
                v.push(format!("{home}/dev/playground/apps/{sub}"));
            }
            v.push(format!("{home}/dev/playground/apps2"));
            v.push(format!("{home}/dev/playground/apps2/docs"));
            v.push(format!("{home}/dev/playground/apps2/skills"));
            v.push(format!("{home}/dev/playground/scripts"));
            v.push(format!("{home}/dev/playground/docs"));
            v.push(format!("{home}/.opencode/plan"));
            v.push(format!("{home}/.claude/skills"));
            v.push(format!("{home}/.config/opencode/skills"));
            v.push(format!("{home}/Applications/gpt-crawler-main"));
        }
        v
    }

    /// `knowledge.search`: search the system-knowledge index, fall back to project rag.
    fn knowledge_search(&self, args: &serde_json::Value) -> String {
        let query = args
            .get("query")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if query.is_empty() {
            return "error: query is required".into();
        }
        let k = args
            .get("top_k")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(4)
            .clamp(1, 10) as usize;
        let vector =
            match rag::embed_blocking(&self.embedding_endpoint(), &self.embedding_model(), query) {
                Ok(v) => v,
                Err(why) => return format!("error: embedding failed ({why})"),
            };
        let mut out = String::new();
        // knowledge base first
        if let Some(index) = &self.knowledge {
            for (score, slot) in rag::search_with(index, &vector, query, k) {
                let c = &index.chunks[slot];
                out.push_str(&format!(
                    "[kb] {}:{}-{} ({score:.2})\n{}\n\n",
                    c.path,
                    c.start_line,
                    c.end_line,
                    c.text.chars().take(600).collect::<String>()
                ));
            }
        }
        // then project rag
        if out.is_empty()
            && let Some(index) = &self.rag
        {
            for (score, slot) in rag::search_with(index, &vector, query, k) {
                let c = &index.chunks[slot];
                out.push_str(&format!(
                    "[project] {}:{}-{} ({score:.2})\n{}\n\n",
                    c.path,
                    c.start_line,
                    c.end_line,
                    c.text.chars().take(600).collect::<String>()
                ));
            }
        }
        if out.is_empty() {
            "no matches".into()
        } else {
            out
        }
    }

    /// Re-select the project root (e.g. single-instance relaunch on a directory).
    fn set_project(&mut self, root: std::path::PathBuf) {
        let root = root.canonicalize().unwrap_or(root);
        if !root.is_dir() {
            return;
        }
        self.project = Some(root.clone());
        self.tree = Some(Tree::load(root.clone()));
        self.watcher = watcher::spawn(root.clone());
        self.rag = None;
        self.index_job = None;
        self.reload_permissions();
        let saved = root.display().to_string();
        self.persist(move |config| config.last_project = saved);
    }

    /// Whether writes/commands may run (assistant tools + mode).
    fn effective_allow_writes(&self) -> bool {
        self.allow_writes || self.mode.is_build()
    }

    fn blur_editor(&mut self) {
        self.editor_state.focused = false;
        cosmic::widget::text_input::notify_focus_change();
    }

    fn snap_chat(&mut self) -> Task<cosmic::Action<Message>> {
        if !self.chat_follow {
            return Task::none();
        }
        self.chat_snapped = true;
        let task: Task<Message> = cosmic::iced::widget::scrollable::snap_to(
            cosmic::iced::widget::Id::new(CHAT_SCROLL_ID),
            cosmic::iced::widget::scrollable::RelativeOffset {
                x: None,
                y: Some(1.0),
            },
        );
        task.map(cosmic::Action::App)
    }

    fn is_policy_path(&self, path: &Path) -> bool {
        self.policy_store.is_policy_path(path)
    }

    fn is_read_allowed(&self, path: &Path) -> bool {
        self.attached_allow.contains(path)
            || self
                .read_allow
                .get(&self.assistant_key())
                .is_some_and(|allowed| allowed.contains(path))
    }

    fn approve_read_path(&mut self, path: &Path, relative: &str) {
        // Remember for this session…
        self.read_allow
            .entry(self.assistant_key())
            .or_default()
            .insert(path.to_path_buf());
        // …and persist the approval to the app's global config so the owner
        // is only asked once. Secret-like denials still take precedence.
        let global = self.policy_store.global_path.clone();
        match permissions::grant_read_allow(&global, relative) {
            Ok(()) => self.reload_permissions(),
            Err(why) => {
                self.permissions_error = Some(format!("could not save read permission: {why}"));
            }
        }
    }

    fn fetch_all_models(&self) -> Task<cosmic::Action<Message>> {
        let endpoints = [
            self.config.gpu_endpoint.clone(),
            self.config.cpu_endpoint.clone(),
            self.config.nas_endpoint.clone(),
        ];
        let mut tasks = Vec::new();
        for (lane, endpoint) in endpoints.into_iter().enumerate() {
            tasks.push(
                Task::perform(ollama::list_models(endpoint), move |result| {
                    Message::ModelsLoaded(lane, result)
                })
                .map(cosmic::Action::App),
            );
        }
        Task::batch(tasks)
    }

    fn lane_endpoint(&self) -> String {
        match self.chat_lane {
            1 => self.config.cpu_endpoint.clone(),
            2 => self.config.nas_endpoint.clone(),
            _ => self.config.gpu_endpoint.clone(),
        }
    }

    fn system_prompt(&self) -> String {
        let project = self
            .project
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "an unknown directory".to_string());

        let assistant = self.assistant();
        let name = assistant.map(|a| a.name.as_str()).unwrap_or("CossI");

        let mut sections: Vec<String> = Vec::new();

        // Base identity + project.
        sections.push(format!(
            "You are {name}, an AI assistant inside the CossI native COSMIC desktop app. The active project root is {project}. Be concise and practical. When you show code, use fenced blocks with a language tag."
        ));

        // Per-assistant overrides (previously stored but never applied).
        if let Some(assistant) = assistant {
            let custom = assistant.system_prompt.trim();
            if !custom.is_empty() {
                sections.push(format!("Assistant instructions:\n{custom}"));
            }
        }

        // Skills that actually work, merged with per-assistant extras.
        let extra_skills = assistant.map(|a| a.skills.as_str()).unwrap_or("");
        sections.push(crate::skills::skills_section(extra_skills));

        // Loops + tools that actually work.
        let tool_names: Vec<String> = self
            .tool_definitions()
            .iter()
            .filter_map(|definition| definition["function"]["name"].as_str().map(str::to_string))
            .collect();
        sections.push(crate::skills::loops_section(
            &tool_names,
            self.tools_enabled,
            self.effective_allow_writes(),
        ));
        sections.push(crate::skills::mode_section(self.mode, &project));

        // Honesty / verification rules.
        sections.push(
            "Permissions: file contents are permission-gated. file.read may pause for the owner to approve; once the owner approves a read it is remembered and not asked again. search.text or rag.search return locations only unless content search is allowed. If a read is denied, ask which files the owner wants to share. Never invent file contents, tool results, or test output. Write/command actions are permission-gated and approvals are remembered in global config; every action is audited."
                .to_string(),
        );
        sections.push(
            "Do not say a job is done, a change is applied, or a check passed unless you actually performed it and verified the result (for example, the tool returned success and you re-read the changed state). If you cannot verify, say so plainly instead of claiming completion."
                .to_string(),
        );
        sections.push(
            "Check the knowledge base first: use knowledge.search / knowledge.get (and rag.search) BEFORE telling the owner you can't do something or asking them. You are capable of searching the internet to find out why something is failing (web.search / web.fetch / web.crawl) and of reading the relevant docs; do that before asking."
                .to_string(),
        );
        sections.push(
            "MODELS: NEVER pull, download, load, start or stop a model or service unless the owner explicitly tells you to. Do not run `ollama pull`, pull-recommended-models.sh, download-comfy-models.sh, refresh-app-ollama.sh, nas-*-start.sh, start-pop-ollama.sh or any start script on your own. system.check is read-only: it reports ports and loaded models, it does NOT start anything. Call system.check before any model action you ARE told to do, and never stack a large model on top of an already loaded one (unload first)."
                .to_string(),
        );

        sections.join("\n\n")
    }

    fn status_bar(&self) -> Element<'_, Message> {
        let path = self
            .active
            .and_then(|index| self.tabs.get(index))
            .map(|tab| tab.path().display().to_string())
            .or_else(|| self.project.as_ref().map(|path| path.display().to_string()))
            .unwrap_or_else(|| "No project".to_string());

        let jobs = match self.jobs.latest_running() {
            Some(job) => format!("{}: {}", job.kind.label(), job.title),
            None => "Ready".to_string(),
        };

        let changes = if self.git.is_empty() {
            String::new()
        } else {
            format!("{} changed", self.git.len())
        };

        widget::container(
            widget::row::with_capacity(6)
                .align_y(Alignment::Center)
                .spacing(12)
                .padding([4, 10])
                .push(widget::text::caption(path).size(self.fs(12.0)))
                .push(widget::space::horizontal())
                .push(widget::text::caption(changes).size(self.fs(12.0)))
                .push(
                    widget::text::caption(format!("Ln {}, Col {}", self.cursor.0, self.cursor.1))
                        .size(self.fs(12.0)),
                )
                .push(
                    widget::text::caption(match &self.rag {
                        Some(index) => format!("index: {} chunks", index.chunks.len()),
                        None => "index: none".to_string(),
                    })
                    .size(self.fs(12.0)),
                )
                .push(widget::text::caption(jobs).size(self.fs(12.0)))
                .push(
                    widget::text::caption(format!("theme: {}", self.config.theme.label()))
                        .size(self.fs(12.0)),
                )
                .push(
                    widget::text::caption(format!("v{}", env!("CARGO_PKG_VERSION")))
                        .size(self.fs(12.0)),
                ),
        )
        .class(cosmic::style::Container::Primary)
        .width(Length::Fill)
        .into()
    }

    fn is_dark(&self) -> bool {
        self.core.system_theme().cosmic().is_dark
    }

    fn settings_row<'a>(
        &'a self,
        title: &'static str,
        description: Option<&'static str>,
        control: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let mut labels = widget::column::with_capacity(2)
            .spacing(2)
            .width(Length::Fill)
            .push(widget::text(title).size(self.fs(14.0)));

        if let Some(description) = description {
            labels = labels.push(widget::text::caption(description).size(self.fs(11.0)));
        }

        widget::row::with_capacity(2)
            .align_y(Alignment::Center)
            .spacing(8)
            .padding([6, 0])
            .push(labels)
            .push(control)
            .into()
    }

    fn settings_row_owned<'a>(
        &'a self,
        title: String,
        description: Option<String>,
        control: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let mut labels = widget::column::with_capacity(2)
            .spacing(2)
            .width(Length::Fill)
            .push(widget::text(title).size(self.fs(14.0)));

        if let Some(description) = description {
            labels = labels.push(widget::text::caption(description).size(self.fs(11.0)));
        }

        widget::row::with_capacity(2)
            .align_y(Alignment::Center)
            .spacing(8)
            .padding([6, 0])
            .push(labels)
            .push(control)
            .into()
    }

    fn settings_section<'a>(
        &'a self,
        title: &'static str,
        rows: Vec<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        let mut column = widget::column::with_capacity(rows.len() + 1)
            .spacing(4)
            .push(widget::text::heading(title).size(self.fs(15.0)));

        for row in rows {
            column = column.push(row);
        }

        column.into()
    }

    fn roleplay_view(&self) -> Element<'_, Message> {
        let mut column = widget::column::with_capacity(10).spacing(10);

        let names: Vec<String> = self
            .roleplay
            .characters
            .iter()
            .map(|c| format!("{} · {}", c.name, c.role))
            .collect();
        column = column.push(self.select(Select::RoleplayCharacter, names, self.roleplay.active));
        column = column.push(
            widget::text::caption(format!("characters: {}", self.roleplay.source))
                .size(self.fs(11.0)),
        );
        if let Some(error) = &self.roleplay.load_error {
            column = column.push(widget::text::caption(error.clone()).size(self.fs(11.0)));
        }

        if let Some(c) = self.roleplay.character() {
            let mut card = widget::column::with_capacity(8).spacing(4);
            card = card.push(widget::text::heading(c.name.clone()).size(self.fs(16.0)));
            card = card.push(widget::text(c.role.clone()).size(self.fs(13.0)));
            for line in [&c.bio, &c.archetype, &c.vibe, &c.traits, &c.tips, &c.genre] {
                if !line.trim().is_empty() {
                    card = card.push(widget::text::caption(line.clone()).size(self.fs(11.0)));
                }
            }
            card = card.push(
                widget::text::caption(format!(
                    "model: {} · lane: {} · words: {}-{} · turns: {}",
                    if c.model.is_empty() {
                        "(app model)"
                    } else {
                        &c.model
                    },
                    c.lane,
                    c.min_words
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "any".into()),
                    c.max_words
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "any".into()),
                    c.turns
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "10".into()),
                ))
                .size(self.fs(11.0)),
            );
            column = column.push(
                widget::container(card)
                    .class(cosmic::style::Container::Card)
                    .padding(10)
                    .width(Length::Fill),
            );

            column = column.push(widget::text::heading("Emotions").size(self.fs(14.0)));
            for (index, e) in c.emotions.iter().enumerate() {
                let label = format!("{} {}", e.emoji, e.label);
                column = column.push(
                    widget::row::with_capacity(3)
                        .align_y(Alignment::Center)
                        .spacing(6)
                        .push(
                            widget::toggler(e.enabled)
                                .on_toggle(move |value| Message::RoleplayEmotion(index, value)),
                        )
                        .push(widget::text(label).size(self.fs(12.0)))
                        .push(widget::slider(
                            0.0..=100.0,
                            e.intensity as f32,
                            move |value| Message::RoleplayIntensity(index, value as u8),
                        )),
                );
            }
            column = column.push(
                widget::text::caption(format!(
                    "Fixed boundaries always apply ({} rules): adults, consensual, fade to black, respect stop/pause, never write your words, no speaker labels.",
                    roleplay::FIXED_BOUNDARIES.len()
                ))
                .size(self.fs(11.0)),
            );
        }

        let mut transcript =
            widget::column::with_capacity(self.roleplay.turns.len() + 1).spacing(6);
        for turn in &self.roleplay.turns {
            let who = match turn.role {
                RoleplayRole::User => "You",
                RoleplayRole::Assistant => self
                    .roleplay
                    .character()
                    .map(|c| c.name.as_str())
                    .unwrap_or("Character"),
            };
            transcript = transcript.push(
                widget::container(
                    widget::column::with_capacity(2)
                        .spacing(2)
                        .push(widget::text::caption(who.to_string()).size(self.fs(11.0)))
                        .push(widget::text(turn.content.clone()).size(self.fs(13.0))),
                )
                .width(Length::Fill),
            );
        }
        column = column.push(widget::scrollable(transcript).height(Length::Fixed(240.0)));

        if let Some(error) = &self.roleplay.error {
            column = column.push(widget::text::caption(error.clone()).size(self.fs(11.0)));
        }

        column = column.push(
            widget::text_input("Say something…", &self.roleplay.composer)
                .on_input(Message::RoleplayComposer)
                .on_submit(|_| Message::RoleplaySend)
                .size(self.fs(13.0))
                .width(Length::Fill),
        );
        column = column.push(
            widget::row::with_capacity(3)
                .spacing(6)
                .push(
                    widget::button::suggested(if self.roleplay.streaming {
                        "Speaking…"
                    } else {
                        "Send"
                    })
                    .on_press(Message::RoleplaySend),
                )
                .push(widget::button::standard("Reset scene").on_press(Message::RoleplayReset))
                .push(
                    widget::button::standard("Reload characters").on_press(Message::OpenRoleplay),
                ),
        );
        column.into()
    }

    fn permissions_view(&self) -> Element<'_, Message> {
        let assistant = self
            .assistant()
            .map(|assistant| assistant.name.clone())
            .unwrap_or_else(|| "default".to_string());

        let global_path = self.policy_store.global_path.display().to_string();
        let project_path = self
            .policy_store
            .project_path
            .as_ref()
            .map(|path| path.display().to_string());

        let mut policy = String::new();
        policy.push_str(&format!(
            "read default: {}\n",
            self.permissions.read.default.label()
        ));
        for (glob, decision) in self.permissions.read.globs() {
            policy.push_str(&format!("{glob}: {}\n", decision.label()));
        }
        policy.push_str(&format!("list: {}\n", self.permissions.list.label()));
        policy.push_str(&format!("search: {}\n", self.permissions.search.label()));
        policy.push_str(&format!("write: {}\n", self.permissions.write.label()));
        policy.push_str(&format!("exec: {}\n", self.permissions.exec.label()));
        policy.push_str(&format!("git: {}", self.permissions.git.label()));

        let mut global_actions = widget::row::with_capacity(2).spacing(6);
        global_actions = global_actions
            .push(widget::button::standard("Edit JSON").on_press(Message::EditPermissions(false)));
        global_actions = global_actions
            .push(widget::button::destructive("Reset global").on_press(Message::ResetPermissions));

        let mut project_actions = widget::row::with_capacity(1).spacing(6);
        if project_path.is_some() {
            project_actions = project_actions.push(
                widget::button::standard("Edit JSON").on_press(Message::EditPermissions(true)),
            );
        }

        let mut rows = Vec::new();
        let global_note = if self.policy_store.global_exists {
            global_path
        } else {
            format!("{global_path} (missing; safe defaults in effect)")
        };
        rows.push(self.settings_row_owned(
            "Global policy".to_string(),
            Some(global_note),
            global_actions.into(),
        ));
        let project_note = match project_path {
            Some(path) if self.policy_store.project_exists => path,
            Some(path) => format!("{path} (missing; inherits global)"),
            None => "No project open".to_string(),
        };
        rows.push(self.settings_row_owned(
            "Project override".to_string(),
            Some(project_note),
            project_actions.into(),
        ));
        rows.push(self.settings_row_owned(
            format!("Effective for {assistant}"),
            Some("Reads ask once then remember; writes/actions persist allow; secrets stay denied".to_string()),
            widget::button::standard("Reload")
                .on_press(Message::ReloadPermissions)
                .into(),
        ));

        let mut view = widget::column::with_capacity(4)
            .spacing(12)
            .push(self.settings_section("Policy files", rows));

        if let Some(error) = &self.permissions_error {
            view = view.push(
                widget::container(
                    widget::column::with_capacity(2)
                        .spacing(4)
                        .push(widget::text::heading("Policy error").size(self.fs(14.0)))
                        .push(widget::text(error).size(self.fs(12.0))),
                )
                .class(cosmic::style::Container::Card)
                .padding(10)
                .width(Length::Fill),
            );
        }

        view = view.push(self.settings_section(
            "Effective policy",
            vec![
                widget::container(
                    widget::text(policy)
                        .font(cosmic::font::mono())
                        .size(self.fs(12.0)),
                )
                .padding(8)
                .class(cosmic::style::Container::Card)
                .width(Length::Fill)
                .into(),
                widget::text::caption(
                    "Globs: `*` stays inside a folder, `**` crosses folders. The most specific match wins; ties prefer deny, then ask. write/exec/git accept ask or deny.",
                )
                .size(self.fs(11.0))
                .into(),
            ],
        ));

        view.into()
    }

    fn settings_view(&self) -> Element<'_, Message> {
        let theme_options: Vec<String> = ThemeChoice::ALL
            .iter()
            .map(|c| c.label().to_string())
            .collect();
        let close_options: Vec<String> = CloseAction::ALL
            .iter()
            .map(|c| c.label().to_string())
            .collect();
        let policy_options: Vec<String> = NotifyPolicy::ALL
            .iter()
            .map(|c| c.label().to_string())
            .collect();
        let syntax_options: Vec<String> = SYNTAX_THEMES.iter().map(|s| (*s).to_string()).collect();
        let syntax_index = SYNTAX_THEMES
            .iter()
            .position(|name| *name == self.config.syntax_theme)
            .unwrap_or(0);

        let appearance = self.settings_section(
            "Appearance",
            vec![
                self.settings_row(
                    "Theme",
                    Some("System follows your COSMIC light/dark setting"),
                    self.select(Select::Theme, theme_options, self.config.theme.index()),
                ),
                self.settings_row(
                    "App text size",
                    Some("Scales every surface in CossI immediately"),
                    widget::slider(0.85..=1.4, self.config.ui_scale, Message::SetUiScale).into(),
                ),
                self.settings_row(
                    "Editor text size",
                    Some("Code, gutter and tab labels"),
                    widget::slider(
                        10.0..=28.0,
                        self.config.editor_font_size,
                        Message::SetEditorFont,
                    )
                    .into(),
                ),
                self.settings_row(
                    "Chat text size",
                    Some("Messages and markdown"),
                    widget::slider(
                        10.0..=24.0,
                        self.config.chat_font_size,
                        Message::SetChatFont,
                    )
                    .into(),
                ),
                self.settings_row(
                    "Syntax colours",
                    Some("Code highlighting palette"),
                    self.select(Select::Syntax, syntax_options, syntax_index),
                ),
            ],
        );

        let window_section = self.settings_section(
            "Window",
            vec![
                self.settings_row(
                    "Close button",
                    Some("Hide keeps CossI running and watching the project"),
                    self.select(
                        Select::CloseAction,
                        close_options,
                        self.config.close_action.index(),
                    ),
                ),
                self.settings_row(
                    "Notifications",
                    Some("Desktop notifications when work finishes"),
                    widget::button::standard("Test")
                        .on_press(Message::TestNotification)
                        .into(),
                ),
            ],
        );

        let notify_section = self.settings_section(
            "Notify me",
            vec![
                self.settings_row(
                    "Policy",
                    None,
                    self.select(
                        Select::Policy,
                        policy_options,
                        self.config.notify_policy.index(),
                    ),
                ),
                self.settings_row(
                    "AI replies",
                    None,
                    widget::toggler(self.config.notify_ai)
                        .on_toggle(Message::ToggleNotifyAi)
                        .into(),
                ),
                self.settings_row(
                    "Long-running jobs",
                    None,
                    widget::toggler(self.config.notify_jobs)
                        .on_toggle(Message::ToggleNotifyJobs)
                        .into(),
                ),
            ],
        );

        let mut assistant_rows: Vec<Element<'_, Message>> = Vec::new();
        for assistant in &self.assistants {
            let active = self.active_assistant.as_deref() == Some(assistant.id.as_str());
            assistant_rows.push(
                self.settings_row_owned(
                    assistant.name.clone(),
                    Some(format!(
                        "{} · {} · tools {}",
                        ollama::lane_label(assistant.lane),
                        assistant.model,
                        assistant.tools
                    )),
                    widget::row::with_capacity(3)
                        .spacing(6)
                        .push(
                            widget::button::standard(if active { "Active" } else { "Use" })
                                .on_press(Message::UseAssistant(assistant.id.clone())),
                        )
                        .push(
                            widget::button::standard("Edit")
                                .on_press(Message::EditAssistant(assistant.id.clone())),
                        )
                        .push(
                            widget::button::destructive("Delete")
                                .on_press(Message::DeleteAssistant(assistant.id.clone())),
                        )
                        .into(),
                ),
            );
        }
        assistant_rows.push(
            self.settings_row_owned(
                "Unload assistant".to_string(),
                Some("Clears this assistant's running conversation (only on unload)".to_string()),
                widget::button::destructive("Unload")
                    .on_press(Message::UnloadAssistant)
                    .into(),
            ),
        );
        assistant_rows.push(
            self.settings_row_owned(
                "New assistant".to_string(),
                Some("Name, model, parameters, skills, voice and tools".to_string()),
                widget::button::standard("New")
                    .on_press(Message::NewAssistant)
                    .into(),
            ),
        );

        if let Some(draft) = &self.editing_assistant {
            let lane_index = draft.lane.min(2);
            let tool_index = match draft.tools.as_str() {
                "none" => 0,
                "read" => 1,
                _ => 2,
            };
            let voice_names = voice::voices();
            let voice_index = voice_names
                .iter()
                .position(|name| name == &draft.kokoro_voice)
                .unwrap_or(0);

            assistant_rows.push(
                self.settings_row_owned(
                    "Name".to_string(),
                    None,
                    widget::text_input("Assistant name", &draft.name)
                        .on_input(Message::AssistantName)
                        .size(self.fs(13.0))
                        .width(Length::Fixed(220.0))
                        .into(),
                ),
            );
            assistant_rows.push(
                self.settings_row_owned(
                    "Model".to_string(),
                    Some("Exact Ollama tag, e.g. qwen3.5:4b".to_string()),
                    widget::text_input("model tag", &draft.model)
                        .on_input(Message::AssistantModel)
                        .size(self.fs(13.0))
                        .width(Length::Fixed(220.0))
                        .into(),
                ),
            );
            assistant_rows.push(self.settings_row_owned(
                "Lane".to_string(),
                None,
                self.select(
                    Select::AssistantLane,
                    vec!["GPU".into(), "CPU".into(), "NAS".into()],
                    lane_index,
                ),
            ));
            assistant_rows.push(self.settings_row_owned(
                "Fallback lane".to_string(),
                Some("Where this locked model runs if the primary lane is offline (e.g. NAS busy -> local)".to_string()),
                self.select(
                    Select::AssistantFallbackLane,
                    vec!["None".to_string(), "GPU".to_string(), "CPU".to_string(), "NAS".to_string()],
                    draft.fallback_lane.map(|l| l.min(2) + 1).unwrap_or(0),
                ),
            ));
            assistant_rows.push(self.settings_row_owned(
                "Tools".to_string(),
                Some("Write, exec and git tools always ask for approval".to_string()),
                self.select(
                    Select::AssistantTools,
                    vec!["none".into(), "read".into(), "write".into()],
                    tool_index,
                ),
            ));
            assistant_rows.push(
                self.settings_row_owned(
                    "Context".to_string(),
                    Some(format!("{} tokens", draft.num_ctx)),
                    widget::slider(
                        4096.0..=131072.0,
                        draft.num_ctx as f32,
                        Message::AssistantCtx,
                    )
                    .into(),
                ),
            );
            assistant_rows.push(self.settings_row_owned(
                "Temperature".to_string(),
                Some(format!("{:.2}", draft.temperature)),
                widget::slider(0.0..=1.5, draft.temperature, Message::AssistantTemp).into(),
            ));
            assistant_rows.push(
                self.settings_row_owned(
                    "Voice".to_string(),
                    Some("Speak replies with this assistant's voice".to_string()),
                    widget::toggler(draft.voice)
                        .on_toggle(Message::AssistantVoice)
                        .into(),
                ),
            );
            assistant_rows.push(self.settings_row_owned(
                "Kokoro voice".to_string(),
                None,
                self.select(Select::AssistantVoiceName, voice_names, voice_index),
            ));
            assistant_rows.push(
                self.settings_row_owned(
                    "Skills".to_string(),
                    Some("Comma-separated working skills added to the prompt".to_string()),
                    widget::text_input("skills", &draft.skills)
                        .on_input(Message::AssistantSkills)
                        .size(self.fs(13.0))
                        .width(Length::Fixed(220.0))
                        .into(),
                ),
            );
            assistant_rows.push(
                self.settings_row_owned(
                    "System prompt".to_string(),
                    None,
                    widget::text_input("system prompt", &draft.system_prompt)
                        .on_input(Message::AssistantPrompt)
                        .size(self.fs(13.0))
                        .width(Length::Fixed(220.0))
                        .into(),
                ),
            );
            assistant_rows.push(
                self.settings_row_owned(
                    "Editing".to_string(),
                    Some(format!("Unsaved changes to {}", draft.name)),
                    widget::row::with_capacity(2)
                        .spacing(6)
                        .push(widget::button::suggested("Save").on_press(Message::AssistantSave))
                        .push(widget::button::standard("Cancel").on_press(Message::AssistantCancel))
                        .into(),
                ),
            );
        }

        let assistants_section = self.settings_section("Assistants", assistant_rows);

        let voice_names = self.voice_names();
        let voice_index = voice_names
            .iter()
            .position(|name| name == &self.config.voice_name)
            .unwrap_or(0);

        let voice_section = self.settings_section(
            "Voice",
            vec![
                self.settings_row_owned(
                    "Speak replies".to_string(),
                    Some(if voice::available() {
                        "Kokoro ready — fully local, no browser voice".to_string()
                    } else {
                        "Kokoro engine not found (see RESUME.md)".to_string()
                    }),
                    widget::toggler(self.config.auto_speak)
                        .on_toggle(Message::ToggleAutoSpeak)
                        .into(),
                ),
                self.settings_row(
                    "Voice",
                    Some("Voice packs in ~/.local/share/cossi/kokoro/voices"),
                    self.select(Select::Voice, voice_names, voice_index),
                ),
                self.settings_row(
                    "Speed",
                    None,
                    widget::slider(0.6..=1.6, self.config.voice_speed, Message::SetVoiceSpeed)
                        .into(),
                ),
                self.settings_row(
                    "Test",
                    Some(if self.tts_busy {
                        "Synthesizing…"
                    } else {
                        "Say a sample line"
                    }),
                    widget::button::standard("Test voice")
                        .on_press(Message::TestVoice)
                        .into(),
                ),
            ],
        );

        let retrieval_section = self.settings_section(
            "Retrieval",
            vec![
                self.settings_row(
                    "Embedding lane",
                    Some("Where embeddings are computed; GPU is much faster"),
                    self.select(
                        Select::EmbeddingLane,
                        self.embedding_lane_labels(),
                        self.config.embedding_lane.min(2),
                    ),
                ),
                self.settings_row(
                    "Index",
                    Some(match &self.rag {
                        Some(_index) => "Re-index after large changes",
                        None => "No index yet for this project",
                    }),
                    widget::button::standard(match &self.rag {
                        Some(index) => format!("Re-index ({} chunks)", index.chunks.len()),
                        None => "Index project".to_string(),
                    })
                    .on_press(Message::IndexProject)
                    .into(),
                ),
            ],
        );

        let mut runtime_rows: Vec<Element<'_, Message>> = Vec::new();
        if self.runtime.is_empty() {
            runtime_rows.push(
                self.settings_row(
                    "Loaded models",
                    Some("Nothing resident on any lane"),
                    widget::button::standard("Refresh")
                        .on_press(Message::FetchRuntime)
                        .into(),
                ),
            );
        }
        for (lane, model) in &self.runtime {
            let vram = model.size_vram as f64 / 1_073_741_824.0;
            let remaining = chrono::DateTime::parse_from_rfc3339(&model.expires_at)
                .map(|expiry| {
                    let seconds = expiry.with_timezone(&chrono::Utc) - chrono::Utc::now();
                    format!("expires in {}m", seconds.num_minutes().max(0))
                })
                .unwrap_or_default();
            let deadline = self
                .kill_at
                .get(&model.name)
                .map(|deadline| deadline.saturating_duration_since(Instant::now()).as_secs());
            let action: Element<'_, Message> = if let Some(seconds) = deadline {
                widget::text::caption(format!("kill in {seconds}s"))
                    .size(self.fs(11.0))
                    .into()
            } else {
                widget::button::standard("Kill in 5m")
                    .on_press(Message::MarkKill(*lane, model.name.clone()))
                    .into()
            };

            runtime_rows.push(
                self.settings_row_owned(
                    format!("{} · {}", ollama::lane_label(*lane), model.name),
                    Some(format!("{vram:.2} GB VRAM · {remaining}")),
                    widget::row::with_capacity(2)
                        .spacing(6)
                        .push(action)
                        .push(
                            widget::button::destructive("Unload")
                                .on_press(Message::UnloadModel(*lane, model.name.clone())),
                        )
                        .into(),
                ),
            );
        }

        let runtime_section = self.settings_section("Runtime", runtime_rows);

        let permissions_section = self.settings_section(
            "Permissions",
            vec![
                self.settings_row(
                    "Model permissions",
                    Some("Read, write, exec and git rules in JSON"),
                    widget::button::standard("Open")
                        .on_press(Message::OpenPermissions)
                        .into(),
                ),
                self.settings_row(
                    "Knowledge",
                    Some("Collect playground + opencode + skills + per-agent knowledge; build embeddings"),
                    widget::button::standard("Build knowledge")
                        .on_press(Message::BuildKnowledge)
                        .into(),
                ),
            ],
        );

        let about_section = self.settings_section(
            "About",
            vec![
                self.settings_row(
                    "CossI",
                    Some("Cosmic AI coding workbench"),
                    widget::button::standard("About")
                        .on_press(Message::OpenAbout)
                        .into(),
                ),
            ],
        );

        let mut column = widget::column::with_capacity(10).spacing(18).padding(4);
        // Plan / Build capability toggle.
        {
            let plan_active = !self.mode.is_build();
            let build_active = self.mode.is_build();
            column = column.push(
                widget::container(
                    widget::column::with_capacity(2)
                        .spacing(6)
                        .push(widget::text::heading("Mode").size(self.fs(14.0)))
                        .push(
                            widget::text(format!(
                                "{} — {}",
                                self.mode.label(),
                                if build_active {
                                    "full access inside the project"
                                } else {
                                    "read-only + approvals"
                                }
                            ))
                            .size(self.fs(12.0)),
                        )
                        .push(
                            widget::row::with_capacity(2)
                                .spacing(6)
                                .push(
                                    if plan_active {
                                        widget::button::suggested("Plan")
                                    } else {
                                        widget::button::standard("Plan")
                                    }
                                    .on_press(Message::SetMode(crate::skills::AppMode::Plan)),
                                )
                                .push(
                                    if build_active {
                                        widget::button::suggested("Build")
                                    } else {
                                        widget::button::standard("Build")
                                    }
                                    .on_press(Message::SetMode(crate::skills::AppMode::Build)),
                                ),
                        ),
                )
                .class(cosmic::style::Container::Card)
                .padding(10)
                .width(Length::Fill),
            );
        }

        // Surface config / database problems that used to be silently swallowed.
        for (title, error) in [
            ("Config error", &self.config_error),
            ("Database error", &self.db_error),
        ] {
            if let Some(error) = error {
                column = column.push(
                    widget::container(
                        widget::column::with_capacity(2)
                            .spacing(4)
                            .push(widget::text::heading(title).size(self.fs(14.0)))
                            .push(widget::text(error.clone()).size(self.fs(12.0))),
                    )
                    .class(cosmic::style::Container::Card)
                    .padding(10)
                    .width(Length::Fill),
                );
            }
        }
        column
            .push(appearance)
            .push(window_section)
            .push(notify_section)
            .push(assistants_section)
            .push(voice_section)
            .push(retrieval_section)
            .push(runtime_section)
            .push(permissions_section)
            .push(about_section)
            .into()
    }
}

/// Parse "add this as a cmd ..." intents from the composer.
fn parse_add_cmd(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let triggers = [
        "add this as a cmd",
        "add as cmd",
        "add this as a command",
        "add as command",
    ];
    for trigger in triggers {
        if let Some(idx) = lower.find(trigger) {
            let rest = text[idx + trigger.len()..]
                .trim_start_matches([':', ' ', ',', '-'])
                .trim();
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    None
}

/// Keyboard shortcuts that must work even while the editor has focus.
fn key_handler(
    event: cosmic::iced::Event,
    _status: cosmic::iced::event::Status,
    _window: window::Id,
) -> Option<Message> {
    use cosmic::iced::keyboard;

    let cosmic::iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event
    else {
        return None;
    };

    if !modifiers.command() {
        if matches!(key, keyboard::Key::Named(keyboard::key::Named::Escape)) {
            return Some(Message::MentionCancel);
        }
        return Some(Message::EditorKey(keyboard::Event::KeyPressed {
            modified_key: key.clone(),
            key,
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }));
    }

    match key {
        keyboard::Key::Character(character) => match character.as_str() {
            "s" => Some(Message::SaveDoc),
            "w" => Some(Message::CloseTab),
            "f" => Some(Message::OpenFind),
            "g" => Some(Message::OpenGoToLine),
            "p" => Some(Message::OpenPermissions),
            other => {
                if let Some(digit) = other.chars().next().and_then(|c| c.to_digit(10))
                    && (1..=9).contains(&digit)
                {
                    return Some(Message::ActivateDoc(digit as usize - 1));
                }
                Some(Message::EditorKey(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Character(character.clone()),
                    modified_key: keyboard::Key::Character(character.clone()),
                    physical_key: keyboard::key::Physical::Unidentified(
                        keyboard::key::NativeCode::Unidentified,
                    ),
                    location: keyboard::Location::Standard,
                    modifiers,
                    text: None,
                    repeat: false,
                }))
            }
        },
        keyboard::Key::Named(keyboard::key::Named::Tab) => Some(if modifiers.shift() {
            Message::PrevTab
        } else {
            Message::NextTab
        }),
        _ => None,
    }
}

/// Wheel events scroll the editor when it has focus.
fn wheel_handler(
    event: cosmic::iced::Event,
    _status: cosmic::iced::event::Status,
    _window: window::Id,
) -> Option<Message> {
    use cosmic::iced::mouse;

    let cosmic::iced::Event::Mouse(mouse::Event::WheelScrolled { delta }) = event else {
        return None;
    };

    let lines = match delta {
        mouse::ScrollDelta::Lines { y, .. } => (y * 3.0) as i32,
        mouse::ScrollDelta::Pixels { y, .. } => (y / 20.0) as i32,
    };

    (lines != 0).then_some(Message::EditorWheel(-lines))
}

/// Pointer tracking used while a panel divider is being dragged.
fn track_pointer(
    event: cosmic::iced::Event,
    _status: cosmic::iced::event::Status,
    _window: window::Id,
) -> Option<Message> {
    use cosmic::iced::mouse;

    match event {
        cosmic::iced::Event::Mouse(mouse::Event::CursorMoved { position }) => {
            Some(Message::Resizing(position.x))
        }
        cosmic::iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
            Some(Message::EndResize)
        }
        _ => None,
    }
}

/// A thin draggable divider between panels.
fn resize_handle(side: Side, _dark: bool) -> Element<'static, Message> {
    use cosmic::iced::mouse;

    let bar = widget::container(widget::divider::vertical::default())
        .width(Length::Fixed(1.0))
        .height(Length::Fill);

    let hit_area = widget::container(bar)
        .width(Length::Fixed(7.0))
        .height(Length::Fill)
        .align_x(Alignment::Center);

    widget::mouse_area(hit_area)
        .interaction(mouse::Interaction::ResizingHorizontally)
        .on_press(Message::BeginResize(side))
        .on_double_press(Message::ResetWidth(side))
        .into()
}

fn git_letter(code: &str) -> &'static str {
    if code.contains("??") {
        "U"
    } else if code.contains('D') {
        "D"
    } else if code.contains('A') {
        "A"
    } else if code.contains('R') {
        "R"
    } else {
        "M"
    }
}

fn tree_row<'a>(
    entry: &'a crate::tree::Entry,
    selected: Option<&'a Path>,
    badge: Option<&'static str>,
    scale: f32,
) -> Element<'a, Message> {
    let indent = 8 + entry.depth as u16 * 14;

    let glyph = if entry.is_dir {
        if entry.expanded {
            "folder-open-symbolic"
        } else {
            "folder-symbolic"
        }
    } else {
        "text-x-generic-symbolic"
    };

    let mut row = widget::row::with_capacity(3)
        .align_y(Alignment::Center)
        .spacing(6)
        .push(widget::icon(icon::from_name(glyph).into()).size((16.0 * scale) as u16))
        .push(widget::text(entry.name.clone()).size(13.0 * scale));

    if let Some(badge) = badge {
        row = row.push(
            widget::container(widget::text(badge).size(10.0 * scale))
                .class(cosmic::style::Container::Card)
                .padding([0u16, 4]),
        );
    }

    if entry.is_dir && !entry.empty_dir {
        row = row.push(widget::space::horizontal()).push(
            widget::icon(
                icon::from_name(if entry.expanded {
                    "pan-down-symbolic"
                } else {
                    "pan-end-symbolic"
                })
                .into(),
            )
            .size((12.0 * scale) as u16),
        );
    }

    let is_selected = selected == Some(entry.path.as_path());
    let message = if entry.is_dir {
        Message::ToggleDir(entry.path.clone())
    } else {
        Message::FileClicked(entry.path.clone())
    };

    let button = widget::button::custom(row)
        .on_press(message)
        .width(Length::Fill)
        .class(if is_selected {
            cosmic::style::Button::Suggested
        } else {
            cosmic::style::Button::Text
        });

    widget::container(button)
        .padding([1u16, 0, 1, indent])
        .width(Length::Fill)
        .into()
}

fn tabs_json_path() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| dir.join("cossi").join("tabs.json"))
}

fn load_tabs_file() -> TabsFile {
    let Some(path) = tabs_json_path() else {
        return TabsFile::default();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return TabsFile::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn mention_query(text: &str) -> Option<(usize, String)> {
    let index = text.rfind('@')?;
    if let Some(previous) = text[..index].chars().last()
        && !previous.is_whitespace()
    {
        return None;
    }
    let after = &text[index + 1..];
    if after.chars().any(char::is_whitespace) {
        return None;
    }
    Some((index, after.to_string()))
}

fn collect_files(root: &Path) -> Vec<PathBuf> {
    const MAX_FILES: usize = 6000;

    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.filter_map(Result::ok) {
            if files.len() >= MAX_FILES {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !crate::tree::skipped(&name) && !name.starts_with('.') {
                    stack.push(entry.path());
                }
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
    }

    files.sort();
    files
}

fn short_endpoint(endpoint: &str) -> String {
    endpoint
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .to_string()
}

fn message_bubble<'a>(
    message: &'a DisplayMessage,
    size: f32,
    caption_size: f32,
    dark: bool,
) -> Element<'a, Message> {
    let role = match message.role {
        Role::User => "You",
        Role::Assistant => "CossI",
        Role::Tool => "tool",
    };

    if message.role == Role::Tool {
        return widget::container(
            widget::column::with_capacity(2)
                .spacing(2)
                .push(widget::text::caption("tool").size(caption_size * 0.9))
                .push(
                    widget::text(message.content.clone())
                        .font(cosmic::font::mono())
                        .size(caption_size * 0.95)
                        .wrapping(cosmic::iced::widget::text::Wrapping::Word),
                ),
        )
        .class(cosmic::style::Container::Primary)
        .padding([6, 8])
        .width(Length::Fill)
        .into();
    }

    let content: Element<'a, Message> = match message.role {
        Role::Assistant if !message.items.is_empty() => {
            markdown_element(&message.items, size, dark)
        }
        _ => widget::text(message.content.clone())
            .size(size)
            .wrapping(cosmic::iced::widget::text::Wrapping::Word)
            .into(),
    };

    widget::container(
        widget::column::with_capacity(2)
            .spacing(4)
            .push(widget::text::caption(role).size(caption_size))
            .push(content),
    )
    .class(cosmic::style::Container::Card)
    .padding(10)
    .width(Length::Fill)
    .into()
}

fn markdown_element<'a>(
    items: &'a [cosmic::widget::markdown::Item],
    size: f32,
    dark: bool,
) -> Element<'a, Message> {
    use cosmic::widget::markdown;

    let palette = if dark {
        cosmic::iced::theme::Palette::DARK
    } else {
        cosmic::iced::theme::Palette::LIGHT
    };
    let settings = markdown::Settings::with_text_size(size, markdown::Style::from_palette(palette));
    let element: Element<'a, String> = markdown::view(items, settings);
    element.map(Message::OpenLink)
}

fn is_attachable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.len() <= 1_048_576)
        .unwrap_or(false)
        && std::fs::read_to_string(path).is_ok()
}

fn knowledge_dir() -> std::path::PathBuf {
    dirs::data_dir()
        .map(|d| d.join("cossi").join("knowledge"))
        .unwrap_or_else(|| std::path::PathBuf::from(".cossi-knowledge"))
}

fn merge_rag(mut a: rag::RagIndex, b: rag::RagIndex) -> rag::RagIndex {
    a.chunks.extend(b.chunks);
    a
}
