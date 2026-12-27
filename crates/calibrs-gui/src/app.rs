//! Application state, messages and update logic (Elm architecture).

use crate::reader::{ReaderEvent, ReaderState, ReaderView};
use crate::table::TableState;
use crate::views::{self, backdrop::Page, grid::Card};
use calibrs_core::config::{Config, Paths};
use calibrs_core::db::BookQuery;
use calibrs_core::device::{self, ComicProfile, Device, DeviceBook, KoboModel};
use calibrs_core::model::*;
use calibrs_core::pages::{PagePreview, PageSource};
use calibrs_core::scan::{self, ScanEvent, ScanSummary};
use calibrs_core::{Db, edit, import, kobo, launcher};
use iced::futures::SinkExt;
use iced::widget::operation::{self, AbsoluteOffset};
use iced::widget::scrollable::Viewport;
use iced::{Subscription, Task, keyboard, window};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    /// One pile per library type (and per connected device).
    Home,
    /// Series piles and standalone books of a library type.
    Kind(LibraryKind),
    SeriesDetail(Id),
    BookDetail(Id),
    /// Metadata editor for the books of the screen it was opened from.
    Table(TableScope),
    Settings,
    /// Version, licence and links to the project.
    About,
    /// The library folders, one tile each.
    Libraries,
    /// Form adding a library folder.
    AddLibrary,
    /// Options of one library (organization of the files, rescan, removal).
    LibrarySettings(Id),
    /// Books stored on the device mounted at this path.
    Device(PathBuf),
    /// The book open in the built-in reader.
    Reader(Id),
}

impl Route {
    /// Routes whose content is a grid of cards.
    pub fn is_grid(&self) -> bool {
        matches!(
            self,
            Route::Home | Route::Kind(_) | Route::Device(_) | Route::Libraries
        )
    }

    /// Without any library yet, Home is replaced by the form adding one.
    pub fn landing(self, has_libraries: bool) -> Route {
        match self {
            Route::Home if !has_libraries => Route::AddLibrary,
            route => route,
        }
    }

    /// Routes managing the library folders.
    pub fn is_libraries(&self) -> bool {
        matches!(
            self,
            Route::Libraries | Route::AddLibrary | Route::LibrarySettings(_)
        )
    }

    /// Routes that the search replaces with a flat list of results.
    pub fn is_searchable(&self) -> bool {
        matches!(
            self,
            Route::Home | Route::Kind(_) | Route::SeriesDetail(_) | Route::BookDetail(_)
        )
    }
}

/// Books listed by the metadata editor: those of the breadcrumb it was opened from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TableScope {
    All,
    Kind(LibraryKind),
    Series(Id),
    Book(Id),
}

impl TableScope {
    /// The books shown by a route; screens that are not part of the browsing give all books.
    pub fn of(route: &Route) -> Self {
        match route {
            Route::Kind(k) => TableScope::Kind(*k),
            Route::SeriesDetail(id) => TableScope::Series(*id),
            Route::BookDetail(id) | Route::Reader(id) => TableScope::Book(*id),
            Route::Table(scope) => *scope,
            Route::Home
            | Route::Settings
            | Route::About
            | Route::Libraries
            | Route::AddLibrary
            | Route::LibrarySettings(_)
            | Route::Device(_) => TableScope::All,
        }
    }

    /// The screen whose books are edited.
    pub fn route(self) -> Route {
        match self {
            TableScope::All => Route::Home,
            TableScope::Kind(k) => Route::Kind(k),
            TableScope::Series(id) => Route::SeriesDetail(id),
            TableScope::Book(id) => Route::BookDetail(id),
        }
    }
}

/// How long the fade of a screen without cards (detail pages) lasts.
pub const PAGE_FADE: f32 = 0.28;
/// Total time of the transition: the cascade of the last card must have ended.
pub const ANIMATION_TOTAL: f32 = crate::views::grid::PILE_REVEAL
    + crate::views::grid::REVEAL_STAGGER * crate::views::grid::REVEAL_MAX_INDEX as f32;

#[derive(Debug, Clone)]
pub enum Message {
    /// The window exists: macOS tweaks that winit would reset while launching.
    Launched,
    Navigate(Route),
    Frame(Instant),
    MenuToggle(bool),
    Scrolled(Viewport),
    SearchChanged(String),
    SearchDebounced(u64),
    SortChanged(SortBy),
    PageBackgroundChanged(PageBackground),
    CardWidthChanged(f32),
    CardWidthReleased,

    OpenBook(Id),
    /// The window to put the reader's webview in.
    ReaderWindow(Option<window::Id>),
    ReaderCreated(Result<(), String>),
    ReaderIpc(iced_wry::IpcMessage),
    /// Next page (`true`) or previous one.
    ReaderTurn(bool),
    /// The progress slider is being dragged to this share of the book.
    ReaderSeek(f32),
    ReaderSeekReleased,
    ReaderKey(keyboard::Event),
    /// The pages of a comic or PDF were listed; show the given page.
    PagesOpened(Id, usize, Result<Arc<PageSource>, String>),
    PageLoaded(Id, usize, Result<PagePreview, String>),
    ReaderKindChanged(Format, ReaderKind),
    OpenDeviceBook(PathBuf),
    RevealDeviceBook(PathBuf),
    RemoveDeviceBook(PathBuf),
    RevealBook(Id),
    SetReadStatus(Id, ReadStatus),
    SetSeriesRead(Id, ReadStatus),
    UpgradeBook(Id),
    UpgradeSeries(Id),
    EpubsUpgraded(Vec<Result<bool, String>>),
    ToggleProposeCbz(bool),
    ConvertBook(Id),
    SendToKobo(Id),
    /// Send the book again, overwriting the copy already on the device.
    ResendToKobo(Id),
    /// Send the books of the series that the device does not have yet.
    SendSeriesToKobo(Id),
    SendDialogScreen(ScreenChoice),
    SendDialogWidth(String),
    SendDialogHeight(String),
    SendDialogColor(bool),
    SendDialogConfirm,
    SendDialogCancel,
    SentToKobo(SendProgress),
    ConvertSeries(Id),
    CbrsConverted(Vec<Result<bool, String>>),

    StartEdit,
    EditField(EditField, String),
    SaveEdit,
    CancelEdit,
    PickCover,
    CoverPicked(Option<PathBuf>),
    CoverSet(Result<(), String>),

    TableEdit(Id, EditField, String),
    /// A key pressed while the table is shown; arrows and tab move the focus.
    TableKey(keyboard::Event),
    /// Move the focus of the table, knowing what has the focus now.
    TableMove(crate::table::Step, views::table::Probe),
    TableSort(crate::table::Column),
    TableToggleColumn(crate::table::Column),
    TableColumnsMenu(bool),
    /// Right click > "Update for all" on a column header.
    TableFillOpen(crate::table::Column),
    TableFillInput(String),
    TableFillMode(crate::table::FillMode),
    TableFillFind(String),
    TableFillReplace(String),
    TableFillPattern(String),
    TableFillApply,
    TableFillCancel,
    TableDiscard,
    TableSave,
    Saved(SaveProgress),

    NewLibraryName(String),
    NewLibraryKind(LibraryKind),
    PickFolder,
    FolderPicked(Option<PathBuf>),
    FolderPreviewed(PathBuf, scan::FolderPreview),
    AddLibrary,
    RemoveLibrary(Id),
    ConfirmRemove(Option<Id>),
    Rescan(Id),
    /// Choose files to copy into a library.
    PickImport(Id),
    ImportPicked(Id, Vec<PathBuf>),
    LibraryFormatChanged(Id, String),
    /// Hide a library from the combined views (`true`), or show it again.
    SetLibraryHidden(Id, bool),
    /// A preset format chosen for a library (`None`: files are not moved).
    OrganizePreset(Id, Option<&'static str>),
    /// "Custom" chosen among the organize formats: show the editor.
    OrganizeCustom,
    RevealLibrary(Id),
    /// Open a web page in the default browser.
    OpenLink(String),
    OrganizeLibrary(Id),
    LibraryOrganized(Result<(usize, usize), String>),
    RescanAll,
    Scan(Id, Result<ScanEvent, String>),
    FsChanged(Id),
    ReaderChanged(Format, String),
    ToggleWatch(bool),
    ToggleProposeEpub3(bool),

    DevicesChanged(Vec<Device>),
    DeviceBooksLoaded(PathBuf, Vec<DeviceBook>),
    ToggleKoboSync(bool),
    ToggleKoboSeries(bool),
    /// Number of books whose progress was imported from a Kobo.
    KoboSynced(Result<usize, String>),
    KoboSeriesWritten(Result<usize, String>),

    HoverBook(PathBuf),
    /// The cursor left the card of this book.
    UnhoverBook(PathBuf),
    HoverSettled(u64),
    BackdropLoaded(PathBuf, Vec<Page>),

    DismissStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditField {
    Title,
    Authors,
    Series,
    Index,
    Description,
    Language,
    Publisher,
    Published,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditForm {
    pub title: String,
    pub authors: String,
    pub series: String,
    pub index: String,
    pub description: String,
    pub language: String,
    pub publisher: String,
    pub published: String,
}

impl EditForm {
    pub fn from_book(b: &Book) -> Self {
        let fmt = |n: f32| {
            if n.fract() == 0.0 {
                format!("{}", n as i64)
            } else {
                n.to_string()
            }
        };
        EditForm {
            title: b.title.clone(),
            authors: b.authors.join(", "),
            series: b.series_name.clone().unwrap_or_default(),
            index: b.series_index.map(fmt).unwrap_or_default(),
            description: b.description.clone().unwrap_or_default(),
            language: b.language.clone().unwrap_or_default(),
            publisher: b.publisher.clone().unwrap_or_default(),
            published: b.published_at.clone().unwrap_or_default(),
        }
    }

    pub fn field(&self, field: EditField) -> &str {
        match field {
            EditField::Title => &self.title,
            EditField::Authors => &self.authors,
            EditField::Series => &self.series,
            EditField::Index => &self.index,
            EditField::Description => &self.description,
            EditField::Language => &self.language,
            EditField::Publisher => &self.publisher,
            EditField::Published => &self.published,
        }
    }

    pub fn field_mut(&mut self, field: EditField) -> &mut String {
        match field {
            EditField::Title => &mut self.title,
            EditField::Authors => &mut self.authors,
            EditField::Series => &mut self.series,
            EditField::Index => &mut self.index,
            EditField::Description => &mut self.description,
            EditField::Language => &mut self.language,
            EditField::Publisher => &mut self.publisher,
            EditField::Published => &mut self.published,
        }
    }

    pub fn to_edit(&self) -> BookEdit {
        BookEdit {
            title: self.title.trim().to_owned(),
            authors: self
                .authors
                .split([',', ';'])
                .map(|a| a.trim().to_owned())
                .filter(|a| !a.is_empty())
                .collect(),
            series: Some(self.series.trim().to_owned()).filter(|s| !s.is_empty()),
            series_index: self.index.trim().replace(',', ".").parse().ok(),
            description: Some(self.description.trim().to_owned()).filter(|d| !d.is_empty()),
            language: opt(&self.language),
            publisher: opt(&self.publisher),
            published_at: opt(&self.published),
        }
    }
}

fn opt(s: &str) -> Option<String> {
    Some(s.trim().to_owned()).filter(|s| !s.is_empty())
}

/// Screen offered by the "send a comic" dialog: a known model or any size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenChoice {
    Model(&'static KoboModel),
    Custom,
}

impl ScreenChoice {
    pub fn all() -> Vec<ScreenChoice> {
        device::KOBO_MODELS
            .iter()
            .map(ScreenChoice::Model)
            .chain([ScreenChoice::Custom])
            .collect()
    }
}

impl std::fmt::Display for ScreenChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScreenChoice::Model(m) => write!(f, "{} — {}×{}", m.name, m.width, m.height),
            ScreenChoice::Custom => f.write_str("Custom size"),
        }
    }
}

/// A book sent to a device, as one step of a send.
#[derive(Debug, Clone)]
pub struct SendProgress {
    pub title: String,
    pub result: Result<PathBuf, String>,
    /// Books handled so far, including this one, out of `total`.
    pub done: usize,
    pub total: usize,
    /// Books that failed so far, including this one.
    pub failed: usize,
}

/// A book whose metadata edit was saved, as one step of a save.
#[derive(Debug, Clone)]
pub struct SaveProgress {
    pub id: Id,
    pub title: String,
    pub result: Result<(), String>,
    /// Books handled so far, including this one, out of `total`.
    pub done: usize,
    pub total: usize,
    /// Books that failed so far, including this one.
    pub failed: usize,
}

/// Dialog asking how to prepare comics before sending them to a Kobo.
#[derive(Debug, Clone)]
pub struct SendDialog {
    /// What is sent: a book title, or a series and its number of books.
    pub title: String,
    pub books: Vec<Book>,
    /// Overwrite the copies already on the device.
    pub resend: bool,
    pub device: Device,
    pub screen: ScreenChoice,
    pub width: String,
    pub height: String,
    pub color: bool,
}

impl SendDialog {
    /// Start from the settings last used for this device, else from its model.
    fn new(
        title: String,
        books: Vec<Book>,
        resend: bool,
        device: Device,
        saved: Option<&ComicProfile>,
    ) -> Self {
        let model = device.model.unwrap_or_else(device::default_model);
        let profile = saved.cloned().unwrap_or_else(|| model.profile());
        let screen = profile
            .model
            .as_deref()
            .and_then(KoboModel::by_name)
            .filter(|m| (m.width, m.height) == (profile.width, profile.height))
            .map_or(ScreenChoice::Custom, ScreenChoice::Model);
        SendDialog {
            title,
            books,
            resend,
            device,
            screen,
            width: profile.width.to_string(),
            height: profile.height.to_string(),
            color: profile.color,
        }
    }

    /// Key of the device in `Config::kobo_comics`.
    fn device_key(device: &Device) -> String {
        device
            .serial
            .clone()
            .unwrap_or_else(|| "default".to_owned())
    }

