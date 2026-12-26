use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use iced::keyboard::{self, Event as KeyEvent, Key, key::Named};
use iced::widget::operation::{self, RelativeOffset};
use iced::widget::{Id, button, canvas, column, container, image, row, space, text};
use iced::{Alignment, Color, Element, Length, Subscription, Task, Theme, time};
use shadowing_audio::{
    AudioClock, AudioDevicesInfo, AudioPlayer, MicRecorder, query_audio_devices,
};
use shadowing_core::{
    AppPaths, Database, MediaItem, NewSegment, NewTake, Segment, Take, UiLanguage, WordToken,
    now_rfc3339,
};
use shadowing_dict::{
    TranslationResult, normalize_lang_code, translate_text, translation_cache_key,
};
use shadowing_dsp::{
    ComparisonReport, MonoAudio, StressLevel, analyze_phrase_prosody, compare_speech,
    compute_waveform, extract_pitch_contour, read_wav,
};
use shadowing_media::{
    ToolAvailability, VideoDecoder, WindowedVideoDecoder, YoutubeQuality, check_cli_tools,
    extract_thumbnail,
};
use shadowing_stt::{
    WhisperModelKind, download_model, find_preferred_installed_model, parse_subtitle_file,
    transcribe_wav_16k,
};
use uuid::Uuid;