    fn select(&mut self, screen: ScreenChoice) {
        self.screen = screen;
        if let ScreenChoice::Model(m) = screen {
            self.width = m.width.to_string();
            self.height = m.height.to_string();
            self.color = m.color;
        }
    }

    /// A size typed by hand no longer matches the model: it becomes custom.
    fn resized(&mut self) {
        if let ScreenChoice::Model(m) = self.screen
            && self.size() != Some((m.width, m.height))
        {
            self.screen = ScreenChoice::Custom;
        }
    }

    fn size(&self) -> Option<(u32, u32)> {
        let side = |s: &str| {
            s.trim()
                .parse::<u32>()
                .ok()
                .filter(|v| (device::MIN_SIDE..=device::MAX_SIDE).contains(v))
        };
        Some((side(&self.width)?, side(&self.height)?))
    }

    /// The settings to send with, or `None` while the size is invalid.
    pub fn profile(&self) -> Option<ComicProfile> {
        let (width, height) = self.size()?;
        Some(ComicProfile {
            model: match self.screen {
                ScreenChoice::Model(m) => Some(m.name.to_owned()),
                ScreenChoice::Custom => None,
            },
            width,
            height,
            color: self.color,
        })
    }
}

#[derive(Debug, Clone)]
pub struct NewLibrary {
    pub name: String,
    pub path: Option<PathBuf>,
    pub kind: LibraryKind,
    /// Files and covers found in `path`; `None` while it is being read.
    pub preview: Option<scan::FolderPreview>,
    /// The folder drawn like the piles of the Libraries screen.
    pub card: Card,
}

impl Default for NewLibrary {
    fn default() -> Self {
        let mut form = NewLibrary {
            name: String::new(),
            path: None,
            kind: LibraryKind::default(),
            preview: None,
            card: add_library_card(),
        };
        form.refresh_card();
        form
    }
}

impl NewLibrary {
    /// Rebuild `card` after a change of the form.
    pub fn refresh_card(&mut self) {
        let card = &mut self.card;
        card.on_press = Message::PickFolder;
        if self.path.is_none() {
            card.title = "Choose a folder".to_owned();
            card.subtitle = Some("EPUB, CBZ, CBR or PDF files".to_owned());
            return;
        }
        card.title = Some(self.name.trim())
            .filter(|n| !n.is_empty())
            .unwrap_or("Library")
            .to_owned();
        card.badge = Some(self.kind.label().to_owned());
        card.icon = None;
        let covers = self.preview.as_ref().map_or(&[][..], |p| &p.covers[..]);
        card.cover = covers.first().cloned();
        card.pile = Some(covers.iter().skip(1).cloned().collect());
        card.subtitle = Some(match &self.preview {
            None => "Looking for books…".to_owned(),
            Some(p) => match p.total() {
                0 => "No book found".to_owned(),
                1 => "1 file".to_owned(),
                n => format!("{n} files"),
            },
        });
    }
}

/// What a library scan (or import) is busy with.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum ScanPhase {
    /// Walking the folder: the number of files to read is not known yet.
    #[default]
    Listing,
    /// Copying an imported file (its name) into the library folder.
    Copying(String),
    /// Reading new and changed files.
    Reading,
    /// Moving imported books where the library's format says.
    Organizing,
}

#[derive(Debug, Clone, Default)]
pub struct ScanProgress {
    pub phase: ScanPhase,
    pub done: usize,
    pub total: usize,
}

impl ScanProgress {
    /// Share done, when it is known.
    pub fn fraction(&self) -> Option<f32> {
        (self.phase != ScanPhase::Listing && self.total > 0)
            .then(|| self.done as f32 / self.total as f32)
    }

    /// "Importing 1/3: book.epub", "Reading 12/40", …
    pub fn label(&self) -> String {
        let (done, total) = (self.done, self.total);
        match &self.phase {
            ScanPhase::Listing => "Listing files…".into(),
            ScanPhase::Copying(name) => format!("Importing {}/{total}: {name}", done + 1),
            ScanPhase::Reading => format!("Reading files {done}/{total}"),
            ScanPhase::Organizing => format!("Organizing {}/{total}", done + 1),
        }
    }
}

pub struct App {
    pub paths: Paths,
    pub config: Config,
    pub db: Result<Db, String>,
    pub libraries: Vec<Library>,
    pub route: Route,
    /// Progress of the screen transition, from 0 to 1 (1 = finished).
    /// Seconds since the last navigation (infinite when idle).
    pub anim_elapsed: f32,
    anim_start: Option<Instant>,
    /// The "⋮" menu is open.
    pub menu_open: bool,

    pub search: String,
    search_generation: u64,
    /// Whether the search results were shown at the last debounced search.
    results_shown: bool,
    pub scroll_y: f32,

    pub cards: Vec<Card>,
    pub series: Option<Series>,
    pub series_books: Vec<Card>,
    pub book: Option<Book>,
    /// Share of `book` read in the built-in reader.
    pub book_progress: Option<f64>,
    /// The book open in the built-in reader (`Route::Reader`).
    pub reader: Option<ReaderState>,
    /// Blurred pages of the last books shown as a backdrop, most recent last.
    backdrops: Vec<(PathBuf, Vec<Page>)>,
    loading_backdrops: HashSet<PathBuf>,
    /// File of the book card under the cursor.
    pub hovered: Option<PathBuf>,
    hover_generation: u64,
    /// File of the book whose pages are behind the grid (kept while they fade out).
    pub hover_backdrop: Option<PathBuf>,
    pub edit: Option<EditForm>,
    pub table: TableState,

    pub new_library: NewLibrary,
    pub confirm_remove: Option<Id>,
    /// A few books of the library open in `Route::LibrarySettings`, to preview its format.
    pub organize_samples: Vec<Book>,
    /// The custom format editor is open even though the format matches a preset.
    pub organize_custom: bool,
    /// Open while choosing how to send a comic to a Kobo.
    pub send_dialog: Option<SendDialog>,
    pub scanning: HashMap<Id, ScanProgress>,
    pending_rescan: HashSet<Id>,
    pub status: Option<String>,
    pub upgrading: bool,
    /// Metadata edits being written: books done out of the total.
    pub saving: Option<(usize, usize)>,
    /// E-readers currently connected over USB.
    pub devices: Vec<Device>,
    /// Books stored on each connected device, by mount point (absent while loading).
    pub device_books: HashMap<PathBuf, Vec<DeviceBook>>,
    /// `device::match_key` of every book on a connected device.
    device_keys: HashSet<String>,
    loading_devices: HashSet<PathBuf>,
}

impl App {
    pub fn new() -> (Self, Task<Message>) {
        let (paths, config, db) = match Paths::detect() {
            Ok(paths) => {
                let config = Config::load(&paths.config).unwrap_or_else(|e| {
                    tracing::warn!("invalid config, using defaults: {e}");
                    Config::default()
                });
                let db = Db::open(&paths.db).map_err(|e| e.to_string());
                (paths, config, db)
            }
            Err(e) => (
                Paths::in_dir(&std::env::temp_dir().join("calibrs")),
                Config::default(),
                Err(e.to_string()),
            ),
        };
        let mut app = App {
            paths,
            config,
            db,
            libraries: Vec::new(),
            route: Route::Home,
            anim_elapsed: f32::INFINITY,
            anim_start: None,
            menu_open: false,
            search: String::new(),
            search_generation: 0,
            results_shown: false,
            scroll_y: 0.0,
            cards: Vec::new(),
            series: None,
            series_books: Vec::new(),
            book: None,
            book_progress: None,
            reader: None,
            backdrops: Vec::new(),
            loading_backdrops: HashSet::new(),
            hovered: None,
            hover_generation: 0,
            hover_backdrop: None,
            edit: None,
            table: TableState::default(),
            new_library: NewLibrary::default(),
            confirm_remove: None,
            organize_samples: Vec::new(),
            organize_custom: false,
            send_dialog: None,
            scanning: HashMap::new(),
            pending_rescan: HashSet::new(),
            status: None,
            upgrading: false,
            saving: None,
            devices: Vec::new(),
            device_books: HashMap::new(),
            device_keys: HashSet::new(),
            loading_devices: HashSet::new(),
        };
        app.table.set_visible_from_keys(&app.config.table_columns);
        app.reload_libraries();
        if app.db.is_ok() {
            app.route = Route::Home.landing(!app.libraries.is_empty());
        }
        app.reload();
        // Pick up changes made while the app was closed.
        let ids: Vec<Id> = app.libraries.iter().map(|l| l.id).collect();
        let tasks = ids.into_iter().map(|id| app.start_scan(id));
        // The Dock icon and menu must be set once the window exists: winit resets them
        // while launching.
        let launched = iced::window::oldest().and_then(|_| Task::done(Message::Launched));
        let task = Task::batch(tasks.chain(std::iter::once(launched)).collect::<Vec<_>>());
        (app, task)
    }

    pub fn title(&self) -> String {
        match &self.route {
            Route::SeriesDetail(_) => self
                .series
                .as_ref()
                .map(|s| format!("{} — calibrs", s.name)),
            Route::BookDetail(_) | Route::Reader(_) => {
                self.book.as_ref().map(|b| format!("{} — calibrs", b.title))
            }
            _ => None,
        }
        .unwrap_or_else(|| "calibrs".into())
    }

    pub fn library_kind(&self, id: Id) -> Option<LibraryKind> {
        self.libraries.iter().find(|l| l.id == id).map(|l| l.kind)
    }

    pub fn library_name(&self, id: Id) -> Option<&str> {
        self.libraries
            .iter()
            .find(|l| l.id == id)
            .map(|l| l.name.as_str())
    }