use crate::canvas_deck::{DeckData, DeckRecordingOverlay, DeckViewMode};
use crate::coaching::MetricKind;
use crate::demo::create_demo_media;
use crate::jobs::{ImportedMedia, import_local_job, import_youtube_job};
use crate::style::{
    ACCENT, BG_DEEP, BG_PAGE, FONT_MEDIUM, FONT_MONO, HAIRLINE, RADIUS_CARD, SEMANTIC_DANGER,
    TEXT_PRIMARY, TEXT_SECONDARY, hairline_divider, keycap, status_dot, studio_theme,
    subtle_btn_style, tab_button,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveJobKind {
    YoutubeImport,
    LocalImport,
    WhisperTranscribe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Library,
    Studio,
    Models,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PracticeMode {
    Phrase,
    Stream,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenMode {
    Native,
    UserTake,
    AbCompare,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecordStartMode {
    #[default]
    CountIn,
    Voice,
    Instant,
}

impl RecordStartMode {
    pub fn as_setting(self) -> &'static str {
        match self {
            Self::CountIn => "count_in",
            Self::Voice => "voice",
            Self::Instant => "instant",
        }
    }

    pub fn from_setting(raw: &str) -> Self {
        match raw.trim().trim_matches('"') {
            "voice" => Self::Voice,
            "instant" => Self::Instant,
            _ => Self::CountIn,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RecordingPhase {
    Idle,
    CountIn {
        started_at: Instant,
    },
    WaitingForVoice {
        armed_at: Instant,
        voice_hits: u8,
        noise_floor_rms: f32,
        noise_samples: u16,
    },
    Active {
        guide_started_at: Instant,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlindMode {
    Off,
    Masked,
    AudioOnly,
}

impl BlindMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::Masked,
            Self::Masked => Self::AudioOnly,
            Self::AudioOnly => Self::Off,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    SwitchTab(Tab),
    ToggleLanguage,
    YoutubeUrlChanged(String),
    SetYoutubeQuality(YoutubeQuality),
    ImportYoutubeClicked,
    ImportLocalClicked,
    LocalFilePicked(Option<PathBuf>),
    MediaImported(Result<ImportedMedia, String>),
    MediaOpened(u64, String, Result<Arc<MonoAudio>, String>),
    DeckComputed(u64, DeckData),
    TakeAnalyzed {
        req_id: u64,
        segment_id: i64,
        audio_path: String,
        duration_ms: u64,
        report: Box<ComparisonReport>,
    },
    CreateDemoClicked,
    OpenMedia(String),
    DeleteMedia(String),
    ThumbnailReady(String, PathBuf),
    ImportSubtitlesClicked(String),
    SubtitlesFilePicked(String, Option<PathBuf>),
    SubtitlesParsed(String, Result<Vec<NewSegment>, String>),
    TranscribeCurrentClicked,
    TranscriptionFinished(String, Result<Vec<NewSegment>, String>),
    SelectSegment(usize),
    MergeWithNextSegment,
    PrevSegment,
    NextSegment,
    TogglePlayPause,
    ToggleLoop,
    SetPracticeMode(PracticeMode),
    SetSpeed(f32),
    SetListenMode(ListenMode),
    SetRecordStartMode(RecordStartMode),
    CycleBlindMode,
    ClickWord(usize),
    ExpandSelectionLeft,
    ExpandSelectionRight,
    TranslateFullPhrase,
    SetTargetLang(String),
    ClearTranslation,
    TranslationFinished(u64, Result<TranslationResult, String>),
    ToggleSubtitleSearch,
    SubtitleQueryChanged(String),
    ClearSubtitleSearch,
    SeekInSegment(f32),
    ToggleRecord,
    SelectTake(usize),
    DeleteSelectedTake,
    ToggleMetricHelp(MetricKind),
    CloseMetricHelp,
    SetDeckViewMode(DeckViewMode),
    ToggleStress,
    DownloadModelClicked(WhisperModelKind),
    ModelDownloaded(WhisperModelKind, Result<PathBuf, String>),
    ToolsChecked(ToolAvailability),
    Tick,
    KeyboardEvent(KeyEvent),
}

pub struct ShadowingApp {
    pub(crate) paths: AppPaths,
    pub(crate) db: Database,
    pub(crate) db_warning: Option<String>,
    pub(crate) ui_lang: UiLanguage,
    pub(crate) active_tab: Tab,
    pub(crate) status_line: String,
    pub(crate) youtube_url: String,
    pub(crate) yt_quality: YoutubeQuality,
    pub(crate) busy: bool,
    pub(crate) active_job_kind: Option<ActiveJobKind>,
    pub(crate) job_stage: Arc<AtomicU8>,

    // Library
    pub(crate) media_items: Vec<(MediaItem, usize)>,
    pub(crate) library_thumbs: HashMap<String, image::Handle>,

    // Active studio media
    pub(crate) active_media: Option<MediaItem>,
    pub(crate) native_audio: Option<Arc<MonoAudio>>,
    pub(crate) loading_media: Option<String>,
    pub(crate) deck_loading: bool,
    pub(crate) spinner_phase: f32,
    pub(crate) media_open_req_id: u64,
    pub(crate) deck_req_id: u64,
    pub(crate) segments: Vec<Segment>,
    pub(crate) active_segment_idx: usize,
    pub(crate) active_tokens: Vec<WordToken>,
    pub(crate) takes: Vec<Take>,
    pub(crate) selected_take_idx: usize,
    pub(crate) segment_take_summaries: HashMap<i64, (usize, f32)>,
    pub(crate) deck_data: DeckData,
    pub(crate) deck_cache: canvas::Cache,

    // Video & Audio engines
    pub(crate) clock: Arc<AudioClock>,
    pub(crate) player: AudioPlayer,
    pub(crate) recorder: MicRecorder,
    pub(crate) record_start_mode: RecordStartMode,
    pub(crate) recording_phase: RecordingPhase,
    pub(crate) mic_wave_history: VecDeque<f32>,
    pub(crate) new_best_flash: Option<(i64, Instant)>,
    pub(crate) video_decoder: Option<WindowedVideoDecoder>,
    pub(crate) current_frame: Option<image::Handle>,
    pub(crate) last_rendered_frame_ts: Option<u64>,
    pub(crate) needs_video_frame: bool,

    // Studio controls
    pub(crate) practice_mode: PracticeMode,
    pub(crate) listen_mode: ListenMode,
    pub(crate) blind_mode: BlindMode,
    pub(crate) revealed_words: HashSet<usize>,
    pub(crate) subtitle_search_open: bool,
    pub(crate) subtitle_query: String,
    pub(crate) subtitle_search_id: Id,
    pub(crate) subtitles_scroll_id: Id,
    pub(crate) speed_rate: f32,
    pub(crate) loop_enabled: bool,

    // Interactive translation
    pub(crate) target_lang: String,
    pub(crate) shift_held: bool,
    pub(crate) selected_word_range: Option<(usize, usize)>,
    pub(crate) translation_loading: bool,
    pub(crate) translation_query: String,
    pub(crate) translation_result: Option<TranslationResult>,
    pub(crate) translation_error: Option<String>,
    pub(crate) translation_req_id: u64,
    pub(crate) selected_metric_help: Option<MetricKind>,
    pub(crate) deck_view_mode: DeckViewMode,
    pub(crate) show_stress: bool,

    // Settings / Models
    pub(crate) devices_info: AudioDevicesInfo,
    pub(crate) cli_tools: ToolAvailability,
    pub(crate) downloading_model: Option<WhisperModelKind>,
    pub(crate) installed_models: HashSet<WhisperModelKind>,
}

impl ShadowingApp {
    pub fn boot() -> (Self, Task<Message>) {
        let mut db_warning: Option<String> = None;

        let paths = match AppPaths::default_app_dirs() {
            Ok(p) => p,
            Err(err) => {
                db_warning = Some(format!(
                    "App data directory error ({err}); using temporary session directory"
                ));
                let cwd_fallback = std::env::current_dir()
                    .ok()
                    .filter(|p| p.parent().is_some())
                    .map(|p| p.join("ShadowingData"));
                if let Some(candidate) = cwd_fallback
                    && let Ok(p) = AppPaths::from_root(candidate)
                {
                    p
                } else {
                    let temp_root = std::env::temp_dir()
                        .join(format!("shadowing-session-{}", Uuid::new_v4().simple()));
                    AppPaths::from_root(temp_root).unwrap_or_else(|e| {
                        tracing::error!("Failed to initialize fallback app directory: {e}");
                        AppPaths::from_root(std::env::temp_dir())
                            .unwrap_or_else(|_| unreachable!("temp_dir unavailable"))
                    })
                }
            }
        };

        let mut db_is_persistent = true;
        let db = match Database::open(&paths.database_path()) {
            Ok(db) => db,
            Err(err) => {
                db_is_persistent = false;
                db_warning = Some(format!(
                    "SQLite error ({err}) — running in temporary memory mode; changes will not be saved"
                ));
                Database::open_in_memory().unwrap_or_else(|e| {
                    tracing::error!("Failed to open in-memory SQLite database: {e}");
                    std::process::exit(1);
                })
            }
        };

        let ui_lang = db
            .get_setting("ui_lang")
            .ok()
            .flatten()
            .map(|raw| {
                let trimmed = raw.trim_matches('"');
                UiLanguage::from_code(trimmed)
            })
            .unwrap_or(UiLanguage::En);

        let yt_quality = db
            .get_setting("yt_quality")
            .ok()
            .flatten()
            .map(|raw| YoutubeQuality::from_setting(&raw))
            .unwrap_or_default();

        let target_lang = db
            .get_setting("target_lang")
            .ok()
            .flatten()
            .map(|raw| normalize_lang_code(raw.trim_matches('"')))
            .unwrap_or_else(|| match ui_lang {
                UiLanguage::Ru => "ru".to_string(),
                UiLanguage::Es => "es".to_string(),
                UiLanguage::En => "en".to_string(),
            });

        let record_start_mode = db
            .get_setting("record_start_mode")
            .ok()
            .flatten()
            .map(|raw| RecordStartMode::from_setting(&raw))
            .unwrap_or_default();

        let clock = Arc::new(AudioClock::new());
        let player = AudioPlayer::new(Arc::clone(&clock));
        let recorder = MicRecorder::new(Arc::clone(&clock));
        let devices_info = query_audio_devices();
        let installed_models = scan_installed_models(&paths.models_dir());

        let mut app = Self {
            paths,
            db,
            db_warning,
            ui_lang,
            active_tab: Tab::Library,
            status_line: String::new(),
            youtube_url: String::new(),
            yt_quality,
            busy: false,
            active_job_kind: None,
            job_stage: Arc::new(AtomicU8::new(0)),
            media_items: Vec::new(),
            library_thumbs: HashMap::new(),
            active_media: None,
            native_audio: None,
            loading_media: None,
            deck_loading: false,
            spinner_phase: 0.0,
            media_open_req_id: 0,
            deck_req_id: 0,
            segments: Vec::new(),
            active_segment_idx: 0,
            active_tokens: Vec::new(),
            takes: Vec::new(),
            selected_take_idx: 0,
            segment_take_summaries: HashMap::new(),
            deck_data: DeckData::default(),
            deck_cache: canvas::Cache::new(),
            clock,
            player,
            recorder,
            record_start_mode,
            recording_phase: RecordingPhase::Idle,
            mic_wave_history: VecDeque::from(vec![0.0_f32; 32]),
            new_best_flash: None,
            video_decoder: None,
            current_frame: None,
            last_rendered_frame_ts: None,
            needs_video_frame: false,
            practice_mode: PracticeMode::Phrase,
            listen_mode: ListenMode::Native,
            blind_mode: BlindMode::Off,
            revealed_words: HashSet::new(),
            subtitle_search_open: false,
            subtitle_query: String::new(),
            subtitle_search_id: Id::unique(),
            subtitles_scroll_id: Id::unique(),
            speed_rate: 1.0,
            loop_enabled: false,
            target_lang,
            shift_held: false,
            selected_word_range: None,
            translation_loading: false,
            translation_query: String::new(),
            translation_result: None,
            translation_error: None,
            translation_req_id: 0,
            selected_metric_help: None,
            deck_view_mode: DeckViewMode::All,
            show_stress: true,
            devices_info,
            cli_tools: ToolAvailability {
                ffmpeg: false,
                ffprobe: false,
                yt_dlp: false,
            },
            downloading_model: None,
            installed_models,
        };
        app.refresh_library();
        // CRITICAL: never run orphan directory deletion when SQLite fell back to an empty in-memory DB!
        if db_is_persistent && app.db_warning.is_none() {
            cleanup_orphaned_media_dirs(&app.paths, &app.db);
            if app
                .db
                .get_setting("migrated_sentence_merge_v2")
                .ok()
                .flatten()
                .is_none()
            {
                let ids: Vec<String> = app.media_items.iter().map(|(m, _)| m.id.clone()).collect();
                for id in ids {
                    let _ = app.db.auto_merge_comma_fragments(&id);
                }
                let _ = app.db.set_setting("migrated_sentence_merge_v2", "true");
                app.refresh_library();
            }
        }
        let thumb_task = app.ensure_library_thumbnails();

        let startup_task = Task::perform(check_cli_tools(), Message::ToolsChecked);
        (app, Task::batch([startup_task, thumb_task]))
    }

    pub fn title(&self) -> String {
        self.ui_lang.strings().app_title.to_string()
    }

    pub fn theme(&self) -> Theme {
        studio_theme()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![keyboard::listen().map(Message::KeyboardEvent)];

        if self.clock.is_playing()
            || self.clock.is_recording()
            || self.recording_phase != RecordingPhase::Idle
            || self.busy
            || self.loading_media.is_some()
            || self.deck_loading
            || self.downloading_model.is_some()
            || self.new_best_flash.is_some()
            || self.mic_wave_history.iter().any(|&v| v > 0.01)
            || (self.active_tab == Tab::Studio && self.needs_video_frame)
        {
            subs.push(time::every(Duration::from_millis(33)).map(|_| Message::Tick));
        }

        Subscription::batch(subs)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let s = self.ui_lang.strings();
        match message {
            Message::SwitchTab(tab) => {
                self.active_tab = tab;
                Task::none()
            }
            Message::ToggleLanguage => {
                self.ui_lang = self.ui_lang.toggle();
                let _ = self
                    .db
                    .set_setting("ui_lang", &format!("\"{}\"", self.ui_lang.code()));
                Task::none()
            }
            Message::YoutubeUrlChanged(url) => {
                self.youtube_url = url;
                Task::none()
            }
            Message::SetYoutubeQuality(q) => {
                self.yt_quality = q;
                let _ = self
                    .db
                    .set_setting("yt_quality", &format!("\"{}\"", q.as_setting()));
                Task::none()
            }
            Message::ImportYoutubeClicked => {
                if self.busy {
                    return Task::none();
                }
                let url = self.youtube_url.trim().to_string();
                if url.is_empty() {
                    return Task::none();
                }
                self.busy = true;
                self.active_job_kind = Some(ActiveJobKind::YoutubeImport);
                self.job_stage.store(0, Ordering::Relaxed);
                self.status_line = s.status_downloading_yt.to_string();
                let paths = self.paths.clone();
                let quality = self.yt_quality;
                let stage = Arc::clone(&self.job_stage);
                Task::perform(
                    async move { import_youtube_job(paths, url, quality, stage).await },
                    Message::MediaImported,
                )
            }
            Message::ImportLocalClicked => {
                if self.busy {
                    return Task::none();
                }
                Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .add_filter(
                                "Media",
                                &["mp4", "mkv", "mov", "webm", "mp3", "wav", "m4a"],
                            )
                            .pick_file()
                            .await
                            .map(|h| h.path().to_path_buf())
                    },
                    Message::LocalFilePicked,
                )
            }
            Message::LocalFilePicked(Some(file_path)) => {
                if self.busy {
                    return Task::none();
                }
                self.busy = true;
                self.active_job_kind = Some(ActiveJobKind::LocalImport);
                self.job_stage.store(0, Ordering::Relaxed);
                self.status_line = s.status_importing_local.to_string();
                let paths = self.paths.clone();
                let stage = Arc::clone(&self.job_stage);
                Task::perform(
                    async move { import_local_job(paths, file_path, stage).await },
                    Message::MediaImported,
                )
            }
            Message::LocalFilePicked(None) => Task::none(),
            Message::MediaImported(Ok(imported)) => {
                self.busy = false;
                self.active_job_kind = None;
                self.youtube_url.clear();
                let media_id = imported.item.id.clone();
                let title = imported.item.title.clone();
                if let Err(e) = self.db.upsert_media_item(&imported.item) {
                    self.status_line = format!("DB error: {e}");
                    return Task::none();
                }

                if !imported.segments.is_empty()
                    && let Err(e) = self.db.replace_segments(&media_id, &imported.segments)
                {
                    tracing::warn!("Failed to store imported segments: {e}");
                }

                self.refresh_library();
                self.status_line = if imported.subtitle_rate_limited {
                    s.status_yt_subs_rate_limited.to_string()
                } else {
                    title
                };
                let thumb_task = self.ensure_library_thumbnails();
                let open_task = self.open_media_in_studio(&media_id);
                Task::batch([thumb_task, open_task])
            }
            Message::MediaImported(Err(err)) => {
                self.busy = false;
                self.active_job_kind = None;
                self.status_line = err;
                Task::none()
            }
            Message::MediaOpened(req_id, media_id, res) => {
                if req_id != self.media_open_req_id {
                    return Task::none();
                }
                if !self.active_media.as_ref().is_some_and(|m| m.id == media_id) {
                    return Task::none();
                }
                self.loading_media = None;
                match res {
                    Ok(audio) => {
                        self.native_audio = Some(audio);
                        return self.recompute_comparison_deck();
                    }
                    Err(err) => {
                        self.native_audio = None;
                        self.deck_loading = false;
                        self.deck_data = DeckData::default();
                        self.status_line = format!("Audio load error: {err}");
                    }
                }
                Task::none()
            }
            Message::DeckComputed(req_id, data) => {
                if req_id != self.deck_req_id {
                    return Task::none();
                }
                self.deck_loading = false;
                self.deck_data = data;
                self.deck_cache.clear();
                Task::none()
            }
            Message::TakeAnalyzed {
                req_id,
                segment_id,
                audio_path,
                duration_ms,
                report,
            } => {
                // Always persist the take into SQLite even if the user switched phrases mid-analysis.
                let prev_best = self
                    .segment_take_summaries
                    .get(&segment_id)
                    .map(|&(_, b)| b)
                    .unwrap_or(0.0);
                let combined = (report.intonation_score + report.rhythm_score) * 0.5;
                if combined >= 80.0 && combined > prev_best + 0.5 {
                    self.new_best_flash = Some((segment_id, Instant::now()));
                }
                let created_at = now_rfc3339();
                let insert_res = self.db.insert_take(&NewTake {
                    segment_id,
                    audio_path: &audio_path,
                    duration_ms,
                    intonation_score: report.intonation_score,
                    rhythm_score: report.rhythm_score,
                    pace_ratio: report.pace_ratio,
                    whisper_transcript: None,
                    created_at: &created_at,
                });
                if let Err(e) = insert_res {
                    tracing::error!("Failed to save take to SQLite: {e}");
                    if req_id == self.deck_req_id {
                        self.deck_loading = false;
                    }
                    self.status_line = format!("Save take error: {e}");
                    return Task::none();
                }
                self.refresh_take_summaries();

                let still_on_seg = self
                    .segments
                    .get(self.active_segment_idx)
                    .is_some_and(|seg| seg.id == segment_id);
                if still_on_seg {
                    self.takes = self.db.list_takes(segment_id).unwrap_or_default();
                    self.selected_take_idx = 0;
                }
                if req_id == self.deck_req_id {
                    self.deck_loading = false;
                    if still_on_seg {
                        let word_prosody = std::mem::take(&mut self.deck_data.word_prosody);
                        let word_markers = std::mem::take(&mut self.deck_data.word_markers);
                        self.deck_data = DeckData {
                            native_waveform: Vec::new(),
                            native_pitch: None,
                            comparison: Some(*report),
                            word_prosody,
                            word_markers,
                            playhead_ratio: None,
                            is_recording_guide: false,
                            recording_overlay: None,
                        };
                        self.deck_cache.clear();
                    }
                }
                self.status_line = s.status_take_saved.to_string();
                Task::none()
            }
            Message::CreateDemoClicked => {
                match create_demo_media(&self.paths, &mut self.db) {
                    Ok(item) => {
                        let id = item.id;
                        self.refresh_library();
                        self.status_line = s.status_demo_created.to_string();
                        return self.open_media_in_studio(&id);
                    }
                    Err(e) => {
                        self.status_line = format!("Demo error: {e}");
                    }
                }
                Task::none()
            }
            Message::OpenMedia(media_id) => self.open_media_in_studio(&media_id),
            Message::DeleteMedia(media_id) => {
                if self.active_media.as_ref().is_some_and(|m| m.id == media_id) {
                    self.cancel_pending_recording();
                    self.recorder.cancel();
                    self.player.stop();
                    self.recording_phase = RecordingPhase::Idle;
                    self.active_media = None;
                    self.native_audio = None;
                    self.loading_media = None;
                    self.deck_loading = false;
                    self.segments.clear();
                    self.active_tokens.clear();
                    self.takes.clear();
                    self.segment_take_summaries.clear();
                    self.deck_data = DeckData::default();
                    self.video_decoder = None;
                    self.current_frame = None;
                    self.last_rendered_frame_ts = None;
                    self.needs_video_frame = false;
                    self.clear_translation_state();
                }

                self.library_thumbs.remove(&media_id);

                let take_paths = self
                    .db
                    .list_take_paths_for_media(&media_id)
                    .unwrap_or_default();
                let db_err = self.db.delete_media_item(&media_id).err();
                let mut dir_err: Option<String> = None;

                // Only remove files on disk once the DB deletion succeeded.
                if db_err.is_none() {
                    for path_str in take_paths {
                        let p = std::path::Path::new(&path_str);
                        if let Err(err) = self.paths.remove_take_file(p) {
                            tracing::warn!(
                                "Skipped unsafe/failed take deletion {}: {err}",
                                p.display()
                            );
                        }
                    }
                    if let Err(err) = self.paths.remove_media_dir(&media_id) {
                        dir_err = Some(err.to_string());
                    }
                }
                self.deck_cache.clear();

                self.refresh_library();
                self.status_line = if let Some(err) = db_err {
                    format!("Delete DB error: {err}")
                } else if let Some(err) = dir_err {
                    format!("Delete folder error: {err}")
                } else {
                    s.status_media_deleted.to_string()
                };
                Task::none()
            }
            Message::ThumbnailReady(media_id, thumb_path) => {
                if thumb_path.exists() {
                    self.library_thumbs
                        .insert(media_id, image::Handle::from_path(thumb_path));
                }
                Task::none()
            }
            Message::ImportSubtitlesClicked(media_id) => Task::perform(
                async move {
                    let picked = rfd::AsyncFileDialog::new()
                        .add_filter("Subtitles", &["srt", "vtt"])
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf());
                    (media_id, picked)
                },
                |(id, opt)| Message::SubtitlesFilePicked(id, opt),
            ),
            Message::SubtitlesFilePicked(media_id, Some(sub_path)) => {
                self.busy = true;
                Task::perform(
                    async move {
                        let res = tokio::task::spawn_blocking(move || {
                            parse_subtitle_file(&sub_path).map_err(|e| e.to_string())
                        })
                        .await
                        .map_err(|e| format!("Subtitle task failed: {e}"))
                        .and_then(|r| r);
                        (media_id, res)
                    },
                    |(id, res)| Message::SubtitlesParsed(id, res),
                )
            }
            Message::SubtitlesParsed(media_id, Ok(segs)) => {
                self.busy = false;
                let count = segs.len();
                if let Err(e) = self.db.replace_segments(&media_id, &segs) {
                    self.status_line = format!("Failed to save subtitles: {e}");
                } else {
                    self.refresh_library();
                    self.status_line = format!("+ {count} {}", s.lbl_phrases);
                    if self.active_media.as_ref().is_some_and(|m| m.id == media_id) {
                        return self.reload_active_segments();
                    }
                }
                Task::none()
            }
            Message::SubtitlesParsed(_, Err(e)) => {
                self.busy = false;
                self.status_line = format!("Subtitle error: {e}");
                Task::none()
            }
            Message::SubtitlesFilePicked(_, None) => Task::none(),
            Message::TranscribeCurrentClicked => {
                if self.busy {
                    return Task::none();
                }
                let Some(media) = self.active_media.clone() else {
                    return Task::none();
                };
                let Some(model_path) = find_preferred_installed_model(&self.paths.models_dir())
                else {
                    self.status_line = s.status_no_whisper_model.to_string();
                    self.active_tab = Tab::Models;
                    return Task::none();
                };
                let Ok(layout) = self.paths.ensure_media_dir(&media.id) else {
                    return Task::none();
                };
                self.busy = true;
                self.active_job_kind = Some(ActiveJobKind::WhisperTranscribe);
                self.job_stage.store(0, Ordering::Relaxed);
                self.status_line = s.status_transcribing.to_string();
                let media_id = media.id;
                let lang = Some(media.language);
                let stage = Arc::clone(&self.job_stage);
                Task::perform(
                    async move {
                        let res = transcribe_wav_16k(&layout.audio_16k, &model_path, lang)
                            .await
                            .map_err(|e| e.to_string());
                        stage.store(1, Ordering::Relaxed);
                        (media_id, res)
                    },
                    |(id, res)| Message::TranscriptionFinished(id, res),
                )
            }
            Message::TranscriptionFinished(media_id, Ok(segs)) => {
                self.busy = false;
                self.active_job_kind = None;
                let count = segs.len();
                if let Err(e) = self.db.replace_segments(&media_id, &segs) {
                    self.status_line = format!("Failed to store segments: {e}");
                } else {
                    self.refresh_library();
                    self.status_line = format!("Whisper: {count} {}", s.lbl_phrases);
                    if self.active_media.as_ref().is_some_and(|m| m.id == media_id) {
                        return self.reload_active_segments();
                    }
                }
                Task::none()
            }
            Message::TranscriptionFinished(_, Err(err)) => {
                self.busy = false;
                self.active_job_kind = None;
                self.status_line = format!("Whisper error: {err}");
                Task::none()
            }
            Message::SelectSegment(idx) => {
                let deck_task = self.select_segment(idx);
                let scroll_task = self.scroll_to_active_segment();
                Task::batch([deck_task, scroll_task])
            }
            Message::MergeWithNextSegment => {
                if let Some(media) = &self.active_media {
                    let media_id = media.id.clone();
                    if let Ok(true) = self
                        .db
                        .merge_segment_with_next(&media_id, self.active_segment_idx)
                    {
                        self.segments = self.db.list_segments(&media_id).unwrap_or_default();
                        self.refresh_take_summaries();
                        self.refresh_library();
                        let idx = self
                            .active_segment_idx
                            .min(self.segments.len().saturating_sub(1));
                        return self.select_segment(idx);
                    }
                }
                Task::none()
            }
            Message::PrevSegment => {
                if self.active_segment_idx > 0 {
                    let deck_task = self.select_segment(self.active_segment_idx - 1);
                    let scroll_task = self.scroll_to_active_segment();
                    return Task::batch([deck_task, scroll_task]);
                }
                Task::none()
            }
            Message::NextSegment => {
                if self.active_segment_idx + 1 < self.segments.len() {
                    let deck_task = self.select_segment(self.active_segment_idx + 1);
                    let scroll_task = self.scroll_to_active_segment();
                    return Task::batch([deck_task, scroll_task]);
                }
                Task::none()
            }
            Message::TogglePlayPause => {
                self.toggle_play_pause();
                Task::none()
            }
            Message::ToggleLoop => {
                self.loop_enabled = !self.loop_enabled;
                self.player.set_loop(self.loop_enabled);
                Task::none()
            }
            Message::SetPracticeMode(mode) => {
                self.practice_mode = mode;
                if mode == PracticeMode::Stream {
                    self.loop_enabled = false;
                    self.player.set_loop(false);
                }
                Task::none()
            }
            Message::SetSpeed(rate) => {
                self.speed_rate = rate;
                if self.clock.is_playing() {
                    self.play_current_selection();
                }
                Task::none()
            }
            Message::SetListenMode(mode) => {
                self.listen_mode = mode;
                self.play_current_selection();
                Task::none()
            }
            Message::CycleBlindMode => {
                self.blind_mode = self.blind_mode.cycle();
                self.revealed_words.clear();
                Task::none()
            }
            Message::ClickWord(idx) => {
                if idx >= self.active_tokens.len() {
                    return Task::none();
                }
                if self.blind_mode == BlindMode::Masked && !self.revealed_words.contains(&idx) {
                    self.revealed_words.insert(idx);
                    return Task::none();
                }
                let range = if self.shift_held
                    && let Some((anchor, _)) = self.selected_word_range
                {
                    (anchor.min(idx), anchor.max(idx))
                } else {
                    (idx, idx)
                };
                self.selected_word_range = Some(range);
                let query = self.active_tokens[range.0..=range.1]
                    .iter()
                    .map(|t| t.word.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                self.request_translation(query)
            }
            Message::ExpandSelectionLeft => {
                let Some((start, end)) = self.selected_word_range else {
                    return Task::none();
                };
                if start == 0 || end >= self.active_tokens.len() {
                    return Task::none();
                }
                let new_range = (start - 1, end);
                self.selected_word_range = Some(new_range);
                let query = self.active_tokens[new_range.0..=new_range.1]
                    .iter()
                    .map(|t| t.word.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                self.request_translation(query)
            }
            Message::ExpandSelectionRight => {
                let Some((start, end)) = self.selected_word_range else {
                    return Task::none();
                };
                if end + 1 >= self.active_tokens.len() {
                    return Task::none();
                }
                let new_range = (start, end + 1);
                self.selected_word_range = Some(new_range);
                let query = self.active_tokens[new_range.0..=new_range.1]
                    .iter()
                    .map(|t| t.word.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                self.request_translation(query)
            }
            Message::TranslateFullPhrase => {
                let Some(seg) = self.segments.get(self.active_segment_idx) else {
                    return Task::none();
                };
                if !self.active_tokens.is_empty() {
                    self.selected_word_range = Some((0, self.active_tokens.len() - 1));
                } else {
                    self.selected_word_range = None;
                }
                let query = seg.text.clone();
                self.request_translation(query)
            }
            Message::SetTargetLang(lang) => {
                let normalized = normalize_lang_code(&lang);
                self.target_lang = normalized.clone();
                let _ = self
                    .db
                    .set_setting("target_lang", &format!("\"{normalized}\""));
                if !self.translation_query.is_empty() {
                    let q = self.translation_query.clone();
                    return self.request_translation(q);
                }
                Task::none()
            }
            Message::ClearTranslation => {
                self.clear_translation_state();
                Task::none()
            }
            Message::TranslationFinished(req_id, res) => {
                if req_id != self.translation_req_id {
                    return Task::none();
                }
                self.translation_loading = false;
                match res {
                    Ok(tr) => {
                        let cache_key =
                            translation_cache_key(&tr.query, &tr.source_lang, &tr.target_lang);
                        if let Ok(json) = serde_json::to_string(&tr) {
                            let now = now_rfc3339();
                            let _ = self.db.put_cached_translation(
                                &cache_key,
                                &tr.provider,
                                &json,
                                &now,
                            );
                        }
                        self.translation_result = Some(tr);
                        self.translation_error = None;
                    }
                    Err(err) => {
                        self.translation_error = Some(err);
                    }
                }
                Task::none()
            }
            Message::ToggleSubtitleSearch => {
                self.subtitle_search_open = !self.subtitle_search_open;
                if self.subtitle_search_open {
                    return operation::focus(self.subtitle_search_id.clone());
                }
                self.subtitle_query.clear();
                Task::none()
            }
            Message::SubtitleQueryChanged(q) => {
                self.subtitle_query = q;
                Task::none()
            }
            Message::ClearSubtitleSearch => {
                self.subtitle_query.clear();
                self.subtitle_search_open = false;
                Task::none()
            }
            Message::SeekInSegment(ratio) => {
                self.seek_in_active_segment(ratio);
                Task::none()
            }
            Message::ToggleRecord => self.toggle_recording(),
            Message::SetRecordStartMode(mode) => {
                self.record_start_mode = mode;
                let _ = self
                    .db
                    .set_setting("record_start_mode", &format!("\"{}\"", mode.as_setting()));
                Task::none()
            }
            Message::SelectTake(idx) => {
                if idx < self.takes.len() {
                    self.selected_take_idx = idx;
                    return self.recompute_comparison_deck();
                }
                Task::none()
            }
            Message::DeleteSelectedTake => self.delete_selected_take(),
            Message::ToggleMetricHelp(kind) => {
                self.selected_metric_help = if self.selected_metric_help == Some(kind) {
                    None
                } else {
                    Some(kind)
                };
                Task::none()
            }
            Message::CloseMetricHelp => {
                self.selected_metric_help = None;
                Task::none()
            }
            Message::SetDeckViewMode(mode) => {
                self.deck_view_mode = mode;
                self.deck_cache.clear();
                Task::none()
            }
            Message::ToggleStress => {
                self.show_stress = !self.show_stress;
                Task::none()
            }
            Message::DownloadModelClicked(kind) => {
                if self.downloading_model.is_some() {
                    return Task::none();
                }
                self.downloading_model = Some(kind);
                self.status_line = format!("{} {}", s.lbl_downloading, kind.filename());
                let models_dir = self.paths.models_dir();
                Task::perform(
                    async move {
                        let res = download_model(kind, &models_dir)
                            .await
                            .map_err(|e| e.to_string());
                        (kind, res)
                    },
                    |(k, res)| Message::ModelDownloaded(k, res),
                )
            }
            Message::ModelDownloaded(kind, Ok(path)) => {
                self.downloading_model = None;
                self.installed_models.insert(kind);
                self.status_line = format!("{}: {}", s.model_installed, path.display());
                Task::none()
            }
            Message::ModelDownloaded(kind, Err(err)) => {
                self.downloading_model = None;
                self.status_line = format!("{}: {err}", kind.filename());
                Task::none()
            }
            Message::ToolsChecked(tools) => {
                self.cli_tools = tools;
                Task::none()
            }
            Message::Tick => {
                if self.busy
                    || self.loading_media.is_some()
                    || self.deck_loading
                    || self.downloading_model.is_some()
                    || matches!(self.recording_phase, RecordingPhase::CountIn { .. })
                {
                    self.spinner_phase = (self.spinner_phase + 0.032) % 1.0;
                }
                if let Some((_, flashed_at)) = self.new_best_flash
                    && flashed_at.elapsed() >= Duration::from_millis(2_800)
                {
                    self.new_best_flash = None;
                }
                if matches!(
                    self.recording_phase,
                    RecordingPhase::WaitingForVoice { .. } | RecordingPhase::Active { .. }
                ) {
                    let level = (self.clock.mic_rms() * 4.5).clamp(0.0, 1.0);
                    if self.mic_wave_history.len() >= 32 {
                        let _ = self.mic_wave_history.pop_front();
                    }
                    self.mic_wave_history.push_back(level);
                } else {
                    for sample in &mut self.mic_wave_history {
                        *sample *= 0.80;
                        if *sample < 0.01 {
                            *sample = 0.0;
                        }
                    }
                }
                let pos_ms = self.clock.position_ms();
                if let Some(decoder) = &mut self.video_decoder
                    && let Some(frame) = decoder.frame_at(pos_ms)
                {
                    self.needs_video_frame = false;
                    if self.last_rendered_frame_ts != Some(frame.timestamp_ms) {
                        self.last_rendered_frame_ts = Some(frame.timestamp_ms);
                        self.current_frame = Some(image::Handle::from_rgba(
                            frame.width,
                            frame.height,
                            frame.rgba.to_vec(),
                        ));
                    }
                }

                // In Stream mode, automatically follow the currently spoken segment.
                let mut follow_tasks = Vec::new();
                if self.practice_mode == PracticeMode::Stream
                    && self.clock.is_playing()
                    && let Some(idx) = self
                        .segments
                        .iter()
                        .position(|seg| pos_ms >= seg.start_ms && pos_ms <= seg.end_ms)
                    && idx != self.active_segment_idx
                {
                    self.active_segment_idx = idx;
                    self.revealed_words.clear();
                    if let Some(seg) = self.segments.get(idx) {
                        self.active_tokens = self.db.list_word_tokens(seg.id).unwrap_or_default();
                        self.takes = self.db.list_takes(seg.id).unwrap_or_default();
                        self.selected_take_idx = 0;
                        follow_tasks.push(self.recompute_comparison_deck());
                    }
                    follow_tasks.push(self.scroll_to_active_segment());
                }

                // Recording state machine: count-in -> voice trigger -> live red pacing guide.
                const COUNT_IN_STEP_MS: u64 = 450;
                const COUNT_IN_TOTAL_MS: u64 = 1_350;

                match self.recording_phase {
                    RecordingPhase::CountIn { started_at } => {
                        let elapsed = started_at.elapsed().as_millis() as u64;
                        if elapsed >= COUNT_IN_TOTAL_MS {
                            if let Err(e) = self.recorder.start() {
                                self.recording_phase = RecordingPhase::Idle;
                                self.deck_data.is_recording_guide = false;
                                self.deck_data.recording_overlay = None;
                                self.deck_data.playhead_ratio = None;
                                self.status_line = format!("Microphone error: {e}");
                            } else {
                                self.recording_phase = RecordingPhase::Active {
                                    guide_started_at: Instant::now(),
                                };
                                self.deck_data.is_recording_guide = true;
                                self.deck_data.recording_overlay = None;
                                self.deck_data.playhead_ratio = Some(0.0);
                                self.status_line = s.status_recording_hint.to_string();
                            }
                        } else {
                            let number =
                                3_u8.saturating_sub((elapsed / COUNT_IN_STEP_MS).min(2) as u8);
                            let progress =
                                (elapsed as f32 / COUNT_IN_TOTAL_MS as f32).clamp(0.0, 1.0);
                            self.deck_data.is_recording_guide = true;
                            self.deck_data.playhead_ratio = Some(0.0);
                            self.deck_data.recording_overlay =
                                Some(DeckRecordingOverlay::CountIn { number, progress });
                        }
                    }
                    RecordingPhase::WaitingForVoice {
                        armed_at,
                        mut voice_hits,
                        mut noise_floor_rms,
                        mut noise_samples,
                    } => {
                        if !self.clock.is_recording() {
                            self.recording_phase = RecordingPhase::Idle;
                            self.deck_data.is_recording_guide = false;
                            self.deck_data.recording_overlay = None;
                            self.deck_data.playhead_ratio = None;
                            self.status_line =
                                "Microphone stream stopped unexpectedly.".to_string();
                            return Task::batch(follow_tasks);
                        }
                        let rms = self.clock.mic_rms();
                        let armed_ms = armed_at.elapsed().as_millis() as u64;
                        if armed_ms < 120 {
                            // Ignore brief keyboard click spikes (e.g. pressing R) during calibration.
                            if rms < 0.08 {
                                let n = f32::from(noise_samples);
                                noise_floor_rms = (noise_floor_rms * n + rms) / (n + 1.0);
                                noise_samples = noise_samples.saturating_add(1);
                            }
                            self.recording_phase = RecordingPhase::WaitingForVoice {
                                armed_at,
                                voice_hits: 0,
                                noise_floor_rms,
                                noise_samples,
                            };
                        } else {
                            let thr = (noise_floor_rms * 3.0).clamp(0.018, 0.08);
                            if rms >= thr {
                                voice_hits = voice_hits.saturating_add(1);
                            } else if rms < thr * 0.7 {
                                voice_hits = 0;
                                noise_floor_rms = noise_floor_rms * 0.95 + rms * 0.05;
                            }

                            if voice_hits >= 2 {
                                let guide_started_at = Instant::now()
                                    .checked_sub(Duration::from_millis(60))
                                    .unwrap_or_else(Instant::now);
                                self.recording_phase = RecordingPhase::Active { guide_started_at };
                                self.deck_data.is_recording_guide = true;
                                self.deck_data.recording_overlay = None;
                                self.deck_data.playhead_ratio = Some(0.0);
                                self.status_line = s.status_recording_hint.to_string();
                            } else {
                                self.recording_phase = RecordingPhase::WaitingForVoice {
                                    armed_at,
                                    voice_hits,
                                    noise_floor_rms,
                                    noise_samples,
                                };
                                self.deck_data.is_recording_guide = true;
                                self.deck_data.playhead_ratio = Some(0.0);
                                self.deck_data.recording_overlay =
                                    Some(DeckRecordingOverlay::WaitingForVoice);
                            }
                        }
                    }
                    RecordingPhase::Active { guide_started_at } => {
                        if !self.clock.is_recording() {
                            self.recording_phase = RecordingPhase::Idle;
                            self.deck_data.is_recording_guide = false;
                            self.deck_data.recording_overlay = None;
                            self.deck_data.playhead_ratio = None;
                            self.status_line =
                                "Microphone stream stopped unexpectedly.".to_string();
                            return Task::batch(follow_tasks);
                        }
                        if let Some(seg) = self.segments.get(self.active_segment_idx) {
                            let seg_dur_ms = seg.end_ms.saturating_sub(seg.start_ms).max(1);
                            let speed = f64::from(self.speed_rate.clamp(0.5, 1.5));
                            let virtual_elapsed_ms =
                                ((guide_started_at.elapsed().as_millis() as f64) * speed).round()
                                    as u64;
                            let guide_pos_ms = seg
                                .start_ms
                                .saturating_add(virtual_elapsed_ms)
                                .min(seg.end_ms);
                            let ratio =
                                (virtual_elapsed_ms as f32 / seg_dur_ms as f32).clamp(0.0, 1.0);
                            self.clock.set_position_ms(guide_pos_ms);
                            self.deck_data.playhead_ratio = Some(ratio);
                            self.deck_data.is_recording_guide = true;
                            self.deck_data.recording_overlay = None;
                        }
                    }
                    RecordingPhase::Idle => {
                        self.deck_data.is_recording_guide = false;
                        self.deck_data.recording_overlay = None;
                        self.update_playhead_ratio(pos_ms);
                    }
                }
                Task::batch(follow_tasks)
            }
            Message::KeyboardEvent(KeyEvent::ModifiersChanged(mods)) => {
                self.shift_held = mods.shift();
                Task::none()
            }
            Message::KeyboardEvent(KeyEvent::KeyPressed { key, .. }) => {
                // Only capture single-key shadowing shortcuts inside Practice Studio.
                if self.active_tab != Tab::Studio {
                    return Task::none();
                }

                // When the subtitle search input is open, let typing pass through cleanly.
                if self.subtitle_search_open {
                    if matches!(key.as_ref(), Key::Named(Named::Escape)) {
                        self.subtitle_search_open = false;
                        self.subtitle_query.clear();
                    }
                    return Task::none();
                }

                match key.as_ref() {
                    Key::Named(Named::Escape) => {
                        if matches!(
                            self.recording_phase,
                            RecordingPhase::CountIn { .. } | RecordingPhase::WaitingForVoice { .. }
                        ) {
                            self.cancel_pending_recording();
                            self.status_line.clear();
                        } else if self.translation_loading
                            || self.translation_result.is_some()
                            || self.translation_error.is_some()
                        {
                            self.clear_translation_state();
                        } else {
                            self.selected_metric_help = None;
                        }
                    }
                    Key::Named(Named::Space) => self.toggle_play_pause(),
                    Key::Named(Named::ArrowLeft) => {
                        if self.active_segment_idx > 0 {
                            let deck_task = self.select_segment(self.active_segment_idx - 1);
                            let scroll_task = self.scroll_to_active_segment();
                            return Task::batch([deck_task, scroll_task]);
                        }
                    }
                    Key::Named(Named::ArrowRight) => {
                        if self.active_segment_idx + 1 < self.segments.len() {
                            let deck_task = self.select_segment(self.active_segment_idx + 1);
                            let scroll_task = self.scroll_to_active_segment();
                            return Task::batch([deck_task, scroll_task]);
                        }
                    }
                    Key::Character("r") | Key::Character("R") => return self.toggle_recording(),
                    Key::Character("l") | Key::Character("L") => {
                        self.loop_enabled = !self.loop_enabled;
                        self.player.set_loop(self.loop_enabled);
                    }
                    Key::Character("b") | Key::Character("B") => {
                        self.blind_mode = self.blind_mode.cycle();
                        self.revealed_words.clear();
                    }
                    Key::Character("e") | Key::Character("E") => {
                        self.show_stress = !self.show_stress;
                    }
                    Key::Character("/") => {
                        self.subtitle_search_open = true;
                        return operation::focus(self.subtitle_search_id.clone());
                    }
                    Key::Character("1") => {
                        self.listen_mode = ListenMode::Native;
                        self.play_current_selection();
                    }
                    Key::Character("2") => {
                        self.listen_mode = ListenMode::UserTake;
                        self.play_current_selection();
                    }
                    Key::Character("3") => {
                        self.listen_mode = ListenMode::AbCompare;
                        self.play_current_selection();
                    }
                    _ => {}
                }
                Task::none()
            }
            Message::KeyboardEvent(_) => Task::none(),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let s = self.ui_lang.strings();

        let mut left_header = row![
            text("Shadowing")
                .size(16)
                .font(FONT_MEDIUM)
                .color(TEXT_PRIMARY)
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        if self.busy || self.downloading_model.is_some() {
            left_header = left_header.push(
                row![
                    status_dot(ACCENT),
                    text(s.lbl_working).size(12).color(TEXT_SECONDARY),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }

        let nav_rail = container(
            row![
                tab_button(s.tab_library, Tab::Library, self.active_tab),
                tab_button(s.tab_studio, Tab::Studio, self.active_tab),
                tab_button(s.tab_models, Tab::Models, self.active_tab),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding(4)
        .style(|_theme| container::Style {
            background: Some(BG_DEEP.into()),
            border: iced::Border {
                radius: RADIUS_CARD.into(),
                width: 1.0,
                color: HAIRLINE,
            },
            ..container::Style::default()
        });

        let header = container(
            row![
                left_header,
                space::horizontal(),
                nav_rail,
                space::horizontal(),
                button(
                    text(self.ui_lang.code().to_uppercase())
                        .size(12)
                        .font(FONT_MONO),
                )
                .on_press(Message::ToggleLanguage)
                .padding([4, 8])
                .style(subtle_btn_style),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .height(Length::Fixed(52.0))
        .padding([0, 20])
        .width(Length::Fill)
        .center_y(Length::Fixed(52.0))
        .style(|_theme| container::Style {
            background: Some(BG_PAGE.into()),
            ..container::Style::default()
        });

        let body = match self.active_tab {
            Tab::Library => self.view_library(),
            Tab::Studio => self.view_studio(),
            Tab::Models => self.view_models(),
        };

        let footer_inner: Element<'_, Message> = if self.status_line.is_empty() {
            let hk_pair = |keys: &'static str, action: &'static str| -> Element<'_, Message> {
                row![keycap(keys), text(action).size(12).color(TEXT_SECONDARY)]
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .into()
            };
            row![
                hk_pair("Space", s.hk_play),
                hk_pair("R", s.hk_record),
                hk_pair("←/→", s.hk_phrases),
                hk_pair("L", s.hk_loop),
                hk_pair("B", s.hk_blind),
                hk_pair("/", s.hk_search),
                hk_pair("1-3", s.hk_listen),
                space::horizontal(),
            ]
            .spacing(16)
            .align_y(Alignment::Center)
            .into()
        } else {
            row![
                status_dot(ACCENT),
                text(self.status_line.as_str())
                    .size(12)
                    .color(TEXT_SECONDARY),
                space::horizontal(),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        };

        let footer = container(footer_inner)
            .height(Length::Fixed(36.0))
            .padding([0, 20])
            .width(Length::Fill)
            .center_y(Length::Fixed(36.0))
            .style(|_theme| container::Style {
                background: Some(BG_PAGE.into()),
                ..container::Style::default()
            });

        let mut root = column![header, hairline_divider()];
        if let Some(warning) = &self.db_warning {
            let banner = container(
                row![
                    status_dot(SEMANTIC_DANGER),
                    text(warning).size(12).color(TEXT_PRIMARY),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([8, 20])
            .style(|_theme| container::Style {
                background: Some(Color::from_rgba8(229, 72, 77, 0.14).into()),
                ..container::Style::default()
            });
            root = root.push(banner).push(hairline_divider());
        }
        root.push(
            container(body)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(16),
        )
        .push(hairline_divider())
        .push(footer)
        .into()
    }

    fn refresh_library(&mut self) {
        self.media_items = self.db.list_media_items_with_counts().unwrap_or_default();
    }

    fn ensure_library_thumbnails(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        for (item, _) in &self.media_items {
            if !item.has_video || self.library_thumbs.contains_key(&item.id) {
                continue;
            }
            let Ok(thumb_path) = self.paths.thumbnail_path(&item.id) else {
                continue;
            };
            if thumb_path.exists() {
                self.library_thumbs
                    .insert(item.id.clone(), image::Handle::from_path(&thumb_path));
                continue;
            }
            let source_path = PathBuf::from(&item.source_url_or_path);
            let candidate = if source_path.exists() {
                Some(source_path)
            } else {
                self.paths
                    .media_dir(&item.id)
                    .ok()
                    .and_then(|dir| find_video_source_in(&dir))
            };
            if let Some(video_path) = candidate {
                let media_id = item.id.clone();
                let duration_ms = item.duration_ms;
                tasks.push(Task::perform(
                    async move {
                        let _ = extract_thumbnail(&video_path, &thumb_path, duration_ms).await;
                        (media_id, thumb_path)
                    },
                    |(id, path)| Message::ThumbnailReady(id, path),
                ));
            }
        }
        Task::batch(tasks)
    }

    fn open_media_in_studio(&mut self, media_id: &str) -> Task<Message> {
        let Some((item, _)) = self
            .media_items
            .iter()
            .find(|(m, _)| m.id == media_id)
            .cloned()
        else {
            return Task::none();
        };

        self.cancel_pending_recording();
        self.player.stop();
        self.native_audio = None;
        self.video_decoder = None;
        self.current_frame = None;
        self.last_rendered_frame_ts = None;
        self.needs_video_frame = item.has_video;
        self.deck_data = DeckData::default();
        self.deck_loading = false;
        self.loading_media = Some(item.title.clone());
        self.spinner_phase = 0.0;

        let layout = match self.paths.ensure_media_dir(&item.id) {
            Ok(l) => l,
            Err(e) => {
                self.loading_media = None;
                self.status_line = format!("Failed to open media folder: {e}");
                return Task::none();
            }
        };

        if item.has_video {
            let source_path = PathBuf::from(&item.source_url_or_path);
            let candidate = if source_path.exists() {
                Some(source_path)
            } else {
                find_video_source_in(&layout.dir)
            };
            if let Some(vpath) = candidate {
                self.video_decoder = WindowedVideoDecoder::open(vpath);
            }
        }

        let id_owned = item.id.clone();
        self.active_media = Some(item);
        self.active_tab = Tab::Studio;
        self.segments = self.db.list_segments(&id_owned).unwrap_or_default();
        self.segment_take_summaries = self
            .db
            .list_segment_take_summaries(&id_owned)
            .unwrap_or_default();
        self.active_segment_idx = 0;
        self.revealed_words.clear();
        self.clear_translation_state();
        if let Some(seg) = self.segments.first().cloned() {
            self.active_tokens = self.db.list_word_tokens(seg.id).unwrap_or_default();
            self.takes = self.db.list_takes(seg.id).unwrap_or_default();
            self.selected_take_idx = 0;
            self.clock.set_position_ms(seg.start_ms);
        } else {
            self.active_tokens.clear();
            self.takes.clear();
        }

        self.media_open_req_id = self.media_open_req_id.wrapping_add(1);
        let req_id = self.media_open_req_id;
        let audio_path = layout.audio_48k;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    read_wav(&audio_path)
                        .map(Arc::new)
                        .map_err(|e| e.to_string())
                })
                .await
                .map_err(|e| e.to_string())?
            },
            move |res| Message::MediaOpened(req_id, id_owned, res),
        )
    }

    fn reload_active_segments(&mut self) -> Task<Message> {
        let Some(media) = &self.active_media else {
            return Task::none();
        };
        self.segments = self.db.list_segments(&media.id).unwrap_or_default();
        self.segment_take_summaries = self
            .db
            .list_segment_take_summaries(&media.id)
            .unwrap_or_default();
        self.select_segment(0)
    }

    fn refresh_take_summaries(&mut self) {
        if let Some(media) = &self.active_media {
            self.segment_take_summaries = self
                .db
                .list_segment_take_summaries(&media.id)
                .unwrap_or_default();
        }
    }

    fn scroll_to_active_segment(&self) -> Task<Message> {
        if !self.subtitle_query.trim().is_empty() || self.segments.len() <= 1 {
            return Task::none();
        }
        let ratio =
            (self.active_segment_idx as f32 / (self.segments.len() - 1) as f32).clamp(0.0, 1.0);
        operation::snap_to(
            self.subtitles_scroll_id.clone(),
            RelativeOffset {
                x: Some(0.0),
                y: Some(ratio),
            },
        )
    }

    fn select_segment(&mut self, idx: usize) -> Task<Message> {
        self.cancel_pending_recording();
        self.player.stop();
        self.active_segment_idx = idx;
        self.revealed_words.clear();
        self.clear_translation_state();
        if let Some(seg) = self.segments.get(idx).cloned() {
            self.active_tokens = self.db.list_word_tokens(seg.id).unwrap_or_default();
            self.takes = self.db.list_takes(seg.id).unwrap_or_default();
            self.selected_take_idx = 0;
            self.clock.set_position_ms(seg.start_ms);
            self.last_rendered_frame_ts = None;
            self.needs_video_frame = self.video_decoder.is_some();
            self.recompute_comparison_deck()
        } else {
            self.active_tokens.clear();
            self.takes.clear();
            self.deck_loading = false;
            self.deck_data = DeckData::default();
            Task::none()
        }
    }

    fn seek_in_active_segment(&mut self, ratio: f32) {
        let Some(native) = &self.native_audio else {
            return;
        };
        let Some(seg) = self.segments.get(self.active_segment_idx) else {
            return;
        };
        let dur = seg.end_ms.saturating_sub(seg.start_ms);
        let seek_ms = seg.start_ms + (dur as f32 * ratio.clamp(0.0, 0.99)) as u64;
        self.clock.set_position_ms(seek_ms);
        self.last_rendered_frame_ts = None;
        self.needs_video_frame = self.video_decoder.is_some();
        let slice = native.slice_ms(seek_ms, seg.end_ms);
        if let Err(e) =
            self.player
                .play_native(&slice, seek_ms, self.speed_rate, self.loop_enabled, 0)
        {
            self.status_line = format!("Audio error: {e}");
        }
    }

    fn delete_selected_take(&mut self) -> Task<Message> {
        let Some(take) = self.takes.get(self.selected_take_idx).cloned() else {
            return Task::none();
        };
        if let Err(err) = self.db.delete_take(take.id) {
            self.status_line = format!("Failed to delete take: {err}");
            return Task::none();
        }
        if let Err(err) = self
            .paths
            .remove_take_file(std::path::Path::new(&take.audio_path))
        {
            tracing::warn!(
                "Skipped unsafe/failed take deletion {}: {err}",
                take.audio_path
            );
        }
        if let Some(seg) = self.segments.get(self.active_segment_idx) {
            self.takes = self.db.list_takes(seg.id).unwrap_or_default();
        } else {
            self.takes.clear();
        }
        if self.selected_take_idx >= self.takes.len() {
            self.selected_take_idx = self.takes.len().saturating_sub(1);
        }
        self.refresh_take_summaries();
        self.recompute_comparison_deck()
    }

    fn recompute_comparison_deck(&mut self) -> Task<Message> {
        let Some(seg) = self.segments.get(self.active_segment_idx) else {
            self.deck_loading = false;
            self.deck_data = DeckData::default();
            return Task::none();
        };
        let Some(native_audio) = self.native_audio.as_ref().map(Arc::clone) else {
            self.deck_loading = false;
            self.deck_data = DeckData::default();
            return Task::none();
        };

        self.deck_req_id = self.deck_req_id.wrapping_add(1);
        let req_id = self.deck_req_id;
        let start_ms = seg.start_ms;
        let end_ms = seg.end_ms;
        let take_path = self
            .takes
            .get(self.selected_take_idx)
            .map(|t| PathBuf::from(&t.audio_path));
        let token_specs: Vec<(String, u64, u64)> = self
            .active_tokens
            .iter()
            .map(|t| (t.word.clone(), t.start_ms, t.end_ms))
            .collect();

        self.deck_loading = true;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let slice = native_audio.slice_ms(start_ms, end_ms);
                    let comparison = take_path.and_then(|p| {
                        let user_audio = read_wav(&p).ok()?;
                        Some(compare_speech(&slice, &user_audio, 140))
                    });
                    let (native_waveform, native_pitch) = if comparison.is_some() {
                        (Vec::new(), None)
                    } else {
                        (
                            compute_waveform(&slice.samples, 140),
                            Some(extract_pitch_contour(&slice.samples, slice.sample_rate)),
                        )
                    };

                    let seg_dur = end_ms.saturating_sub(start_ms).max(1) as f32;
                    let token_refs: Vec<(&str, u64, u64)> = token_specs
                        .iter()
                        .map(|(w, s, e)| (w.as_str(), *s, *e))
                        .collect();
                    let word_prosody = match comparison
                        .as_ref()
                        .map(|c| &c.native_pitch)
                        .or(native_pitch.as_ref())
                    {
                        Some(pitch) if !token_refs.is_empty() => {
                            analyze_phrase_prosody(&slice, start_ms, pitch, &token_refs)
                        }
                        _ => Vec::new(),
                    };
                    let word_markers = token_specs
                        .iter()
                        .zip(&word_prosody)
                        .map(|((w, ws, _), p)| {
                            let ratio = ws.saturating_sub(start_ms) as f32 / seg_dur;
                            (ratio, w.clone(), p.stress == StressLevel::Strong)
                        })
                        .collect();

                    DeckData {
                        native_waveform,
                        native_pitch,
                        comparison,
                        word_prosody,
                        word_markers,
                        playhead_ratio: None,
                        is_recording_guide: false,
                        recording_overlay: None,
                    }
                })
                .await
                .unwrap_or_default()
            },
            move |data| Message::DeckComputed(req_id, data),
        )
    }

    fn clear_translation_state(&mut self) {
        self.selected_word_range = None;
        self.translation_loading = false;
        self.translation_query.clear();
        self.translation_result = None;
        self.translation_error = None;
    }

    fn request_translation(&mut self, query: String) -> Task<Message> {
        let src_lang = self
            .active_media
            .as_ref()
            .map(|m| normalize_lang_code(&m.language))
            .unwrap_or_else(|| "en".to_string());
        let dst_lang = self.target_lang.clone();
        let cache_key = translation_cache_key(&query, &src_lang, &dst_lang);

        self.translation_req_id = self.translation_req_id.wrapping_add(1);
        let req_id = self.translation_req_id;
        self.translation_query = query.clone();
        self.translation_error = None;

        if let Ok(Some(cached_json)) = self.db.get_cached_translation(&cache_key)
            && let Ok(parsed) = serde_json::from_str::<TranslationResult>(&cached_json)
        {
            self.translation_loading = false;
            self.translation_result = Some(parsed);
            return Task::none();
        }

        self.translation_loading = true;
        self.translation_result = None;
        Task::perform(
            async move {
                translate_text(&query, &src_lang, &dst_lang)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |res| Message::TranslationFinished(req_id, res),
        )
    }

    fn update_playhead_ratio(&mut self, pos_ms: u64) {
        if !self.clock.is_playing() && !self.clock.is_paused() {
            self.deck_data.playhead_ratio = None;
            return;
        }
        if let Some(take_p) = self.clock.take_progress() {
            let (r0, r1) = self
                .deck_data
                .comparison
                .as_ref()
                .map_or((0.0, 1.0), |c| c.native_active_range);
            self.deck_data.playhead_ratio = Some((r0 + take_p * (r1 - r0)).clamp(0.0, 1.0));
            return;
        }
        if let Some(seg) = self.segments.get(self.active_segment_idx) {
            let dur = seg.end_ms.saturating_sub(seg.start_ms).max(1);
            if pos_ms >= seg.start_ms && pos_ms <= seg.end_ms {
                let ratio = pos_ms.saturating_sub(seg.start_ms) as f32 / dur as f32;
                self.deck_data.playhead_ratio = Some(ratio);
            } else {
                self.deck_data.playhead_ratio = None;
            }
        }
    }

    fn toggle_play_pause(&mut self) {
        self.cancel_pending_recording();
        if self.clock.is_playing() {
            self.player.pause();
        } else if self.clock.is_paused() {
            self.player.resume();
        } else {
            self.play_current_selection();
        }
    }

    fn play_current_selection(&mut self) {
        let s = self.ui_lang.strings();
        let Some(native) = &self.native_audio else {
            return;
        };

        if self.practice_mode == PracticeMode::Stream {
            let start_ms = self
                .segments
                .get(self.active_segment_idx)
                .map_or(0, |seg| seg.start_ms);
            let slice = native.slice_ms(start_ms, native.duration_ms());
            if let Err(e) = self
                .player
                .play_native(&slice, start_ms, self.speed_rate, false, 0)
            {
                self.status_line = format!("Audio error: {e}");
            }
            return;
        }

        let Some(seg) = self.segments.get(self.active_segment_idx) else {
            return;
        };
        let native_slice = native.slice_ms(seg.start_ms, seg.end_ms);

        let res = match self.listen_mode {
            ListenMode::Native => self.player.play_native(
                &native_slice,
                seg.start_ms,
                self.speed_rate,
                self.loop_enabled,
                200,
            ),
            ListenMode::UserTake => {
                if let Some(take) = self.takes.get(self.selected_take_idx) {
                    match read_wav(std::path::Path::new(&take.audio_path)) {
                        Ok(user_audio) => self.player.play_take(&user_audio, seg.start_ms),
                        Err(e) => {
                            self.status_line = format!("Failed to read take WAV: {e}");
                            return;
                        }
                    }
                } else {
                    self.status_line = s.status_no_take.to_string();
                    return;
                }
            }
            ListenMode::AbCompare => {
                if let Some(take) = self.takes.get(self.selected_take_idx) {
                    match read_wav(std::path::Path::new(&take.audio_path)) {
                        Ok(user_audio) => self.player.play_ab_compare(
                            &native_slice,
                            seg.start_ms,
                            self.speed_rate,
                            &user_audio,
                        ),
                        Err(e) => {
                            self.status_line = format!("Failed to read take WAV: {e}");
                            return;
                        }
                    }
                } else {
                    self.player.play_native(
                        &native_slice,
                        seg.start_ms,
                        self.speed_rate,
                        false,
                        200,
                    )
                }
            }
        };

        if let Err(e) = res {
            self.status_line = format!("Audio error: {e}");
        }
    }

    fn cancel_pending_recording(&mut self) {
        match self.recording_phase {
            RecordingPhase::CountIn { .. } => {
                self.recording_phase = RecordingPhase::Idle;
                self.deck_data.is_recording_guide = false;
                self.deck_data.recording_overlay = None;
                self.deck_data.playhead_ratio = None;
            }
            RecordingPhase::WaitingForVoice { .. } | RecordingPhase::Active { .. } => {
                self.recorder.cancel();
                self.recording_phase = RecordingPhase::Idle;
                self.deck_data.is_recording_guide = false;
                self.deck_data.recording_overlay = None;
                self.deck_data.playhead_ratio = None;
            }
            RecordingPhase::Idle => {}
        }
    }

    fn toggle_recording(&mut self) -> Task<Message> {
        let s = self.ui_lang.strings();
        match self.recording_phase {
            RecordingPhase::CountIn { .. } | RecordingPhase::WaitingForVoice { .. } => {
                self.cancel_pending_recording();
                self.status_line.clear();
                Task::none()
            }
            RecordingPhase::Active { .. } => {
                self.recording_phase = RecordingPhase::Idle;
                self.deck_data.is_recording_guide = false;
                self.deck_data.recording_overlay = None;
                self.deck_data.playhead_ratio = None;
                let Some(media) = &self.active_media else {
                    self.recorder.cancel();
                    return Task::none();
                };
                let Some(seg) = self.segments.get(self.active_segment_idx).cloned() else {
                    self.recorder.cancel();
                    return Task::none();
                };
                self.clock.set_position_ms(seg.start_ms);
                let Ok(layout) = self.paths.ensure_media_dir(&media.id) else {
                    self.recorder.cancel();
                    return Task::none();
                };
                let take_path = layout
                    .takes_dir
                    .join(format!("take_{}.wav", Uuid::new_v4().simple()));

                match self.recorder.stop_and_save(&take_path) {
                    Ok(user_audio) => {
                        if let Some(native) = self.native_audio.as_ref().map(Arc::clone) {
                            self.deck_req_id = self.deck_req_id.wrapping_add(1);
                            let req_id = self.deck_req_id;
                            let start_ms = seg.start_ms;
                            let end_ms = seg.end_ms;
                            let segment_id = seg.id;
                            let duration_ms = user_audio.duration_ms();
                            let take_path_str = take_path.display().to_string();
                            self.deck_loading = true;
                            self.status_line = s.lbl_analyzing_deck.to_string();
                            return Task::perform(
                                async move {
                                    tokio::task::spawn_blocking(move || {
                                        let native_slice = native.slice_ms(start_ms, end_ms);
                                        compare_speech(&native_slice, &user_audio, 140)
                                    })
                                    .await
                                    .ok()
                                },
                                move |opt_report| match opt_report {
                                    Some(report) => Message::TakeAnalyzed {
                                        req_id,
                                        segment_id,
                                        audio_path: take_path_str,
                                        duration_ms,
                                        report: Box::new(report),
                                    },
                                    None => Message::DeckComputed(req_id, DeckData::default()),
                                },
                            );
                        }
                    }
                    Err(e) => {
                        self.status_line = format!("Recording error: {e}");
                    }
                }
                Task::none()
            }
            RecordingPhase::Idle => {
                if self.loading_media.is_some() || self.segments.is_empty() {
                    return Task::none();
                }
                self.player.stop();
                let seg_start = self
                    .segments
                    .get(self.active_segment_idx)
                    .map(|seg| seg.start_ms);

                match self.record_start_mode {
                    RecordStartMode::CountIn => {
                        self.recording_phase = RecordingPhase::CountIn {
                            started_at: Instant::now(),
                        };
                        if let Some(start_ms) = seg_start {
                            self.clock.set_position_ms(start_ms);
                        }
                        self.deck_data.playhead_ratio = Some(0.0);
                        self.deck_data.is_recording_guide = true;
                        self.deck_data.recording_overlay = Some(DeckRecordingOverlay::CountIn {
                            number: 3,
                            progress: 0.0,
                        });
                        self.status_line = s.status_count_in.to_string();
                    }
                    RecordStartMode::Voice => {
                        if let Err(e) = self.recorder.start() {
                            self.status_line = format!("Microphone error: {e}");
                        } else {
                            self.recording_phase = RecordingPhase::WaitingForVoice {
                                armed_at: Instant::now(),
                                voice_hits: 0,
                                noise_floor_rms: 0.005,
                                noise_samples: 0,
                            };
                            if let Some(start_ms) = seg_start {
                                self.clock.set_position_ms(start_ms);
                            }
                            self.deck_data.playhead_ratio = Some(0.0);
                            self.deck_data.is_recording_guide = true;
                            self.deck_data.recording_overlay =
                                Some(DeckRecordingOverlay::WaitingForVoice);
                            self.status_line = s.status_waiting_voice.to_string();
                        }
                    }
                    RecordStartMode::Instant => {
                        if let Err(e) = self.recorder.start() {
                            self.status_line = format!("Microphone error: {e}");
                        } else {
                            self.recording_phase = RecordingPhase::Active {
                                guide_started_at: Instant::now(),
                            };
                            if let Some(start_ms) = seg_start {
                                self.clock.set_position_ms(start_ms);
                            }
                            self.deck_data.playhead_ratio = Some(0.0);
                            self.deck_data.is_recording_guide = true;
                            self.deck_data.recording_overlay = None;
                            self.status_line = s.status_recording_hint.to_string();
                        }
                    }
                }
                Task::none()
            }
        }
    }
}

fn find_video_source_in(dir: &std::path::Path) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        matches!(ext.as_str(), "mp4" | "mkv" | "mov" | "webm").then_some(path)
    })
}

fn scan_installed_models(models_dir: &std::path::Path) -> HashSet<WhisperModelKind> {
    WhisperModelKind::ALL
        .iter()
        .copied()
        .filter(|kind| kind.is_installed(models_dir))
        .collect()
}

/// Remove orphaned UUID media directories left behind by failed imports or old manual deletions.
fn cleanup_orphaned_media_dirs(paths: &AppPaths, db: &Database) {
    let Ok(items) = db.list_media_items() else {
        return;
    };
    let valid_ids: HashSet<String> = items.into_iter().map(|m| m.id).collect();
    let Ok(entries) = std::fs::read_dir(paths.media_root()) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        // Reject symlinks and non-directories without following links.
        if !file_type.is_dir() {
            continue;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if AppPaths::validate_media_id(name).is_ok() && !valid_ids.contains(name) {
            let _ = paths.remove_media_dir(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RecordStartMode;

    #[test]
    fn record_start_mode_roundtrips_settings() {
        for mode in [
            RecordStartMode::CountIn,
            RecordStartMode::Voice,
            RecordStartMode::Instant,
        ] {
            let quoted = format!("\"{}\"", mode.as_setting());
            assert_eq!(RecordStartMode::from_setting(&quoted), mode);
            assert_eq!(RecordStartMode::from_setting(mode.as_setting()), mode);
        }
        assert_eq!(
            RecordStartMode::from_setting("unknown"),
            RecordStartMode::CountIn
        );
    }
}