    fn report<T>(&mut self, r: calibrs_core::Result<T>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                tracing::error!("{e}");
                self.status = Some(format!("Error: {e}"));
                None
            }
        }
    }

    /// Upgrade EPUB files to EPUB 3 on a background thread.
    fn start_upgrade(&mut self, ids: Vec<Id>) -> Task<Message> {
        if self.upgrading || ids.is_empty() {
            return Task::none();
        }
        self.upgrading = true;
        self.status = Some(format!("Upgrading {} book(s) to EPUB 3…", ids.len()));
        let db_path = self.paths.db.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let results = match Db::open(&db_path) {
                Ok(db) => edit::upgrade_batch(&db, &ids)
                    .into_iter()
                    .map(|(_, r)| r.map_err(|e| e.to_string()))
                    .collect(),
                Err(e) => ids.iter().map(|_| Err(e.to_string())).collect(),
            };
            let _ = tx.send(results);
        });
        Task::perform(
            async move { rx.await.unwrap_or_default() },
            Message::EpubsUpgraded,
        )
    }

    /// Convert CBR files to CBZ on a background thread.
    fn start_convert(&mut self, ids: Vec<Id>) -> Task<Message> {
        if self.upgrading || ids.is_empty() {
            return Task::none();
        }
        self.upgrading = true;
        self.status = Some(format!("Converting {} book(s) to CBZ…", ids.len()));
        let db_path = self.paths.db.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let results = match Db::open(&db_path) {
                Ok(db) => edit::convert_batch(&db, &ids)
                    .into_iter()
                    .map(|(_, r)| r.map_err(|e| e.to_string()))
                    .collect(),
                Err(e) => ids.iter().map(|_| Err(e.to_string())).collect(),
            };
            let _ = tx.send(results);
        });
        Task::perform(
            async move { rx.await.unwrap_or_default() },
            Message::CbrsConverted,
        )
    }

    fn reload_libraries(&mut self) {
        if let Ok(db) = &self.db {
            let r = db.libraries();
            if let Some(libs) = self.report(r) {
                self.libraries = libs;
            }
        }
    }

    /// The search replaces the current screen with a flat list of results.
    pub fn searching(&self) -> bool {
        !self.search.trim().is_empty() && self.route.is_searchable()
    }

    /// Whether the search results are on screen: they replace it once the debounced
    /// search has loaded them, not at the first key press.
    pub fn showing_results(&self) -> bool {
        self.results_shown
    }

    /// Path shown in the toolbar: each entry but the last one is a link.
    pub fn breadcrumb(&self) -> Vec<(String, Option<Route>)> {
        let mut path = vec![("Home".to_owned(), Some(Route::Home))];
        self.trail(&self.route, &mut path);
        if self.showing_results() {
            path.push(("Search".to_owned(), Some(self.route.clone())));
        }
        // The current screen is the last entry and is not a link.
        if let Some(last) = path.last_mut() {
            last.1 = None;
        }
        path
    }

    /// Entries of the breadcrumb below "Home" that lead to `route`.
    fn trail(&self, route: &Route, path: &mut Vec<(String, Option<Route>)>) {
        let kind_of = |library_id: Id| {
            self.libraries
                .iter()
                .find(|l| l.id == library_id)
                .map(|l| l.kind)
        };
        let push_kind = |path: &mut Vec<_>, kind: Option<LibraryKind>| {
            if let Some(k) = kind {
                path.push((k.label().to_owned(), Some(Route::Kind(k))));
            }
        };
        match route {
            Route::Home => {}
            Route::Kind(k) => push_kind(path, Some(*k)),
            Route::SeriesDetail(_) => {
                if let Some(s) = &self.series {
                    push_kind(path, kind_of(s.library_id));
                    path.push((s.name.clone(), Some(route.clone())));
                }
            }
            Route::BookDetail(_) => {
                if let Some(b) = &self.book {
                    push_kind(path, kind_of(b.library_id));
                    if let (Some(id), Some(name)) = (b.series_id, &b.series_name) {
                        path.push((name.clone(), Some(Route::SeriesDetail(id))));
                    }
                    path.push((b.title.clone(), Some(route.clone())));
                }
            }
            Route::Table(scope) => {
                self.trail(&scope.route(), path);
                path.push(("Edit metadata".to_owned(), Some(route.clone())));
            }
            Route::Reader(id) => {
                self.trail(&Route::BookDetail(*id), path);
                path.push(("Reading".to_owned(), Some(route.clone())));
            }
            Route::Settings => path.push(("Settings".to_owned(), Some(route.clone()))),
            Route::About => path.push(("About".to_owned(), Some(route.clone()))),
            Route::Libraries => path.push(("Libraries".to_owned(), Some(route.clone()))),
            Route::AddLibrary => {
                self.trail(&Route::Libraries, path);
                path.push(("Add library".to_owned(), Some(route.clone())));
            }
            Route::LibrarySettings(id) => {
                self.trail(&Route::Libraries, path);
                let name = self.library_name(*id).unwrap_or("Library");
                path.push((name.to_owned(), Some(route.clone())));
            }
            Route::Device(mount) => {
                let name = self
                    .devices
                    .iter()
                    .find(|d| &d.mount == mount)
                    .map_or("Device", |d| d.kind.label());
                path.push((name.to_owned(), Some(route.clone())));
            }
        }
    }

    /// The library tiles show the scan progress.
    fn refresh_libraries_screen(&mut self) {
        if self.route == Route::Libraries {
            self.reload();
        }
    }

    /// Reload the data shown by the current route.
    fn reload(&mut self) {
        let Ok(db) = &self.db else { return };
        let propose = (self.config.propose_epub3, self.config.propose_cbz);
        let search = Some(self.search.trim().to_owned()).filter(|s| !s.is_empty());
        let device_keys = self.device_keys.clone();
        let device_label = self.devices.first().map(|d| d.kind.label().to_owned());
        let book_cards = |books: Vec<Book>| -> Vec<Card> {
            books
                .into_iter()
                .map(|b| tagged_book_card(b, propose, &device_keys, device_label.as_deref()))
                .collect()
        };
        let searching = self.searching();
        let result: calibrs_core::Result<()> = (|| {
            if searching {
                let scope = match &self.route {
                    Route::Kind(k) => Scope::Kind(*k),
                    _ => Scope::Shown,
                };
                let q = BookQuery {
                    scope,
                    search,
                    sort: self.config.sort,
                    ..Default::default()
                };
                self.cards = book_cards(db.books(&q)?);
                return Ok(());
            }
            match &self.route {
                Route::Home => {
                    let mut cards = Vec::new();
                    for kind in LibraryKind::ALL.iter().copied() {
                        let scope = Scope::Kind(kind);
                        let count = db.book_count(scope)?;
                        if count == 0 && !self.libraries.iter().any(|l| l.kind == kind && !l.hidden)
                        {
                            continue;
                        }
                        cards.push(kind_pile(kind, count, db.sample_covers(scope, 3)?));
                    }
                    for dev in &self.devices {
                        let books = self.device_books.get(&dev.mount);
                        cards.push(device_pile(dev, books.map(Vec::len)));
                    }
                    self.cards = cards;
                }
                Route::Kind(kind) => {
                    let scope = Scope::Kind(*kind);
                    let mut cards = Vec::new();
                    for s in db.series_list(scope, None, self.config.sort)? {
                        let covers = db.series_covers(s.id, 3)?;
                        let first = db.series_first_book(s.id)?;
                        let mut card = series_card(s, propose, device_label.as_deref());
                        card.pages = first;
                        card.cover = covers.first().cloned().or(card.cover);
                        card.pile = Some(covers.into_iter().skip(1).collect());
                        cards.push(card);
                    }
                    let q = BookQuery {
                        scope,
                        no_series: true,
                        sort: self.config.sort,
                        ..Default::default()
                    };
                    cards.extend(book_cards(db.books(&q)?));
                    self.cards = cards;
                }
                Route::SeriesDetail(id) => {
                    self.series = Some(db.series(*id)?);
                    let q = BookQuery {
                        series_id: Some(*id),
                        ..Default::default()
                    };
                    self.series_books = book_cards(db.books(&q)?);
                }
                Route::BookDetail(id) => {
                    self.book = Some(db.book(*id)?);
                    self.book_progress = db.reading_position(*id)?.map(|(_, f)| f);
                }
                Route::Reader(id) => self.book = Some(db.book(*id)?),
                Route::Table(scope) => {
                    let mut q = BookQuery {
                        scope: Scope::Shown,
                        search,
                        sort: self.config.sort,
                        ..Default::default()
                    };
                    match *scope {
                        TableScope::All => {}
                        TableScope::Kind(k) => q.scope = Scope::Kind(k),
                        TableScope::Series(id) => {
                            // The breadcrumb shows the name of the series.
                            self.series = Some(db.series(id)?);
                            q.series_id = Some(id);
                        }
                        TableScope::Book(id) => {
                            let book = db.book(id)?;
                            self.book = Some(book.clone());
                            self.table.set_books(vec![book]);
                            return Ok(());
                        }
                    }
                    self.table.set_books(db.books(&q)?);
                }
                Route::Libraries => {
                    let mut cards = Vec::new();
                    for lib in &self.libraries {
                        let covers = db.sample_covers(Scope::Library(lib.id), 3)?;
                        let status = library_status(lib, self.scanning.get(&lib.id));
                        cards.push(library_pile(lib, status, covers));
                    }
                    cards.push(add_library_card());
                    self.cards = cards;
                }
                Route::Settings | Route::About | Route::AddLibrary => {}
                Route::LibrarySettings(id) => {
                    let Some(lib) = self.libraries.iter().find(|l| l.id == *id) else {
                        return Err(calibrs_core::Error::NotFound);
                    };
                    let covers = db.sample_covers(Scope::Library(lib.id), 3)?;
                    let status = library_status(lib, self.scanning.get(&lib.id));
                    let mut pile = library_pile(lib, status, covers);
                    pile.on_press = Message::RevealLibrary(lib.id);
                    pile.menu = vec![
                        ("Show in folder".to_owned(), Message::RevealLibrary(lib.id)),
                        ("Import files…".to_owned(), Message::PickImport(lib.id)),
                        ("Rescan".to_owned(), Message::Rescan(lib.id)),
                        visibility_entry(lib),
                    ];
                    self.cards = vec![pile];
                    self.organize_samples = db.sample_books(lib.id, 3)?;
                }
                Route::Device(mount) => {
                    self.cards =
                        device_cards(self.device_books.get(mount), &self.search, self.config.sort)
                }
            }
            Ok(())
        })();
        if let Err(calibrs_core::Error::NotFound) = result {
            // The item disappeared (rescan, edit): go back to a safe place.
            self.route = match self.route {
                Route::LibrarySettings(_) => Route::Libraries,
                _ => Route::Home.landing(!self.libraries.is_empty()),
            };
            self.reload();
        } else {
            self.report(result);
        }
    }

    fn navigate(&mut self, route: Route) -> Task<Message> {
        let route = route.landing(!self.libraries.is_empty() || self.db.is_err());
        if route != self.route {
            self.anim_elapsed = 0.0;
            self.anim_start = None;
        }
        if !matches!(route, Route::Reader(_)) {
            // Dropping the controller removes the webview from the window.
            self.reader = None;
        }
        self.route = route;
        self.search.clear();
        self.search_generation += 1;
        self.results_shown = false;
        self.menu_open = false;
        self.edit = None;
        self.confirm_remove = None;
        self.organize_custom = false;
        self.table.fill = None;
        self.scroll_y = 0.0;
        self.reload();
        let scroll = operation::scroll_to(views::grid::GRID_ID, AbsoluteOffset { x: 0.0, y: 0.0 });
        if let Route::Device(mount) = &self.route
            && !self.device_books.contains_key(mount)
        {
            self.cards.clear();
        }
        self.hovered = None;
        self.hover_backdrop = None;
        match (&self.route, &self.book) {
            (Route::BookDetail(id), Some(book)) if book.id == *id => {
                let path = book.path.clone();
                Task::batch([scroll, self.request_backdrop(path)])
            }
            _ => scroll,
        }
    }

    /// Whether the backdrop pages scroll (otherwise they stay still).
    pub fn scrolling_pages(&self) -> bool {
        self.config.page_background == PageBackground::Scrolling
    }

    /// Pages of `path` shown as a backdrop, empty until they are loaded.
    pub fn backdrop_pages(&self, path: &std::path::Path) -> &[Page] {
        if self.config.page_background == PageBackground::Off {
            return &[];
        }
        self.backdrops
            .iter()
            .find(|(p, _)| p == path)
            .map_or(&[], |(_, pages)| pages.as_slice())
    }

    /// Load the backdrop of a book unless it is cached (then mark it as recently used).
    fn request_backdrop(&mut self, path: PathBuf) -> Task<Message> {
        if self.config.page_background == PageBackground::Off {
            return Task::none();
        }
        if let Some(i) = self.backdrops.iter().position(|(p, _)| *p == path) {
            let entry = self.backdrops.remove(i);
            self.backdrops.push(entry);
            return Task::none();
        }
        if !self.loading_backdrops.insert(path.clone()) {
            return Task::none();
        }
        load_backdrop(path)
    }

    /// Read the books of a device in the background.
    fn load_device(&self, mount: PathBuf) -> Task<Message> {
        let covers = self.paths.covers.clone();
        Task::perform(
            async move {
                let path = mount.clone();
                let books = tokio::task::spawn_blocking(move || device::list_books(&path, &covers))
                    .await
                    .unwrap_or_default();
                (mount, books)
            },
            |(mount, books)| Message::DeviceBooksLoaded(mount, books),
        )
    }

    /// Import the reading progress of the device mounted at `mount` in the background,
    /// once its books are listed (they are matched to the library by their metadata).
    fn sync_kobo(&self, mount: &Path) -> Task<Message> {
        let Some(books) = self.device_books.get(mount).cloned() else {
            return Task::none();
        };
        if !self.config.kobo_sync_progress {
            return Task::none();
        }
        let mount = mount.to_owned();
        let db_path = self.paths.db.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let progress = match kobo::read_progress(&mount) {
                        // A Kobo recognised by `.kobo/version` alone has no database.
                        Err(calibrs_core::Error::NotFound) => return Ok(0),
                        r => r?,
                    };
                    kobo::import_progress(&Db::open(&db_path)?, &progress, &books)
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
            },
            Message::KoboSynced,
        )
    }

    /// Write the series of the books on the device mounted at `mount` into its
    /// database in the background: the Kobo does not read them from the files.
    fn write_kobo_series(&self, mount: &Path) -> Task<Message> {
        let Some(books) = self.device_books.get(mount).cloned() else {
            return Task::none();
        };
        if !self.config.kobo_sync_series {
            return Task::none();
        }
        let mount = mount.to_owned();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || match kobo::write_series(&mount, &books) {
                    // A Kobo recognised by `.kobo/version` alone has no database.
                    Err(calibrs_core::Error::NotFound) => Ok(0),
                    r => r,
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
            },
            Message::KoboSeriesWritten,
        )
    }

    /// Whether the book is an EPUB or a comic that a connected device does not have yet.
    pub fn can_send(&self, book: &Book) -> bool {
        !self.devices.is_empty() && is_sendable(book.format) && !self.on_device(book)
    }

    /// Whether the book is an EPUB or a comic already on a connected device.
    pub fn can_resend(&self, book: &Book) -> bool {
        !self.devices.is_empty() && is_sendable(book.format) && self.on_device(book)
    }

    fn on_device(&self, book: &Book) -> bool {
        self.device_keys
            .contains(&device::match_key(&book.title, &book.authors))
    }

    /// Send `books` to the first connected device: EPUBs go straight away,
    /// comics first ask how to prepare their pages. `resend` overwrites the
    /// copies already on the device.
    fn request_send(&mut self, title: String, books: Vec<Book>, resend: bool) -> Task<Message> {
        let Some(device) = self.devices.first().cloned() else {
            return Task::none();
        };
        if books.is_empty() {
            return Task::none();
        }
        if books.iter().all(|b| b.format == Format::Epub) {
            return self.send(books, resend, device, None);
        }
        let saved = self
            .config
            .kobo_comics
            .get(&SendDialog::device_key(&device));
        self.send_dialog = Some(SendDialog::new(title, books, resend, device, saved));
        Task::none()
    }

    fn refresh_device_keys(&mut self) {
        self.device_keys = self
            .device_books
            .values()
            .flatten()
            .map(|b| device::match_key(&b.title, &b.authors))
            .collect();
    }

    /// Send books to a device one after the other in the background; comics are
    /// prepared with `profile`. Each book reports a [`SendProgress`].
    fn send(
        &mut self,
        books: Vec<Book>,
        resend: bool,
        device: Device,
        profile: Option<ComicProfile>,
    ) -> Task<Message> {
        let on_device = self.device_books.get(&device.mount);
        let jobs: Vec<(Book, bool, Option<PathBuf>)> = books
            .into_iter()
            .map(|book| {
                let right_to_left = self
                    .libraries
                    .iter()
                    .any(|l| l.id == book.library_id && l.kind == LibraryKind::Manga);
                let replace = on_device
                    .filter(|_| resend)
                    .and_then(|on| device::existing_kepub(on, &book.title, &book.authors))
                    .map(Path::to_owned);
                (book, right_to_left, replace)
            })
            .collect();
        let total = jobs.len();
        self.status = Some(match &jobs[..] {
            [(book, ..)] => format!("Sending “{}” to the {}…", book.title, device.kind.label()),
            _ => format!("Sending {total} books to the {}…", device.kind.label()),
        });
        let stream = iced::stream::channel(10, async move |mut output| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            std::thread::spawn(move || {
                let mut failed = 0;
                for (done, (book, right_to_left, replace)) in jobs.into_iter().enumerate() {
                    let replace = replace.as_deref();
                    let result = match (book.format, &profile) {
                        (Format::Epub, _) => device::send_epub(&book.path, &device, replace),
                        (_, Some(profile)) => {
                            device::send_comic(&book, &device, profile, right_to_left, replace)
                        }
                        (_, None) => Err(calibrs_core::Error::Unsupported(book.path.clone())),
                    }
                    .map_err(|e| e.to_string());
                    failed += usize::from(result.is_err());
                    let progress = SendProgress {
                        title: book.title,
                        result,
                        done: done + 1,
                        total,
                        failed,
                    };
                    if tx.send(progress).is_err() {
                        break;
                    }
                }
            });
            while let Some(progress) = rx.recv().await {
                if output.send(progress).await.is_err() {
                    break;
                }
            }
        });
        Task::run(stream, Message::SentToKobo)
    }

    /// Write metadata edits into the files one after the other in the
    /// background. Each book reports a [`SaveProgress`].
    fn save_books(&mut self, edits: Vec<(Id, BookEdit)>) -> Task<Message> {
        if self.saving.is_some() || edits.is_empty() {
            return Task::none();
        }
        let total = edits.len();
        self.saving = Some((0, total));
        self.status = Some(match &edits[..] {
            [(_, edit)] => format!("Saving “{}”…", edit.title),
            _ => format!("Saving {total} books…"),
        });
        let db_path = self.paths.db.clone();
        let stream = iced::stream::channel(10, async move |mut output| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            std::thread::spawn(move || {
                let db = Db::open(&db_path).map_err(|e| e.to_string());
                let mut failed = 0;
                for (done, (id, edit)) in edits.into_iter().enumerate() {
                    let result = match &db {
                        Ok(db) => edit::save_book(db, id, &edit).map_err(|e| e.to_string()),
                        Err(e) => Err(e.clone()),
                    };
                    failed += usize::from(result.is_err());
                    let progress = SaveProgress {
                        id,
                        title: edit.title,
                        result,
                        done: done + 1,
                        total,
                        failed,
                    };
                    if tx.send(progress).is_err() {
                        break;
                    }
                }
            });
            while let Some(progress) = rx.recv().await {
                if output.send(progress).await.is_err() {
                    break;
                }
            }
        });
        Task::run(stream, Message::Saved)
    }

    fn save_config(&mut self) {
        let r = self.config.save(&self.paths.config);
        self.report(r);
    }

    fn start_scan(&mut self, library_id: Id) -> Task<Message> {
        // A scan reading files while they are rewritten and moved makes the
        // moves fail (and on SMB, files deleted while open linger): run it
        // once the save ends.
        if self.saving.is_some() {
            self.pending_rescan.insert(library_id);
            return Task::none();
        }
        self.run_scan(library_id, Vec::new())
    }

    /// Copy `files` into a library, then scan and organize it.
    fn start_import(&mut self, library_id: Id, files: Vec<PathBuf>) -> Task<Message> {
        if files.is_empty() {
            return Task::none();
        }
        if self.scanning.contains_key(&library_id) {
            self.status = Some("Wait for the scan of this library to end".into());
            return Task::none();
        }
        self.run_scan(library_id, files)
    }

    /// Scan a library in the background, after importing `files` into it if any.
    fn run_scan(&mut self, library_id: Id, files: Vec<PathBuf>) -> Task<Message> {
        if self.scanning.contains_key(&library_id) {
            self.pending_rescan.insert(library_id);
            return Task::none();
        }
        let Some(library) = self.libraries.iter().find(|l| l.id == library_id).cloned() else {
            return Task::none();
        };
        self.scanning.insert(library_id, ScanProgress::default());
        let db_path = self.paths.db.clone();
        let covers = self.paths.covers.clone();
        let stream = iced::stream::channel(100, async move |mut output| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            std::thread::spawn(move || {
                let result = Db::open(&db_path).and_then(|db| {
                    let on_event = |e| drop(tx.send(Ok(e)));
                    if files.is_empty() {
                        scan::scan_library(&db, &library, &covers, on_event)
                    } else {
                        import::import_files(&db, &library, &covers, &files, on_event)
                    }
                });
                if let Err(e) = result {
                    let _ = tx.send(Err(e.to_string()));
                }
            });
            while let Some(event) = rx.recv().await {
                if output.send(event).await.is_err() {
                    break;
                }
            }
        });
        Task::run(stream, move |e| Message::Scan(library_id, e))
    }

    fn set_scan_progress(&mut self, id: Id, phase: ScanPhase, done: usize, total: usize) {
        self.scanning
            .insert(id, ScanProgress { phase, done, total });
        self.refresh_libraries_screen();
    }

    fn scan_finished(&mut self, library_id: Id, summary: Option<ScanSummary>) -> Task<Message> {
        self.scanning.remove(&library_id);
        self.reload_libraries();
        let name = self
            .library_name(library_id)
            .unwrap_or("library")
            .to_owned();
        if let Some(s) = summary {
            if s.offline {
                self.status = Some(format!("{name}: folder not reachable, library kept as is"));
            } else if s.added + s.updated + s.removed > 0 || !s.failed.is_empty() {
                let mut msg = format!(
                    "{name}: {} added, {} updated, {} removed",
                    s.added, s.updated, s.removed
                );
                if !s.failed.is_empty() {
                    msg.push_str(&format!(", {} unreadable", s.failed.len()));
                    for (path, err) in &s.failed {
                        tracing::warn!("{}: {err}", path.display());
                    }
                }
                self.status = Some(msg);
            }
        }
        self.reload();
        if self.pending_rescan.remove(&library_id) {
            self.start_scan(library_id)
        } else {
            Task::none()
        }
    }

    /// Remember where the reader is in book `id`, and mark it as read at its end.
    fn save_reading(&mut self, id: Id, location: &str, fraction: f64) {
        let Ok(db) = &self.db else { return };
        let mut r = db.set_reading_position(id, location, fraction);
        if fraction >= FINISHED
            && let Some(book) = self.book.as_mut().filter(|b| b.id == id)
            && book.read_status != ReadStatus::Read
        {
            r = r.and_then(|()| db.set_read_status(id, ReadStatus::Read));
            book.read_status = ReadStatus::Read;
        }
        self.report(r);
    }

    /// Turn the page towards the right or the left of the screen.
    fn reader_turn(&mut self, right: bool) -> Task<Message> {
        let Some(reader) = &mut self.reader else {
            return Task::none();
        };
        match &mut reader.view {
            ReaderView::Web(controller) => crate::reader::web_turn(controller, right),
            ReaderView::Pages(viewer) => {
                let forward = right != viewer.rtl;
                let page = if forward {
                    viewer.current + 1
                } else {
                    viewer.current.saturating_sub(1)
                };
                if viewer.go_to(page) {
                    return self.pages_moved();
                }
            }
        }
        Task::none()
    }

    fn reader_seek(&mut self, fraction: f64) -> Task<Message> {
        let Some(reader) = &mut self.reader else {
            return Task::none();
        };
        reader.fraction = Some(fraction);
        match &mut reader.view {
            ReaderView::Web(controller) => crate::reader::web_go_to_fraction(controller, fraction),
            ReaderView::Pages(viewer) => {
                let last = viewer.count.saturating_sub(1);
                let page = (fraction * last as f64).round() as usize;
                if viewer.go_to(page) {
                    return self.pages_moved();
                }
                reader.fraction = Some(viewer.fraction());
            }
        }
        Task::none()
    }

    /// The page viewer shows another page: save it and decode the pages around.
    fn pages_moved(&mut self) -> Task<Message> {
        let Some(reader) = &mut self.reader else {
            return Task::none();
        };
        let ReaderView::Pages(viewer) = &mut reader.view else {
            return Task::none();
        };
        let id = reader.book_id;
        let (current, fraction) = (viewer.current, viewer.fraction());
        reader.fraction = Some(fraction);
        reader.label = Some(viewer.label());
        reader.error = None;
        let source = viewer.source.clone();
        let wanted = viewer.wanted();
        self.save_reading(id, &current.to_string(), fraction);
        let Some(source) = source else {
            return Task::none();
        };
        Task::batch(
            wanted
                .into_iter()
                .map(|i| load_page(id, Arc::clone(&source), i)),
        )
    }

    /// React to a message of the reader page.
    fn reader_event(&mut self, event: ReaderEvent) -> Task<Message> {
        let Some(reader) = &mut self.reader else {
            return Task::none();
        };
        let id = reader.book_id;
        match event {
            ReaderEvent::Ready => reader.error = None,
            ReaderEvent::Relocate {
                cfi,
                fraction,
                chapter,
            } => {
                reader.fraction = Some(fraction);
                reader.label = chapter;
                if let Some(cfi) = cfi {
                    self.save_reading(id, &cfi, fraction);
                }
            }
            ReaderEvent::Close => return self.navigate(Route::BookDetail(id)),
            ReaderEvent::Link { href } => {
                if crate::reader::is_web_link(&href) {
                    let r = launcher::open_link(&href);
                    self.report(r);
                }
            }
            ReaderEvent::Error { message } => reader.error = Some(message),
        }
        Task::none()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Launched => {
                crate::dock::set_icon(include_bytes!("../../../assets/logo.png"));
                crate::app_menu::install();
            }
            Message::Navigate(route) => return self.navigate(route),
            Message::Frame(now) => {
                let start = *self.anim_start.get_or_insert(now);
                let elapsed = now.saturating_duration_since(start).as_secs_f32();
                self.anim_elapsed = if elapsed >= ANIMATION_TOTAL {
                    f32::INFINITY
                } else {
                    elapsed
                };
            }
            Message::MenuToggle(open) => {
                self.menu_open = open;
                // The dropdown cannot be drawn over the native webview.
                if let Some(controller) = self.reader.as_ref().and_then(ReaderState::controller) {
                    controller.set_visible(!open);
                }
            }
            Message::Scrolled(viewport) => self.scroll_y = viewport.absolute_offset().y,
            Message::SearchChanged(s) => {
                self.search = s;
                self.search_generation += 1;
                let generation = self.search_generation;
                return Task::perform(tokio::time::sleep(Duration::from_millis(150)), move |_| {
                    Message::SearchDebounced(generation)
                });
            }
            Message::SearchDebounced(generation) => {
                if generation == self.search_generation {
                    let before = card_keys(&self.cards);
                    self.reload();
                    // New results cascade in like a screen that opens, and so does
                    // the screen that the search replaced or gives back.
                    let searching = self.searching();
                    let searched = std::mem::replace(&mut self.results_shown, searching);
                    if searched != self.results_shown || card_keys(&self.cards) != before {
                        self.anim_elapsed = 0.0;
                        self.anim_start = None;
                    }
                    return operation::scroll_to(
                        views::grid::GRID_ID,
                        AbsoluteOffset { x: 0.0, y: 0.0 },
                    );
                }
            }
            Message::PageBackgroundChanged(mode) => {
                self.config.page_background = mode;
                self.save_config();
            }
            Message::SortChanged(sort) => {
                self.config.sort = sort;
                self.save_config();
                self.reload();
            }
            Message::CardWidthChanged(w) => self.config.card_width = w,
            Message::CardWidthReleased => self.save_config(),

            Message::OpenBook(id) => {
                let Ok(db) = &self.db else {
                    return Task::none();
                };
                let r = db.book(id).and_then(|b| {
                    let reader = if self.config.reader_kind(b.format) == ReaderKind::Builtin {
                        if !b.path.exists() {
                            return Err(calibrs_core::Error::NotFound);
                        }
                        let last = db.reading_position(id)?;
                        Some(match b.format {
                            Format::Epub => (ReaderState::web(&b, last), None),
                            _ => {
                                let rtl =
                                    self.library_kind(b.library_id) == Some(LibraryKind::Manga);
                                let page = last.and_then(|(l, _)| l.parse().ok()).unwrap_or(0);
                                (ReaderState::pages(&b, rtl), Some((b.path.clone(), page)))
                            }
                        })
                    } else {
                        launcher::open_book(&b.path, &self.config)?;
                        None
                    };
                    if b.read_status == ReadStatus::Unread {
                        db.set_read_status(id, ReadStatus::Reading)?;
                    }
                    Ok(reader)
                });
                match self.report(r) {
                    Some(Some((reader, pages))) => {
                        let navigate = self.navigate(Route::Reader(id));
                        self.reader = Some(reader);
                        let open = match pages {
                            // Listing a big archive or parsing a PDF takes a moment.
                            Some((path, page)) => open_pages(id, path, page),
                            None => window::oldest().map(Message::ReaderWindow),
                        };
                        return Task::batch([navigate, open]);
                    }
                    _ => self.reload(),
                }
            }
            Message::ReaderWindow(window) => {
                if let Some(window) = window
                    && let Some(ReaderState {
                        view: ReaderView::Web(controller),
                        ..
                    }) = &mut self.reader
                {
                    return controller.create_task(window, Message::ReaderCreated);
                }
            }
            Message::ReaderCreated(result) => {
                if let Some(reader) = &mut self.reader
                    && let ReaderView::Web(controller) = &mut reader.view
                {
                    match result {
                        Ok(()) => controller.take_staged(),
                        Err(e) => reader.error = Some(format!("Cannot show the reader: {e}")),
                    }
                }
            }
            Message::ReaderIpc(message) => {
                if let Some(event) = ReaderEvent::parse(&message.body) {
                    return self.reader_event(event);
                }
            }
            Message::PagesOpened(id, page, result) => {
                if let Some(reader) = self.reader.as_mut().filter(|r| r.book_id == id)
                    && let ReaderView::Pages(viewer) = &mut reader.view
                {
                    match result {
                        Ok(source) if source.is_empty() => {
                            reader.error = Some("This book has no pages".into())
                        }
                        Ok(source) => {
                            viewer.opened(source, page);
                            return self.pages_moved();
                        }
                        Err(e) => reader.error = Some(format!("Cannot open this book: {e}")),
                    }
                }
            }
            Message::PageLoaded(id, index, result) => {
                if let Some(reader) = self.reader.as_mut().filter(|r| r.book_id == id)
                    && let ReaderView::Pages(viewer) = &mut reader.view
                {
                    let page = match result {
                        Ok(p) => Some(iced::widget::image::Handle::from_rgba(
                            p.width, p.height, p.rgba,
                        )),
                        Err(e) => {
                            if index == viewer.current {
                                reader.error = Some(format!("Cannot read page {}: {e}", index + 1));
                            }
                            None
                        }
                    };
                    viewer.loaded(index, page);
                }
            }
            Message::ReaderTurn(right) => return self.reader_turn(right),
            Message::ReaderSeek(fraction) => {
                if let Some(reader) = &mut self.reader {
                    reader.seeking = Some(fraction.into());
                }
            }
            Message::ReaderSeekReleased => {
                if let Some(fraction) = self.reader.as_mut().and_then(|r| r.seeking.take()) {
                    return self.reader_seek(fraction);
                }
            }
            Message::ReaderKey(event) => {
                if let Some(reader) = &self.reader
                    && let keyboard::Event::KeyPressed { key, modifiers, .. } = event
                    && !(modifiers.command() || modifiers.alt() || modifiers.control())
                {
                    use keyboard::key::Named;
                    // Page up / down and space go forward or back whatever the direction.
                    let rtl = matches!(&reader.view, ReaderView::Pages(v) if v.rtl);
                    match key {
                        keyboard::Key::Named(Named::ArrowLeft) => return self.reader_turn(false),
                        keyboard::Key::Named(Named::ArrowRight) => return self.reader_turn(true),
                        keyboard::Key::Named(Named::PageUp) => return self.reader_turn(rtl),
                        keyboard::Key::Named(Named::PageDown | Named::Space) => {
                            return self.reader_turn(!rtl);
                        }
                        keyboard::Key::Named(Named::Escape) => {
                            let id = reader.book_id;
                            return self.navigate(Route::BookDetail(id));
                        }
                        _ => {}
                    }
                }
            }
            Message::ReaderKindChanged(format, kind) => {
                self.config.set_reader_kind(format, kind);
                self.save_config();
            }
            Message::OpenDeviceBook(path) => {
                let r = launcher::open_book(&path, &self.config);
                self.report(r);
            }
            Message::RevealDeviceBook(path) => {
                let r = launcher::reveal(&path);
                self.report(r);
            }
            Message::RemoveDeviceBook(path) => {
                // Only ever delete files that live on a connected device.
                let mount = self
                    .devices
                    .iter()
                    .map(|d| d.mount.clone())
                    .find(|m| path.starts_with(m));
                let Some(mount) = mount else {
                    return Task::none();
                };
                match std::fs::remove_file(&path) {
                    Ok(()) => {
                        if let Some(books) = self.device_books.get_mut(&mount) {
                            books.retain(|b| b.path != path);
                        }
                        self.status = Some("Removed from the device".to_owned());
                        self.refresh_device_keys();
                        self.reload();
                    }
                    Err(e) => self.status = Some(format!("Error: {e}")),
                }
            }
            Message::RevealBook(id) => {
                if let Ok(db) = &self.db {
                    let r = db.book(id).and_then(|b| launcher::reveal(&b.path));
                    self.report(r);
                }
            }
            Message::SetReadStatus(id, status) => {
                if let Ok(db) = &self.db {
                    let r = db.set_read_status(id, status);
                    self.report(r);
                    self.reload();
                }
            }
            Message::SetSeriesRead(id, status) => {
                if let Ok(db) = &self.db {
                    let r = db.set_series_read_status(id, status);
                    self.report(r);
                    self.reload();
                }
            }

            Message::UpgradeBook(id) => return self.start_upgrade(vec![id]),
            Message::UpgradeSeries(id) => {
                let Ok(db) = &self.db else {
                    return Task::none();
                };
                let r = db.books(&BookQuery {
                    series_id: Some(id),
                    ..Default::default()
                });
                let Some(books) = self.report(r) else {
                    return Task::none();
                };
                let ids = books
                    .iter()
                    .filter(|b| b.format == Format::Epub)
                    .map(|b| b.id)
                    .collect();
                return self.start_upgrade(ids);
            }
            Message::ConvertBook(id) => return self.start_convert(vec![id]),
            Message::SendToKobo(id) | Message::ResendToKobo(id) => {
                let Ok(db) = &self.db else {
                    return Task::none();
                };
                let Some(book) = self.report(db.book(id)) else {
                    return Task::none();
                };
                let resend = matches!(message, Message::ResendToKobo(_));
                return self.request_send(book.title.clone(), vec![book], resend);
            }
            Message::SendSeriesToKobo(id) => {
                let Ok(db) = &self.db else {
                    return Task::none();
                };
                let r = db.series(id).and_then(|series| {
                    let books = db.books(&BookQuery {
                        series_id: Some(id),
                        ..Default::default()
                    })?;
                    Ok((series, books))
                });
                let Some((series, books)) = self.report(r) else {
                    return Task::none();
                };
                let books: Vec<Book> = books.into_iter().filter(|b| self.can_send(b)).collect();
                if books.is_empty() {
                    let label = self.devices.first().map_or("device", |d| d.kind.label());
                    self.status = Some(format!(
                        "Every book of “{}” is already on the {label}",
                        series.name
                    ));
                    return Task::none();
                }
                let title = match books.len() {
                    1 => format!("1 book of “{}”", series.name),
                    n => format!("{n} books of “{}”", series.name),
                };
                return self.request_send(title, books, false);
            }
            Message::SendDialogScreen(screen) => {
                if let Some(d) = &mut self.send_dialog {
                    d.select(screen);
                }
            }
            Message::SendDialogWidth(v) => {
                if let Some(d) = &mut self.send_dialog {
                    d.width = v;
                    d.resized();
                }
            }
            Message::SendDialogHeight(v) => {
                if let Some(d) = &mut self.send_dialog {
                    d.height = v;
                    d.resized();
                }
            }
            Message::SendDialogColor(color) => {
                if let Some(d) = &mut self.send_dialog {
                    d.color = color;
                }
            }
            Message::SendDialogCancel => self.send_dialog = None,
            Message::SendDialogConfirm => {
                let Some(profile) = self.send_dialog.as_ref().and_then(SendDialog::profile) else {
                    return Task::none();
                };
                let Some(dialog) = self.send_dialog.take() else {
                    return Task::none();
                };
                self.config
                    .kobo_comics
                    .insert(SendDialog::device_key(&dialog.device), profile.clone());
                self.save_config();
                return self.send(dialog.books, dialog.resend, dialog.device, Some(profile));
            }
            Message::SentToKobo(p) => {
                if let Err(e) = &p.result {
                    tracing::error!("sending “{}”: {e}", p.title);
                }
                self.status = Some(match (&p.result, p.total) {
                    (Ok(path), 1) => format!("Sent to {}", path.display()),
                    (Err(e), 1) => format!("Error: {e}"),
                    _ if p.done < p.total => {
                        format!("Sending to the Kobo… {}/{}", p.done, p.total)
                    }
                    _ => {
                        let sent = p.total - p.failed;
                        let s = if sent == 1 { "" } else { "s" };
                        let mut msg = format!("Sent {sent} book{s} to the Kobo");
                        if p.failed > 0 {
                            msg.push_str(&format!(", {} failed (see logs)", p.failed));
                        }
                        msg
                    }
                });
                // Re-read the device so the books get their "on Kobo" tag.
                if p.done == p.total
                    && let Some(d) = self.devices.first()
                    && self.loading_devices.insert(d.mount.clone())
                {
                    return self.load_device(d.mount.clone());
                }
            }
            Message::ConvertSeries(id) => {
                let Ok(db) = &self.db else {
                    return Task::none();
                };
                let r = db.books(&BookQuery {
                    series_id: Some(id),
                    ..Default::default()
                });
                let Some(books) = self.report(r) else {
                    return Task::none();
                };
                let ids = books
                    .iter()
                    .filter(|b| b.format == Format::Cbr)
                    .map(|b| b.id)
                    .collect();
                return self.start_convert(ids);
            }
            Message::CbrsConverted(results) => {
                self.upgrading = false;
                let converted = results.iter().filter(|r| matches!(r, Ok(true))).count();
                let failed = results.iter().filter(|r| r.is_err()).count();
                for e in results.iter().filter_map(|r| r.as_ref().err()) {
                    tracing::error!("converting to CBZ: {e}");
                }
                let mut msg = format!(
                    "Converted {converted} book{} to CBZ",
                    if converted == 1 { "" } else { "s" }
                );
                if failed > 0 {
                    msg.push_str(&format!(", {failed} failed (see logs)"));
                }
                self.status = Some(msg);
                self.reload();
            }
            Message::EpubsUpgraded(results) => {
                self.upgrading = false;
                let upgraded = results.iter().filter(|r| matches!(r, Ok(true))).count();
                let failed = results.iter().filter(|r| r.is_err()).count();
                for e in results.iter().filter_map(|r| r.as_ref().err()) {
                    tracing::error!("upgrading to EPUB 3: {e}");
                }
                let skipped = results.len() - upgraded - failed;
                let mut msg = format!(
                    "Upgraded {upgraded} book{} to EPUB 3",
                    if upgraded == 1 { "" } else { "s" }
                );
                if skipped > 0 {
                    msg.push_str(&format!(", {skipped} already EPUB 3"));
                }
                if failed > 0 {
                    msg.push_str(&format!(", {failed} failed (see logs)"));
                }
                self.status = Some(msg);
                self.reload();
            }

            Message::StartEdit => self.edit = self.book.as_ref().map(EditForm::from_book),
            Message::EditField(field, value) => {
                if let Some(form) = &mut self.edit {
                    *form.field_mut(field) = value;
                }
            }
            Message::SaveEdit => {
                if let (Some(form), Some(book)) = (&self.edit, &self.book) {
                    if form.title.trim().is_empty() {
                        self.status = Some("The title cannot be empty".into());
                        return Task::none();
                    }
                    let edits = vec![(book.id, form.to_edit())];
                    return self.save_books(edits);
                }
            }
            Message::CancelEdit => self.edit = None,
            Message::PickCover => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Choose a cover image")
                            .add_filter("Images", &["jpg", "jpeg", "png", "gif", "webp", "bmp"])
                            .pick_file()
                            .await
                            .map(|h| h.path().to_path_buf())
                    },
                    Message::CoverPicked,
                );
            }
            Message::CoverPicked(path) => {
                let (Some(path), Some(book)) = (path, &self.book) else {
                    return Task::none();
                };
                let id = book.id;
                let db_path = self.paths.db.clone();
                let covers = self.paths.covers.clone();
                let (tx, rx) = tokio::sync::oneshot::channel();
                std::thread::spawn(move || {
                    let result = std::fs::read(&path)
                        .map_err(calibrs_core::Error::from)
                        .and_then(|bytes| {
                            let db = Db::open(&db_path)?;
                            edit::set_cover(&db, id, &covers, &bytes).map(drop)
                        })
                        .map_err(|e| e.to_string());
                    let _ = tx.send(result);
                });
                return Task::perform(
                    async move { rx.await.unwrap_or_else(|e| Err(e.to_string())) },
                    Message::CoverSet,
                );
            }
            Message::CoverSet(result) => {
                self.status = Some(match result {
                    Ok(()) => "Cover updated".into(),
                    Err(e) => {
                        tracing::error!("setting cover: {e}");
                        format!("Could not update the cover: {e}")
                    }
                });
                self.reload();
            }

            Message::TableEdit(id, field, value) => self.table.edit(id, field, value),
            Message::TableKey(event) => {
                use crate::table::Step;
                use keyboard::key::Named;
                if let keyboard::Event::KeyPressed { key, modifiers, .. } = event
                    && self.table.fill.is_none()
                    && !(modifiers.command() || modifiers.alt() || modifiers.control())
                {
                    let step = match key {
                        keyboard::Key::Named(Named::ArrowUp) => Step::Up,
                        keyboard::Key::Named(Named::ArrowDown) => Step::Down,
                        keyboard::Key::Named(Named::Tab) if modifiers.shift() => Step::Previous,
                        keyboard::Key::Named(Named::Tab) => Step::Next,
                        _ => return Task::none(),
                    };
                    return iced::advanced::widget::operate(views::table::probe())
                        .map(move |probe| Message::TableMove(step, probe));
                }
            }
            Message::TableMove(step, probe) => {
                let (Some(focused), Some((height, scroll_y))) = (probe.focused, probe.viewport)
                else {
                    return Task::none();
                };
                let t = &self.table;
                let built = crate::table::window(height, scroll_y, t.books.len());
                let Some(from) = t.locate(&focused, built.first, built.last) else {
                    return Task::none();
                };
                let Some((row, column)) = t.neighbour(from, step) else {
                    return Task::none();
                };
                let target = crate::table::cell_id(t.books[row].id, column);
                let mut tasks = Vec::new();
                if let Some(y) = crate::table::scroll_to_row(row, scroll_y, height) {
                    tasks.push(operation::scroll_to(
                        views::table::TABLE_ID,
                        AbsoluteOffset { x: 0.0, y },
                    ));
                }
                tasks.push(operation::focus(target.clone()));
                tasks.push(operation::select_all(target));
                return Task::batch(tasks);
            }
            Message::TableSort(column) => self.table.sort_by(column),
            Message::TableColumnsMenu(open) => self.table.columns_open = open,
            Message::TableToggleColumn(column) => {
                self.table.toggle_column(column);
                self.config.table_columns = self.table.visible_keys();
                self.save_config();
            }
            Message::TableFillOpen(column) => {
                self.table.open_fill(column);
                let id = views::table::FILL_INPUT_ID;
                return operation::focus(id).chain(operation::select_all(id));
            }
            Message::TableFillInput(value) => {
                if let Some(fill) = &mut self.table.fill {
                    fill.value = value;
                }
            }
            Message::TableFillMode(mode) => {
                if let Some(fill) = &mut self.table.fill
                    && fill.mode != mode
                {
                    fill.mode = mode;
                    // The first input of the new mode is a new widget.
                    let id = views::table::FILL_INPUT_ID;
                    return operation::focus(id).chain(operation::select_all(id));
                }
            }
            Message::TableFillFind(find) => {
                if let Some(fill) = &mut self.table.fill {
                    fill.find = find;
                }
            }
            Message::TableFillReplace(replace) => {
                if let Some(fill) = &mut self.table.fill {
                    fill.replace = replace;
                }
            }
            Message::TableFillPattern(pattern) => {
                if let Some(fill) = &mut self.table.fill {
                    fill.pattern = pattern;
                }
            }
            Message::TableFillApply => {
                // Enter keeps the dialog open while a find and replace or a
                // pattern changes nothing.
                let set = self
                    .table
                    .fill
                    .as_ref()
                    .is_some_and(|f| f.mode == crate::table::FillMode::Set);
                if set || self.table.fill_preview(0).is_some_and(|p| p.changed > 0) {
                    self.table.apply_fill();
                }
            }
            Message::TableFillCancel => self.table.fill = None,
            Message::TableDiscard => self.table.discard(),
            Message::TableSave => {
                let edits = match self.table.pending_edits() {
                    Ok(edits) if edits.is_empty() => return Task::none(),
                    Ok(edits) => edits,
                    Err(msg) => {
                        self.status = Some(msg);
                        return Task::none();
                    }
                };
                return self.save_books(edits);
            }
            Message::Saved(p) => {
                match &p.result {
                    Ok(()) => {
                        self.table.drafts.remove(&p.id);
                        if self.book.as_ref().is_some_and(|b| b.id == p.id) {
                            self.edit = None;
                        }
                    }
                    Err(e) => tracing::error!("saving book {} (“{}”): {e}", p.id, p.title),
                }
                if p.done < p.total {
                    self.saving = Some((p.done, p.total));
                    self.status = Some(format!("Saving… {}/{} (“{}”)", p.done, p.total, p.title));
                    return Task::none();
                }
                self.saving = None;
                let saved = p.total - p.failed;
                self.status = Some(match (&p.result, p.total) {
                    (Err(e), 1) => format!("Error: {e}"),
                    _ if p.failed == 0 => {
                        format!("Saved {saved} book{}", if saved == 1 { "" } else { "s" })
                    }
                    _ => format!(
                        "Saved {saved}, {} failed (kept as pending edits, see logs)",
                        p.failed
                    ),
                });
                self.reload();
                let pending: Vec<Id> = self
                    .pending_rescan
                    .iter()
                    .copied()
                    .filter(|id| !self.scanning.contains_key(id))
                    .collect();
                return Task::batch(pending.into_iter().map(|id| {
                    self.pending_rescan.remove(&id);
                    self.start_scan(id)
                }));
            }

            Message::NewLibraryName(name) => {
                self.new_library.name = name;
                self.new_library.refresh_card();
            }
            Message::NewLibraryKind(kind) => {
                self.new_library.kind = kind;
                self.new_library.refresh_card();
            }
            Message::PickFolder => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Choose a library folder")
                            .pick_folder()
                            .await
                            .map(|h| h.path().to_path_buf())
                    },
                    Message::FolderPicked,
                );
            }
            Message::FolderPicked(path) => {
                let Some(path) = path else {
                    return Task::none();
                };
                let folder_name = |p: &std::path::Path| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                };
                let form = &mut self.new_library;
                // Follow the folder unless the name was typed.
                let typed = !form.name.trim().is_empty()
                    && form.path.as_deref().map(folder_name) != Some(form.name.clone());
                if !typed {
                    form.name = folder_name(&path);
                }
                form.path = Some(path.clone());
                form.preview = None;
                form.refresh_card();
                let covers = self.paths.covers.clone();
                let (tx, rx) = tokio::sync::oneshot::channel();
                let folder = path.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(scan::preview_folder(&folder, &covers, 3));
                });
                return Task::perform(async move { rx.await.unwrap_or_default() }, move |p| {
                    Message::FolderPreviewed(path, p)
                });
            }
            Message::FolderPreviewed(path, preview) => {
                let form = &mut self.new_library;
                // A preview of a folder that was replaced in the meantime is dropped.
                if form.path.as_ref() == Some(&path) {
                    form.preview = Some(preview);
                    form.refresh_card();
                }
            }
            Message::AddLibrary => {
                let form = std::mem::take(&mut self.new_library);
                if let (Ok(db), Some(path)) = (&self.db, &form.path) {
                    let name = if form.name.trim().is_empty() {
                        "Library"
                    } else {
                        form.name.trim()
                    };
                    let r = db.add_library(name, path, form.kind);
                    match self.report(r) {
                        Some(id) => {
                            self.reload_libraries();
                            self.status = Some(format!("Scanning {name}…"));
                            let scan = self.start_scan(id);
                            return Task::batch([scan, self.navigate(Route::Kind(form.kind))]);
                        }
                        None => self.new_library = form,
                    }
                }
            }
            Message::RemoveLibrary(id) => {
                self.confirm_remove = None;
                if let Ok(db) = &self.db {
                    let r = db.remove_library(id);
                    self.report(r);
                    self.reload_libraries();
                    // The last one gone, the Add library form is shown instead.
                    let route = if self.libraries.is_empty() {
                        Route::AddLibrary
                    } else {
                        Route::Libraries
                    };
                    return self.navigate(route);
                }
            }
            Message::ConfirmRemove(id) => self.confirm_remove = id,
            Message::Rescan(id) => return self.start_scan(id),
            Message::PickImport(id) => {
                let title = match self.library_name(id) {
                    Some(name) => format!("Import into {name}"),
                    None => "Import files".to_owned(),
                };
                return Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .set_title(title)
                            .add_filter("Books", &["epub", "cbz", "cbr", "pdf", "zip", "rar"])
                            .pick_files()
                            .await
                            .unwrap_or_default()
                            .into_iter()
                            .map(|h| h.path().to_path_buf())
                            .collect()
                    },
                    move |files| Message::ImportPicked(id, files),
                );
            }
            Message::ImportPicked(id, files) => return self.start_import(id, files),
            Message::LibraryFormatChanged(id, format) => {
                if let Ok(db) = &self.db {
                    let r = db.set_library_format(id, Some(&format));
                    if self.report(r).is_some() {
                        self.reload_libraries();
                    }
                }
            }
            Message::SetLibraryHidden(id, hidden) => {
                if let Ok(db) = &self.db {
                    let r = db.set_library_hidden(id, hidden);
                    if self.report(r).is_some() {
                        self.reload_libraries();
                        self.reload();
                    }
                }
            }
            Message::OrganizePreset(id, format) => {
                self.organize_custom = false;
                return self.update(Message::LibraryFormatChanged(
                    id,
                    format.unwrap_or_default().to_owned(),
                ));
            }
            Message::OrganizeCustom => self.organize_custom = true,
            Message::OpenLink(url) => {
                let r = launcher::open_link(&url);
                self.report(r);
            }
            Message::RevealLibrary(id) => {
                if let Some(lib) = self.libraries.iter().find(|l| l.id == id) {
                    let r = launcher::reveal(&lib.root_path);
                    self.report(r);
                }
            }
            Message::OrganizeLibrary(id) => {
                if self.upgrading {
                    return Task::none();
                }
                self.upgrading = true;
                self.status = Some("Organizing files…".into());
                let db_path = self.paths.db.clone();
                let (tx, rx) = tokio::sync::oneshot::channel();
                std::thread::spawn(move || {
                    let r = Db::open(&db_path)
                        .and_then(|db| edit::organize_library(&db, id))
                        .map(|rs| {
                            let moved = rs.iter().filter(|(_, r)| matches!(r, Ok(true))).count();
                            let failed = rs.iter().filter(|(_, r)| r.is_err()).count();
                            (moved, failed)
                        })
                        .map_err(|e| e.to_string());
                    let _ = tx.send(r);
                });
                return Task::perform(
                    async move { rx.await.unwrap_or(Err("cancelled".into())) },
                    Message::LibraryOrganized,
                );
            }
            Message::LibraryOrganized(result) => {
                self.upgrading = false;
                self.status = Some(match result {
                    Ok((moved, 0)) => format!("Moved {moved} file(s)"),
                    Ok((moved, failed)) => {
                        format!("Moved {moved} file(s), {failed} skipped (name taken or error)")
                    }
                    Err(e) => e,
                });
                self.reload();
            }
            Message::RescanAll => {
                let ids: Vec<Id> = self.libraries.iter().map(|l| l.id).collect();
                return Task::batch(
                    ids.into_iter()
                        .map(|id| self.start_scan(id))
                        .collect::<Vec<_>>(),
                );
            }
            Message::Scan(id, event) => match event {
                Ok(ScanEvent::Started { total, .. }) => {
                    self.set_scan_progress(id, ScanPhase::Reading, 0, total);
                }
                Ok(ScanEvent::Progress { done, total, .. }) => {
                    self.set_scan_progress(id, ScanPhase::Reading, done, total);
                }
                Ok(ScanEvent::Copying {
                    done, total, name, ..
                }) => {
                    self.set_scan_progress(id, ScanPhase::Copying(name), done, total);
                }
                Ok(ScanEvent::Organizing { done, total, .. }) => {
                    self.set_scan_progress(id, ScanPhase::Organizing, done, total);
                }
                Ok(ScanEvent::Finished(summary)) => return self.scan_finished(id, Some(summary)),
                Err(e) => {
                    self.status = Some(format!("Scan failed: {e}"));
                    return self.scan_finished(id, None);
                }
            },
            Message::FsChanged(id) => return self.start_scan(id),
            Message::ReaderChanged(format, command) => {
                if command.trim().is_empty() {
                    self.config.readers.remove(format.as_str());
                } else {
                    self.config
                        .readers
                        .insert(format.as_str().to_owned(), command);
                }
                self.save_config();
            }
            Message::ToggleWatch(on) => {
                self.config.watch = on;
                self.save_config();
            }
            Message::ToggleProposeCbz(on) => {
                self.config.propose_cbz = on;
                self.save_config();
                self.reload();
            }
            Message::ToggleProposeEpub3(on) => {
                self.config.propose_epub3 = on;
                self.save_config();
                self.reload();
            }
            Message::DevicesChanged(devices) => {
                self.devices = devices;
                let before = self.device_books.len();
                let connected: Vec<PathBuf> =
                    self.devices.iter().map(|d| d.mount.clone()).collect();
                self.device_books.retain(|m, _| connected.contains(m));
                if self
                    .send_dialog
                    .as_ref()
                    .is_some_and(|d| !connected.contains(&d.device.mount))
                {
                    self.send_dialog = None;
                }
                let mut tasks = Vec::new();
                for m in connected {
                    if !self.device_books.contains_key(&m) && self.loading_devices.insert(m.clone())
                    {
                        tasks.push(self.load_device(m));
                    }
                }
                if self.device_books.len() != before {
                    self.refresh_device_keys();
                    self.reload();
                }
                // The device being browsed was unplugged.
                if let Route::Device(mount) = &self.route
                    && !self.devices.iter().any(|d| &d.mount == mount)
                {
                    tasks.push(self.navigate(Route::Home));
                }
                return Task::batch(tasks);
            }
            Message::DeviceBooksLoaded(mount, books) => {
                self.loading_devices.remove(&mount);
                if self.devices.iter().any(|d| d.mount == mount) {
                    self.device_books.insert(mount.clone(), books);
                    self.refresh_device_keys();
                    self.reload();
                    return Task::batch([self.sync_kobo(&mount), self.write_kobo_series(&mount)]);
                }
            }
            Message::ToggleKoboSync(on) => {
                self.config.kobo_sync_progress = on;
                self.save_config();
                let mounts: Vec<PathBuf> = self.devices.iter().map(|d| d.mount.clone()).collect();
                return Task::batch(mounts.iter().map(|m| self.sync_kobo(m)));
            }
            Message::KoboSynced(result) => match result {
                Ok(0) => {}
                Ok(n) => {
                    let s = if n == 1 { "" } else { "s" };
                    self.status = Some(format!(
                        "Reading progress of {n} book{s} imported from the Kobo"
                    ));
                    self.reload();
                }
                Err(e) => {
                    tracing::warn!("Kobo progress: {e}");
                    self.status = Some(format!("Could not read the Kobo's reading progress: {e}"));
                }
            },
            Message::ToggleKoboSeries(on) => {
                self.config.kobo_sync_series = on;
                self.save_config();
                let mounts: Vec<PathBuf> = self.devices.iter().map(|d| d.mount.clone()).collect();
                return Task::batch(mounts.iter().map(|m| self.write_kobo_series(m)));
            }
            Message::KoboSeriesWritten(result) => match result {
                Ok(0) => {}
                Ok(n) => {
                    let s = if n == 1 { "" } else { "s" };
                    self.status = Some(format!("Series of {n} book{s} written to the Kobo"));
                }
                Err(e) => {
                    tracing::warn!("Kobo series: {e}");
                    self.status = Some(format!("Could not write the series to the Kobo: {e}"));
                }
            },
            Message::HoverBook(path) => {
                self.hovered = Some(path);
                self.hover_generation += 1;
                // Wait for the cursor to rest: sweeping over the grid loads nothing.
                let generation = self.hover_generation;
                return Task::perform(tokio::time::sleep(HOVER_DELAY), move |_| {
                    Message::HoverSettled(generation)
                });
            }
            // Entering the next card may be reported before leaving this one.
            Message::UnhoverBook(path) => {
                if self.hovered.as_ref() == Some(&path) {
                    self.hovered = None;
                }
            }
            Message::HoverSettled(generation) => {
                if let (true, Some(path)) =
                    (generation == self.hover_generation, self.hovered.clone())
                {
                    let task = self.request_backdrop(path.clone());
                    if self.loading_backdrops.contains(&path) {
                        return task;
                    }
                    self.hover_backdrop = Some(path);
                }
            }
            Message::BackdropLoaded(path, pages) => {
                self.loading_backdrops.remove(&path);
                if self.backdrops.len() >= BACKDROP_CACHE {
                    self.backdrops.remove(0);
                }
                self.backdrops.push((path.clone(), pages));
                if self.hovered.as_ref() == Some(&path) {
                    self.hover_backdrop = Some(path);
                }
            }
            Message::DismissStatus => self.status = None,
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            Subscription::run(device_stream),
            Subscription::run(crate::app_menu::settings_requests)
                .map(|()| Message::Navigate(Route::Settings)),
            Subscription::run(crate::app_menu::about_requests)
                .map(|()| Message::Navigate(Route::About)),
        ];
        if self.anim_elapsed.is_finite() {
            subscriptions.push(iced::window::frames().map(Message::Frame));
        }
        if let Some(reader) = &self.reader {
            // Must stay in the set while the reader lives: its receiver can be taken once.
            if let Some(controller) = reader.controller() {
                subscriptions.push(controller.ipc_subscription().map(Message::ReaderIpc));
            }
            // Keys pressed while the focus is outside the webview.
            subscriptions.push(keyboard::listen().map(Message::ReaderKey));
        }
        if matches!(self.route, Route::Table(_)) {
            // Keys the focused cell leaves alone: up, down and tab.
            subscriptions.push(keyboard::listen().map(Message::TableKey));
        }
        if self.config.watch && !self.libraries.is_empty() {
            let roots: Vec<(Id, PathBuf)> = self
                .libraries
                .iter()
                .map(|l| (l.id, l.root_path.clone()))
                .collect();
            subscriptions.push(Subscription::run_with(roots, watch_stream));
        }
        Subscription::batch(subscriptions)
    }
}

/// Height pages of comics and PDFs are decoded at, at most (enough for a large screen).
const PAGE_HEIGHT: u32 = 2400;

/// List the pages of a comic or PDF in the background, then show `page`.
fn open_pages(id: Id, path: PathBuf, page: usize) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || PageSource::open(&path).map(Arc::new))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()))
        },
        move |r| Message::PagesOpened(id, page, r),
    )
}

/// Decode one page of a comic or PDF in the background.
fn load_page(id: Id, source: Arc<PageSource>, index: usize) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || source.page(index, PAGE_HEIGHT))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()))
        },
        move |r| Message::PageLoaded(id, index, r),
    )
}

/// Share of a book from which the built-in reader marks it as read.
const FINISHED: f64 = 0.99;
/// Number of pages shown behind a book (they drift slowly: a few minutes' worth).
const BACKDROP_PAGES: usize = 6;
/// Books whose backdrop is kept in memory.
const BACKDROP_CACHE: usize = 8;
/// How long the cursor rests on a card before its pages are shown behind the grid.
const HOVER_DELAY: Duration = Duration::from_millis(200);

/// Read and blur a few pages of a book in the background.
fn load_backdrop(path: PathBuf) -> Task<Message> {
    let key = path.clone();
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                calibrs_core::pages::previews(&path, BACKDROP_PAGES).unwrap_or_else(|e| {
                    tracing::debug!("no backdrop for {}: {e}", path.display());
                    Vec::new()
                })
            })
            .await
            .unwrap_or_default()
        },
        move |previews| {
            let pages = previews
                .into_iter()
                .map(|p| Page {
                    size: iced::Size::new(p.width as f32, p.height as f32),
                    handle: iced::widget::image::Handle::from_rgba(p.width, p.height, p.rgba),
                })
                .collect();
            Message::BackdropLoaded(key, pages)
        },
    )
}

/// Poll the mounted volumes and report when the set of connected devices changes.
/// Books are counted once per device, when it appears.
fn device_stream() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(10, async move |mut output| {
        let mut known: Vec<Device> = Vec::new();
        let mut first = true;
        loop {
            let previous = known.clone();
            let current = tokio::task::spawn_blocking(move || {
                let mut devices = device::detect();
                for d in &mut devices {
                    d.book_count = previous
                        .iter()
                        .find(|p| p.mount == d.mount)
                        .and_then(|p| p.book_count)
                        .or_else(|| Some(device::count_books(&d.mount)));
                }
                devices
            })
            .await
            .unwrap_or_default();
            if current != known || first {
                first = false;
                known = current.clone();
                if output.send(Message::DevicesChanged(current)).await.is_err() {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    })
}

// `Subscription::run_with` hands us `&D` with `D = Vec<_>`.
#[allow(clippy::ptr_arg)]
fn watch_stream(roots: &Vec<(Id, PathBuf)>) -> impl iced::futures::Stream<Item = Message> + use<> {
    let roots = roots.clone();
    iced::stream::channel(10, async move |mut output| {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let _watcher = match scan::watcher::watch(roots, move |id| {
            let _ = tx.send(id);
        }) {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!("file watching disabled: {e}");
                return;
            }
        };
        while let Some(id) = rx.recv().await {
            if output.send(Message::FsChanged(id)).await.is_err() {
                break;
            }
        }
    })
}

pub fn series_card(
    s: Series,
    (propose_epub3, propose_cbz): (bool, bool),
    device_label: Option<&str>,
) -> Card {
    let count = if s.book_count == 1 {
        "1 book".to_owned()
    } else {
        format!("{} books", s.book_count)
    };
    let subtitle = match &s.authors[..] {
        [] => count,
        [a] => format!("{a} · {count}"),
        [a, b] => format!("{a}, {b} · {count}"),
        [a, b, rest @ ..] => format!("{a}, {b} +{} · {count}", rest.len()),
    };
    let all_read = s.book_count > 0 && s.read_count == s.book_count;
    let mut menu = vec![
        (
            "Open".to_owned(),
            Message::Navigate(Route::SeriesDetail(s.id)),
        ),
        if all_read {
            (
                "Mark all as unread".to_owned(),
                Message::SetSeriesRead(s.id, ReadStatus::Unread),
            )
        } else {
            (
                "Mark all as read".to_owned(),
                Message::SetSeriesRead(s.id, ReadStatus::Read),
            )
        },
    ];
    if propose_epub3 && s.upgradable_count > 0 {
        menu.push(("Upgrade to EPUB 3".to_owned(), Message::UpgradeSeries(s.id)));
    }
    if propose_cbz && s.convertible_count > 0 {
        menu.push(("Convert to CBZ".to_owned(), Message::ConvertSeries(s.id)));
    }
    if let Some(label) = device_label {
        menu.push((
            format!("Send series to {label}"),
            Message::SendSeriesToKobo(s.id),
        ));
    }
    Card {
        on_device: None,
        progress: (s.book_count > 0).then(|| s.read_count as f32 / s.book_count as f32),
        read: all_read,
        title: s.name,
        subtitle: Some(subtitle),
        cover: s.cover_path,
        badge: None,
        pill: None,
        on_press: Message::Navigate(Route::SeriesDetail(s.id)),
        on_open: None,
        pile: Some(Vec::new()),
        pages: None,
        icon: None,
        menu,
    }
}

/// Scan progress, a missing folder, or the type of the library.
pub fn library_status(lib: &Library, scanning: Option<&ScanProgress>) -> String {
    match (scanning, lib.root_path.is_dir()) {
        (Some(p), _) => match p.phase {
            ScanPhase::Listing => "scanning…".into(),
            ScanPhase::Copying(_) => format!("importing {}/{}", p.done + 1, p.total),
            ScanPhase::Reading => format!("scanning {}/{}", p.done, p.total),
            ScanPhase::Organizing => "organizing…".into(),
        },
        (None, false) => "folder not found".into(),
        (None, true) if lib.hidden => format!("{} · hidden", lib.kind.label()),
        (None, true) => lib.kind.label().to_owned(),
    }
}

/// Context menu entry hiding the library from the combined views, or showing it again.
fn visibility_entry(lib: &Library) -> (String, Message) {
    if lib.hidden {
        ("Show".to_owned(), Message::SetLibraryHidden(lib.id, false))
    } else {
        ("Hide".to_owned(), Message::SetLibraryHidden(lib.id, true))
    }
}

/// Pile of a library folder on the Libraries screen.
fn library_pile(lib: &Library, status: String, covers: Vec<PathBuf>) -> Card {
    let settings = Message::Navigate(Route::LibrarySettings(lib.id));
    Card {
        title: lib.name.clone(),
        subtitle: Some(lib.root_path.display().to_string()),
        cover: covers.first().cloned(),
        badge: Some(status),
        pill: None,
        on_device: None,
        progress: None,
        read: false,
        on_press: settings.clone(),
        on_open: None,
        pile: Some(covers.into_iter().skip(1).collect()),
        pages: None,
        icon: None,
        menu: vec![
            ("Settings".to_owned(), settings),
            ("Import files…".to_owned(), Message::PickImport(lib.id)),
            ("Rescan".to_owned(), Message::Rescan(lib.id)),
            visibility_entry(lib),
        ],
    }
}

/// Last card of the Libraries screen.
fn add_library_card() -> Card {
    Card {
        title: "Add a library".to_owned(),
        subtitle: Some("EPUB, CBZ, CBR or PDF folder".to_owned()),
        cover: None,
        badge: None,
        pill: None,
        on_device: None,
        progress: None,
        read: false,
        on_press: Message::Navigate(Route::AddLibrary),
        on_open: None,
        pile: None,
        pages: None,
        icon: Some("+".to_owned()),
        menu: Vec::new(),
    }
}

/// Home pile of a library type.
fn kind_pile(kind: LibraryKind, count: i64, covers: Vec<PathBuf>) -> Card {
    Card {
        title: kind.label().to_owned(),
        subtitle: Some(books_count(count)),
        cover: covers.first().cloned(),
        badge: None,
        pill: None,
        on_device: None,
        progress: None,
        read: false,
        on_press: Message::Navigate(Route::Kind(kind)),
        on_open: None,
        pile: Some(covers.into_iter().skip(1).collect()),
        pages: None,
        icon: None,
        menu: Vec::new(),
    }
}

/// Home pile of a connected device.
fn device_pile(dev: &Device, count: Option<usize>) -> Card {
    Card {
        title: dev.kind.label().to_owned(),
        subtitle: Some(count.map_or_else(|| "Reading…".to_owned(), |n| books_count(n as i64))),
        cover: None,
        badge: None,
        pill: None,
        on_device: None,
        progress: None,
        read: false,
        on_press: Message::Navigate(Route::Device(dev.mount.clone())),
        on_open: None,
        pile: Some(Vec::new()),
        pages: None,
        icon: None,
        menu: Vec::new(),
    }
}

fn books_count(n: i64) -> String {
    if n == 1 {
        "1 book".to_owned()
    } else {
        format!("{n} books")
    }
}

/// What tells the cards of a screen apart, to know whether a search changed them.
fn card_keys(cards: &[Card]) -> Vec<(String, Option<String>, Option<PathBuf>)> {
    cards
        .iter()
        .map(|c| (c.title.clone(), c.subtitle.clone(), c.cover.clone()))
        .collect()
}

/// Cards for the books on the device being browsed, filtered and sorted
/// like a library listing.
pub fn device_cards(books: Option<&Vec<DeviceBook>>, search: &str, sort: SortBy) -> Vec<Card> {
    let needle = search.trim().to_lowercase();
    let mut books: Vec<&DeviceBook> = books
        .into_iter()
        .flatten()
        .filter(|b| {
            needle.is_empty()
                || b.title.to_lowercase().contains(&needle)
                || b.authors.iter().any(|a| a.to_lowercase().contains(&needle))
        })
        .collect();
    match sort {
        SortBy::Title => {}
        SortBy::RecentlyAdded => books.sort_by_key(|b| std::cmp::Reverse(b.mtime)),
        SortBy::Author => books.sort_by(|a, b| {
            natord::compare_ignore_case(&a.authors.join(", "), &b.authors.join(", "))
        }),
    }
    books.into_iter().map(device_card).collect()
}

pub fn device_card(b: &DeviceBook) -> Card {
    Card {
        title: b.title.clone(),
        subtitle: (!b.authors.is_empty()).then(|| b.authors.join(", ")),
        cover: b.cover.clone(),
        badge: None,
        pill: None,
        on_device: None,
        progress: None,
        read: false,
        on_press: Message::OpenDeviceBook(b.path.clone()),
        on_open: Some(Message::OpenDeviceBook(b.path.clone())),
        pile: None,
        pages: Some(b.path.clone()),
        icon: None,
        menu: vec![
            (
                "▶  Read".to_owned(),
                Message::OpenDeviceBook(b.path.clone()),
            ),
            (
                "Show in folder".to_owned(),
                Message::RevealDeviceBook(b.path.clone()),
            ),
            (
                "Remove from device".to_owned(),
                Message::RemoveDeviceBook(b.path.clone()),
            ),
        ],
    }
}

/// Library book card, tagged when the same book is already on a device.
/// Formats that can be sent to a Kobo: EPUBs and comics are converted to KEPUB.
fn is_sendable(format: Format) -> bool {
    matches!(format, Format::Epub | Format::Cbz | Format::Cbr)
}

fn tagged_book_card(
    b: Book,
    propose: (bool, bool),
    device_keys: &HashSet<String>,
    device_label: Option<&str>,
) -> Card {
    let on_device = device_keys.contains(&device::match_key(&b.title, &b.authors));
    let sendable = is_sendable(b.format);
    let id = b.id;
    let mut card = book_card(b, propose);
    if on_device {
        card.on_device = device_label.map(str::to_owned);
    }
    if let (true, Some(label)) = (sendable, device_label) {
        let at = card.menu.len().saturating_sub(1);
        let item = if on_device {
            (format!("Resend to {label}"), Message::ResendToKobo(id))
        } else {
            (format!("Send to {label}"), Message::SendToKobo(id))
        };
        card.menu.insert(at, item);
    }
    card
}

pub fn book_card(b: Book, (propose_epub3, propose_cbz): (bool, bool)) -> Card {
    let subtitle = if b.authors.is_empty() {
        b.series_name.clone()
    } else {
        Some(b.authors.join(", "))
    };
    let read = b.read_status == ReadStatus::Read;
    let mut menu = vec![
        ("▶  Read".to_owned(), Message::OpenBook(b.id)),
        if read {
            (
                "Mark as unread".to_owned(),
                Message::SetReadStatus(b.id, ReadStatus::Unread),
            )
        } else {
            (
                "Mark as read".to_owned(),
                Message::SetReadStatus(b.id, ReadStatus::Read),
            )
        },
    ];
    if b.read_status != ReadStatus::Reading {
        menu.push((
            "Mark as in progress".to_owned(),
            Message::SetReadStatus(b.id, ReadStatus::Reading),
        ));
    }
    menu.push((
        "Details".to_owned(),
        Message::Navigate(Route::BookDetail(b.id)),
    ));
    if let Some(series_id) = b.series_id {
        menu.push((
            "Go to series".to_owned(),
            Message::Navigate(Route::SeriesDetail(series_id)),
        ));
    }
    let upgradable = propose_epub3 && b.epub_upgradable();
    if upgradable {
        menu.push(("Upgrade to EPUB 3".to_owned(), Message::UpgradeBook(b.id)));
    }
    let convertible = propose_cbz && b.format == Format::Cbr;
    if convertible {
        menu.push(("Convert to CBZ".to_owned(), Message::ConvertBook(b.id)));
    }
    menu.push(("Show in folder".to_owned(), Message::RevealBook(b.id)));
    Card {
        badge: b.number_label(),
        pill: if upgradable {
            Some("epub v2".to_owned())
        } else {
            convertible.then(|| "cbr".to_owned())
        },
        on_device: None,
        read,
        progress: b
            .progress
            .filter(|_| b.read_status == ReadStatus::Reading)
            .map(|p| p as f32),
        title: b.title,
        subtitle,
        cover: b.cover_path,
        on_press: Message::Navigate(Route::BookDetail(b.id)),
        on_open: Some(Message::OpenBook(b.id)),
        pile: None,
        pages: Some(b.path),
        icon: None,
        menu,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(status: ReadStatus) -> Book {
        Book {
            id: 7,
            library_id: 1,
            series_id: None,
            series_name: None,
            path: PathBuf::from("/b.epub"),
            format: Format::Epub,
            size: 0,
            mtime: 0,
            title: "B".into(),
            authors: vec![],
            series_index: None,
            volume: None,
            chapter: None,
            description: None,
            language: None,
            publisher: None,
            published_at: None,
            page_count: None,
            cover_path: None,
            read_status: status,
            added_at: 0,
            meta_locked: false,
            epub_version: Some("2.0".into()),
            progress: None,
        }
    }

    fn kobo(model: Option<&'static KoboModel>) -> Device {
        Device {
            kind: device::DeviceKind::Kobo,
            mount: PathBuf::from("/Volumes/KOBOeReader"),
            book_count: None,
            serial: Some("N1".into()),
            model,
        }
    }

    #[test]
    fn send_dialog_starts_from_the_connected_model_then_the_saved_settings() {
        let colour = KoboModel::by_name("Kobo Libra Colour");
        let d = SendDialog::new(
            String::new(),
            vec![book(ReadStatus::Unread)],
            false,
            kobo(colour),
            None,
        );
        assert_eq!(d.screen, ScreenChoice::Model(colour.unwrap()));
        assert_eq!(
            (d.width.as_str(), d.height.as_str(), d.color),
            ("1264", "1680", true)
        );

        let d = SendDialog::new(
            String::new(),
            vec![book(ReadStatus::Unread)],
            false,
            kobo(None),
            None,
        );
        assert_eq!(d.screen, ScreenChoice::Model(device::default_model()));

        let saved = ComicProfile {
            model: None,
            width: 900,
            height: 1200,
            color: false,
        };
        let d = SendDialog::new(
            String::new(),
            vec![book(ReadStatus::Unread)],
            false,
            kobo(colour),
            Some(&saved),
        );
        assert_eq!(d.screen, ScreenChoice::Custom);
        assert_eq!(d.profile(), Some(saved));
        assert_eq!(SendDialog::device_key(&kobo(None)), "N1");
    }

    #[test]
    fn send_dialog_switches_to_custom_and_validates_the_size() {
        let mut d = SendDialog::new(
            String::new(),
            vec![book(ReadStatus::Unread)],
            false,
            kobo(None),
            None,
        );
        let clara = KoboModel::by_name("Kobo Clara Colour").unwrap();
        d.select(ScreenChoice::Model(clara));
        assert_eq!((d.width.as_str(), d.color), ("1072", true));
        assert_eq!(d.profile().unwrap().model.as_deref(), Some(clara.name));

        d.width = "1000".into();
        d.resized();
        assert_eq!(d.screen, ScreenChoice::Custom);
        assert_eq!(d.profile().unwrap().model, None);
        // Choosing "Custom" keeps what was typed.
        d.select(ScreenChoice::Custom);
        assert_eq!(d.width, "1000");

        for bad in ["", "abc", "10", "99999"] {
            d.height = bad.into();
            assert_eq!(d.profile(), None, "{bad:?}");
        }
    }

    fn status_toggle(card: &Card) -> Option<ReadStatus> {
        card.menu.iter().find_map(|(_, m)| match m {
            Message::SetReadStatus(7, s) if *s != ReadStatus::Reading => Some(*s),
            _ => None,
        })
    }

    #[test]
    fn book_card_shows_progress_only_while_reading() {
        let with_progress = |status| Book {
            progress: Some(0.42),
            ..book(status)
        };
        let card = book_card(with_progress(ReadStatus::Reading), (false, false));
        assert_eq!(card.progress, Some(0.42));
        for status in [ReadStatus::Unread, ReadStatus::Read] {
            let card = book_card(with_progress(status), (false, false));
            assert_eq!(card.progress, None, "{status:?}");
        }
    }

    #[test]
    fn book_context_menu_toggles_read_status() {
        assert_eq!(
            status_toggle(&book_card(book(ReadStatus::Unread), (false, false))),
            Some(ReadStatus::Read)
        );
        assert_eq!(
            status_toggle(&book_card(book(ReadStatus::Reading), (false, false))),
            Some(ReadStatus::Read)
        );
        assert_eq!(
            status_toggle(&book_card(book(ReadStatus::Read), (false, false))),
            Some(ReadStatus::Unread)
        );
    }

    #[test]
    fn cbz_conversion_is_only_proposed_for_cbr() {
        let has_convert = |c: &Card| {
            c.menu
                .iter()
                .any(|(_, m)| matches!(m, Message::ConvertBook(7)))
        };
        let mut cbr = book(ReadStatus::Unread);
        cbr.format = Format::Cbr;
        cbr.epub_version = None;
        let on = book_card(cbr.clone(), (false, true));
        assert!(has_convert(&on));
        assert_eq!(on.pill.as_deref(), Some("cbr"));

        let off = book_card(cbr, (true, false));
        assert!(!has_convert(&off) && off.pill.is_none());

        let mut cbz = book(ReadStatus::Unread);
        cbz.format = Format::Cbz;
        let c = book_card(cbz, (false, true));
        assert!(!has_convert(&c) && c.pill.is_none());
    }

    #[test]
    fn epub3_upgrade_is_only_proposed_for_epub2() {
        let has_upgrade = |c: &Card| {
            c.menu
                .iter()
                .any(|(_, m)| matches!(m, Message::UpgradeBook(7)))
        };
        let v2 = book_card(book(ReadStatus::Unread), (true, false));
        assert!(has_upgrade(&v2));
        assert_eq!(v2.pill.as_deref(), Some("epub v2"));

        let off = book_card(book(ReadStatus::Unread), (false, false));
        assert!(!has_upgrade(&off) && off.pill.is_none());

        for version in [Some("3.0"), None] {
            let mut b = book(ReadStatus::Unread);
            b.epub_version = version.map(Into::into);
            let c = book_card(b, (true, false));
            assert!(!has_upgrade(&c) && c.pill.is_none(), "{version:?}");
        }
        let mut cbz = book(ReadStatus::Unread);
        cbz.format = Format::Cbz;
        assert!(book_card(cbz, (true, false)).pill.is_none());
    }

    #[test]
    fn send_to_device_is_only_proposed_for_new_epubs() {
        let keys = HashSet::new();
        let has_send = |c: &Card| {
            c.menu
                .iter()
                .any(|(_, m)| matches!(m, Message::SendToKobo(7)))
        };
        let epub = book(ReadStatus::Unread);
        assert!(has_send(&tagged_book_card(
            epub.clone(),
            (false, false),
            &keys,
            Some("Kobo")
        )));
        assert!(!has_send(&tagged_book_card(
            epub.clone(),
            (false, false),
            &keys,
            None
        )));
        let mut cbz = epub.clone();
        cbz.format = Format::Cbz;
        assert!(has_send(&tagged_book_card(
            cbz.clone(),
            (false, false),
            &keys,
            Some("Kobo")
        )));
        let mut pdf = epub.clone();
        pdf.format = Format::Pdf;
        assert!(!has_send(&tagged_book_card(
            pdf,
            (false, false),
            &keys,
            Some("Kobo")
        )));
        let on = HashSet::from([device::match_key(&epub.title, &epub.authors)]);
        let card = tagged_book_card(epub, (false, false), &on, Some("Kobo"));
        assert!(!has_send(&card));
        assert!(
            card.menu
                .iter()
                .any(|(_, m)| matches!(m, Message::ResendToKobo(7))),
            "a book already on the device can be sent again"
        );
    }

    #[test]
    fn series_card_shows_authors_then_count() {
        let series = |authors: &[&str]| Series {
            id: 1,
            library_id: 1,
            name: "Ichi".into(),
            description: None,
            cover_path: None,
            book_count: 10,
            read_count: 0,
            upgradable_count: 0,
            convertible_count: 0,
            locked: false,
            authors: authors.iter().map(|a| a.to_string()).collect(),
        };
        let sub = |a: &[&str]| series_card(series(a), (false, false), None).subtitle;
        assert_eq!(sub(&[]).as_deref(), Some("10 books"));
        assert_eq!(sub(&["Yamamoto"]).as_deref(), Some("Yamamoto · 10 books"));
        assert_eq!(
            sub(&["A", "B", "C", "D"]).as_deref(),
            Some("A, B +2 · 10 books")
        );
    }

    #[test]
    fn series_can_be_sent_when_a_device_is_connected() {
        let series = Series {
            id: 3,
            library_id: 1,
            name: "Dune".into(),
            description: None,
            cover_path: None,
            book_count: 2,
            read_count: 0,
            upgradable_count: 0,
            convertible_count: 0,
            locked: false,
            authors: Vec::new(),
        };
        let has_send = |c: &Card| {
            c.menu
                .iter()
                .any(|(_, m)| matches!(m, Message::SendSeriesToKobo(3)))
        };
        assert!(has_send(&series_card(
            series.clone(),
            (false, false),
            Some("Kobo")
        )));
        assert!(!has_send(&series_card(series, (false, false), None)));
    }

    #[test]
    fn book_context_menu_actions() {
        let mut b = book(ReadStatus::Unread);
        b.series_id = Some(3);
        let card = book_card(b, (false, false));
        let has = |pred: &dyn Fn(&Message) -> bool| card.menu.iter().any(|(_, m)| pred(m));
        assert!(has(&|m| matches!(m, Message::OpenBook(7))));
        assert!(has(&|m| matches!(m, Message::RevealBook(7))));
        assert!(has(&|m| matches!(
            m,
            Message::Navigate(Route::BookDetail(7))
        )));
        assert!(has(&|m| matches!(
            m,
            Message::Navigate(Route::SeriesDetail(3))
        )));
        assert!(has(&|m| matches!(
            m,
            Message::SetReadStatus(7, ReadStatus::Reading)
        )));

        let card = book_card(book(ReadStatus::Reading), (false, false));
        assert!(
            !card
                .menu
                .iter()
                .any(|(_, m)| matches!(m, Message::SetReadStatus(_, ReadStatus::Reading))),
            "no 'in progress' entry when already reading"
        );
        assert!(
            !card
                .menu
                .iter()
                .any(|(_, m)| matches!(m, Message::Navigate(Route::SeriesDetail(_))))
        );
    }

    #[test]
    fn library_context_menu_imports_files() {
        let lib = Library {
            id: 4,
            name: "Books".into(),
            root_path: PathBuf::from("/lib"),
            kind: LibraryKind::Books,
            last_scan_at: None,
            organize_format: None,
            hidden: false,
        };
        let card = library_pile(&lib, String::new(), Vec::new());
        assert!(
            card.menu
                .iter()
                .any(|(_, m)| matches!(m, Message::PickImport(4)))
        );
        assert!(
            card.menu
                .iter()
                .any(|(_, m)| matches!(m, Message::SetLibraryHidden(4, true)))
        );
        let hidden = Library {
            hidden: true,
            ..lib
        };
        let card = library_pile(&hidden, String::new(), Vec::new());
        assert!(
            card.menu
                .iter()
                .any(|(_, m)| matches!(m, Message::SetLibraryHidden(4, false)))
        );
    }

    #[test]
    fn edit_form_parses_fields() {
        let form = EditForm {
            title: " Title ".into(),
            authors: "A, B;  ,C".into(),
            series: "  ".into(),
            index: "2,5".into(),
            description: "".into(),
            ..Default::default()
        };
        let e = form.to_edit();
        assert_eq!(e.title, "Title");
        assert_eq!(e.authors, ["A", "B", "C"]);
        assert_eq!(e.series, None);
        assert_eq!(e.series_index, Some(2.5));
        assert_eq!(e.description, None);
    }

    #[test]
    fn route_kinds() {
        assert!(Route::Home.is_grid());
        assert!(Route::Kind(LibraryKind::Manga).is_grid());
        assert!(!Route::Settings.is_grid());
        assert!(Route::Libraries.is_grid());
        assert_eq!(Route::Home.landing(false), Route::AddLibrary);
        assert_eq!(Route::Home.landing(true), Route::Home);
        assert_eq!(Route::Libraries.landing(false), Route::Libraries);
        for route in [Route::AddLibrary, Route::LibrarySettings(1)] {
            assert!(!route.is_grid());
            assert!(!route.is_searchable());
            assert_eq!(TableScope::of(&route), TableScope::All);
        }
        assert!(Route::BookDetail(1).is_searchable());
        assert!(!Route::Table(TableScope::All).is_searchable());
    }

    #[test]
    fn table_scope_follows_the_breadcrumb() {
        assert_eq!(
            TableScope::of(&Route::SeriesDetail(7)),
            TableScope::Series(7)
        );
        assert_eq!(TableScope::Series(7).route(), Route::SeriesDetail(7));
        let kind = TableScope::Kind(LibraryKind::Manga);
        assert_eq!(TableScope::of(&Route::Table(kind)), kind);
        assert_eq!(TableScope::of(&Route::Settings), TableScope::All);
        assert_eq!(TableScope::All.route(), Route::Home);
    }
}
