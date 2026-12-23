use super::*;
use controls::{button, choice, font};
use layout::{green, MUTED, RED, TEXT, tr};
use std::{
    io::{Read, Write},
    time::SystemTime,
};
#[cfg(windows)]
use std::{
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
};
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::*;
type R<T> = std::result::Result<T, String>;

#[derive(Clone, PartialEq, Serialize, Deserialize, Default)]
struct Rule {
    folder: String,
    ext: String,
    words: String,
    exclude: String,
    group: String,
    min_mb: u32,
    days: u32,
    enabled: bool,
    ignore: bool,
}
impl Rule {
    fn new(folder: &str, ext: &str, words: &str) -> Self {
        Self {
            folder: folder.into(),
            ext: ext.into(),
            words: words.into(),
            group: "none".into(),
            enabled: true,
            ..Default::default()
        }
    }
    fn matches(&self, item: &Item) -> bool {
        let words = |s: &str| {
            s.split([',', ';'])
                .map(str::trim)
                .any(|w| !w.is_empty() && item.key.contains(&w.to_lowercase()))
        };
        self.enabled
            && (self.ext.trim().is_empty()
                || self.ext.split([',', ';', ' ']).any(|s| {
                    let ext = s.trim().trim_start_matches("*.").trim_start_matches('.');
                    !ext.is_empty() && (ext == "*" || ext.eq_ignore_ascii_case(&item.ext))
                }))
            && (self.words.trim().is_empty() || words(&self.words))
            && !words(&self.exclude)
            && item.stamp.len >= self.min_mb as u64 * 1048576
            && item.age >= self.days as u64
    }
    fn dest(&self, item: &Item) -> String {
        let mut folder = self.folder.trim().replace('\\', "/");
        let group = match self.group.as_str() {
            "year" => item.month.get(..4).unwrap_or(""),
            "month" => &item.month,
            "type" => &item.ext,
            _ => "",
        };
        if !group.is_empty() {
            folder.push('/');
            folder.push_str(group)
        }
        folder
    }
}
const PHOTOS: &str = "jpg, jpeg, heic, heif, png, webp, avif, raw, cr2, cr3, arw, nef, dng, bmp, tif, tiff, gif, jxl";
const GAMES: &str = "steam://rungameid, steam://run/, steamapps, com.epicgames.launcher://apps, epic games, riot games, battle.net, gog galaxy, ubisoft connect, xboxgames, minecraft, roblox, valorant, tarkov, fortnite, counter-strike, league of legends";
fn defaults(en: bool) -> Vec<Rule> {
    let t = |a, b| tr(en, a, b);
    vec![
        Rule::new(t("Hry", "Games"), "lnk, url, exe, appref-ms", GAMES),
        Rule::new(t("Aplikace", "Apps"), "lnk, url, appref-ms", ""),
        Rule::new(
            t("Fotky/Snímky obrazovky", "Photos/Screenshots"),
            PHOTOS,
            "screenshot, snímek obrazovky, screen shot, výstřižek, snimek obrazovky",
        ),
        Rule::new(t("Fotky", "Photos"), PHOTOS, ""),
        Rule::new(
            t("Videa", "Videos"),
            "mp4, mov, avi, mkv, webm, m4v, wmv, flv, mpg, mpeg",
            "",
        ),
        Rule::new(
            t("Hudba", "Music"),
            "mp3, wav, flac, ogg, aac, opus, m4a, wma",
            "",
        ),
        Rule::new(
            t("Dokumenty", "Documents"),
            "doc, docx, pdf, odt, txt, csv, xls, xlsx, ppt, pptx, rtf, md, ods, epub",
            "",
        ),
        Rule::new(
            t("Archivy", "Archives"),
            "zip, 7z, rar, tar, gz, bz2, xz, iso",
            "",
        ),
        Rule::new(
            t("Instalace", "Installers"),
            "exe, msi, msix, appx",
            "install, setup, installer, instalace",
        ),
        Rule::new(t("Instalace", "Installers"), "msi, msix, appx", ""),
        Rule::new(
            t("Grafika", "Design"),
            "psd, svg, ai, blend, kra, xcf, fig",
            "",
        ),
    ]
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    profile: String,
    profiles: std::collections::BTreeMap<String, Vec<Rule>>,
}
impl Config {
    fn ensure(&mut self, en: bool) {
        if self.profiles.is_empty() {
            self.profile = tr(en, "Základní", "Default").into();
            self.profiles.insert(self.profile.clone(), defaults(en));
        } else if !self.profiles.contains_key(&self.profile) {
            self.profile = self.profiles.keys().next().unwrap().clone();
        }
    }
    fn copy(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty()
            || self
                .profiles
                .keys()
                .any(|key| key.to_lowercase() == name.to_lowercase())
        {
            return false;
        }
        self.profiles
            .insert(name.to_owned(), self.profiles[&self.profile].clone());
        self.profile = name.to_owned();
        true
    }
}

fn component(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 240
        || name.starts_with('.')
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c))
    {
        return false;
    }
    let base = name
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        base.as_str(),
        "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !((base.starts_with("COM") || base.starts_with("LPT")) && base.chars().count() == 4)
}
fn valid(folder: &str) -> bool {
    folder.split(['\\', '/']).count() <= 8 && folder.split(['\\', '/']).all(component)
}
fn acceptable(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        m.file_attributes()
            & (FILE_ATTRIBUTE_HIDDEN
                | FILE_ATTRIBUTE_SYSTEM
                | FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE)
            == 0
    }
    #[cfg(not(windows))]
    {
        !m.file_type().is_symlink()
    }
}
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
struct Stamp {
    volume: u32,
    index: u64,
    len: u64,
    modified: u64,
    created: u64,
}
#[cfg(windows)]
fn stamp(path: &Path) -> R<Stamp> {
    let f = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(err)?;
    let m = f.metadata().map_err(err)?;
    if !m.is_file() || !acceptable(&m) {
        return Err("file".into());
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err("id".into());
    }
    Ok(Stamp {
        volume: info.dwVolumeSerialNumber,
        index: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        len: m.len(),
        modified: m.last_write_time(),
        created: m.creation_time(),
    })
}
#[cfg(not(windows))]
fn stamp(path: &Path) -> R<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(path).map_err(err)?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("file".into());
    }
    Ok(Stamp {
        volume: meta.dev() as u32,
        index: meta.ino(),
        len: meta.len(),
        modified: meta.mtime() as u64 * 1_000_000_000 + meta.mtime_nsec() as u64,
        // ctime changes on rename; keep a stable sentinel so undo can verify the file.
        created: 0,
    })
}
struct Item {
    name: String,
    ext: String,
    key: String,
    stamp: Stamp,
    month: String,
    age: u64,
    folder: String,
    selected: bool,
}
fn shortcut(path: &Path) -> String {
    // Match launcher markers in the shortcut without resolving, opening or running its target.
    let mut buf = Vec::new();
    if let Ok(f) = fs::File::open(path) {
        let _ = f.take(65536).read_to_end(&mut buf);
    }
    buf.retain(|b| *b != 0);
    let s = String::from_utf8_lossy(&buf).to_lowercase();
    GAMES
        .split(", ")
        .filter(|g| s.contains(g))
        .collect::<Vec<_>>()
        .join(" ")
}
fn scan(root: &Path, rules: &[Rule]) -> R<(Vec<Item>, usize)> {
    let mut files = vec![];
    let mut skipped = 0;
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok());
    let resolved = root.canonicalize().map_err(err)?;
    if resolved.parent().is_none()
        || exe
            .as_ref()
            .and_then(|p| p.parent())
            .is_some_and(|p| resolved.starts_with(p) && p.join("tools").is_dir())
        || std::env::var_os("SystemRoot")
            .and_then(|p| PathBuf::from(p).canonicalize().ok())
            .is_some_and(|p| resolved.starts_with(p))
    {
        return Err("protected".into());
    }
    for entry in fs::read_dir(root).map_err(err)? {
        skipped += 1;
        let Ok(entry) = entry else { continue };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !component(&name)
            || name.eq_ignore_ascii_case("desktop.ini")
            || name.eq_ignore_ascii_case("QUANT.exe")
        {
            continue;
        }
        let path = entry.path();
        #[cfg(not(windows))]
        if entry.file_type().map(|t| t.is_symlink()).unwrap_or(true) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() || !acceptable(&meta) {
            continue;
        }
        let Ok(stamp) = stamp(&path) else { continue };
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        if matches!(
            ext.as_str(),
            "part" | "crdownload" | "tmp" | "download" | "partial"
        ) {
            continue;
        }
        let mut key = name.to_lowercase();
        if matches!(ext.as_str(), "url" | "lnk") {
            key.push(' ');
            key.push_str(&shortcut(&path));
        }
        let m = meta.modified().unwrap_or(SystemTime::now());
        let month = chrono::DateTime::<chrono::Local>::from(m)
            .format("%Y-%m")
            .to_string();
        let age = m.elapsed().unwrap_or_default().as_secs() / 86400;
        let mut item = Item {
            name,
            ext,
            key,
            stamp,
            month,
            age,
            folder: String::new(),
            selected: false,
        };
        if let Some(rule) = rules.iter().find(|r| r.matches(&item))
            && !rule.ignore
        {
            item.folder = rule.dest(&item);
            item.selected = valid(&item.folder);
        }
        files.push(item);
        skipped -= 1;
    }
    files.sort_by_cached_key(|f| (!f.selected, f.folder.to_lowercase(), f.name.to_lowercase()));
    Ok((files, skipped))
}

#[derive(Clone, Serialize, Deserialize)]
struct Operation {
    name: String,
    folder: String,
    stamp: Stamp,
}
impl Operation {
    fn paths(&self, root: &Path) -> R<(PathBuf, PathBuf)> {
        if !valid(&self.folder) || !component(&self.name) {
            return Err("path".into());
        }
        Ok((
            root.join(&self.name),
            root.join(&self.folder).join(&self.name),
        ))
    }
}
#[derive(Serialize, Deserialize, Clone)]
struct Batch {
    root: PathBuf,
    when: String,
    moves: Vec<Operation>,
    created: Vec<PathBuf>,
}
impl Batch {
    fn from_items(root: &Path, items: &[Item]) -> Self {
        let moves = items
            .iter()
            .filter(|i| i.selected)
            .map(|i| Operation {
                name: i.name.clone(),
                folder: i.folder.clone(),
                stamp: i.stamp.clone(),
            })
            .collect();
        Self {
            root: root.to_path_buf(),
            when: chrono::Local::now().format("%Y-%m-%d  %H:%M").to_string(),
            moves,
            created: vec![],
        }
    }
}
// No component in a destination may route through a junction or symlink.
fn check_dirs(root: &Path, folder: &str, mut create: Option<&mut Vec<PathBuf>>) -> R<()> {
    if !valid(folder) {
        return Err("path".into());
    }
    let mut sub = PathBuf::new();
    for part in folder.split(['\\', '/']) {
        sub.push(part);
        let full = root.join(&sub);
        if !full.try_exists().map_err(err)? {
            if let Some(dirs) = create.as_mut() {
                fs::create_dir(&full).map_err(err)?;
                dirs.push(sub.clone());
            } else {
                return Err("folder".into());
            }
        }
        let m = fs::symlink_metadata(&full).map_err(err)?;
        if !m.is_dir() || !acceptable(&m) {
            return Err("folder".into());
        }
    }
    Ok(())
}
fn move_one(root: &Path, op: &Operation, create: Option<&mut Vec<PathBuf>>) -> R<()> {
    let (a, b) = op.paths(root)?;
    let undo = create.is_none();
    let (from, to) = if undo { (b, a) } else { (a, b) };
    if undo {
        check_dirs(root, &op.folder, None)?;
    }
    if stamp(&from)? != op.stamp {
        return Err("changed".into());
    }
    if !undo {
        check_dirs(root, &op.folder, create)?;
    }
    #[cfg(windows)]
    {
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
        // Zero flags: same volume only. Existing names are never replaced.
        if unsafe { MoveFileExW(wide(&from).as_ptr(), wide(&to).as_ptr(), 0) } == 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
    }
    #[cfg(not(windows))]
    {
        // Hard link + unlink is atomic for the destination and never replaces it.
        crate::system::move_without_overwrite(&from, &to)?;
    }
    Ok(())
}
#[derive(Default, Serialize, Deserialize)]
struct History {
    batches: Vec<Batch>,
}
impl History {
    fn load(path: &Path) -> R<Self> {
        if !path.try_exists().map_err(err)? {
            return Ok(Self::default());
        }
        serde_json::from_slice(&fs::read(path).map_err(err)?).map_err(err)
    }
    fn store(&self, path: &Path) -> R<()> {
        fs::create_dir_all(path.parent().ok_or("folder")?).map_err(err)?;
        let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(err)?;
        temp.write_all(&serde_json::to_vec(self).map_err(err)?)
            .map_err(err)?;
        temp.as_file().sync_all().map_err(err)?;
        temp.persist(path).map_err(err)?;
        Ok(())
    }
    fn run(path: &Path, batch: Option<Batch>) -> R<Report> {
        let undo = batch.is_none();
        let mut history = Self::load(path)?;
        if let Some(b) = batch {
            if !b.root.is_absolute() || b.root.parent().is_none() || !b.root.is_dir() {
                return Err("folder".into());
            }
            if b.moves.is_empty() {
                return Err("empty".into());
            }
            // Record intent first, so an interruption leaves enough information to undo.
            history.batches.push(b);
            history.store(path)?;
        }
        let mut b = history.batches.pop().ok_or("empty")?;
        if !b.root.is_absolute() || b.root.parent().is_none() || !b.root.is_dir() {
            return Err("folder".into());
        }
        let mut report = Report::default();
        b.moves.retain(|op| {
            if undo
                && let Ok((orig, _)) = op.paths(&b.root)
                && stamp(&orig).ok().as_ref() == Some(&op.stamp)
            {
                return false;
            }
            let result = move_one(&b.root, op, if undo { None } else { Some(&mut b.created) });
            if result.is_ok() {
                report.success += 1;
            } else {
                report.failed.push(op.name.clone());
            }
            result.is_ok() != undo
        });
        if undo || b.moves.is_empty() {
            for sub in b.created.iter().rev() {
                if let Some(s) = sub.to_str()
                    && check_dirs(&b.root, s, None).is_ok()
                {
                    let _ = fs::remove_dir(b.root.join(sub));
                }
            }
        }
        if !b.moves.is_empty() {
            history.batches.push(b);
        }
        history.store(path)?;
        Ok(report)
    }
}
#[derive(Default)]
struct Report {
    success: usize,
    failed: Vec<String>,
}

enum Finished {
    Scan(Vec<Item>, usize),
    Moved(Report, bool),
}
#[derive(Default)]
pub struct Panel {
    root: PathBuf,
    tab: usize,
    edit: Option<(Option<usize>, Rule)>,
    confirm: bool,
    pending: Option<mpsc::Receiver<R<Finished>>>,
    items: Vec<Item>,
    scanned: bool,
    skipped: usize,
    report: Option<(Report, bool)>,
    error: String,
    filter: String,
    bulk: String,
    history: Option<History>,
    page: usize,
    profile_name: String,
    remove_profile: bool,
}
fn history_path() -> PathBuf {
    dir().join("sorter-history.json")
}
impl Panel {
    pub fn working(&self) -> bool {
        self.pending.is_some()
    }
    pub fn screen(&self) -> (usize, bool, bool, bool, usize) {
        (
            self.tab,
            self.edit.is_some(),
            self.scanned,
            self.confirm,
            self.page,
        )
    }
    pub fn leave(&mut self) {
        self.confirm = false;
    }
    fn invalidate(&mut self) {
        self.items.clear();
        self.scanned = false;
        self.confirm = false;
        self.filter.clear();
        self.bulk.clear();
        self.page = 0;
        self.report = None;
        self.error.clear();
    }
    fn work(&mut self, job: impl FnOnce() -> R<Finished> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.error.clear();
        self.confirm = false;
        std::thread::spawn(move || {
            let _ = tx.send(job());
        });
    }
    pub fn poll(&mut self, ctx: &Context) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Err(_) => self.error = "failed".into(),
            Ok(Err(e)) => self.error = e,
            Ok(Ok(Finished::Scan(items, skipped))) => {
                self.scanned = true;
                self.items = items;
                self.skipped = skipped;
                self.page = 0;
            }
            Ok(Ok(Finished::Moved(result, undo))) => {
                self.invalidate();
                self.history = None;
                self.report = Some((result, undo));
            }
        }
        self.pending = None;
    }
    #[cfg(test)]
    pub fn demo(&mut self, name: &str, en: bool) {
        *self = Self::default();
        self.root = "C:\\Users\\Demo\\Desktop".into();
        if name == "rules" || name == "editrule" {
            self.tab = 1;
            if name == "editrule" {
                self.edit = Some((None, family(en)))
            }
        }
        if name == "review" {
            self.scanned = true;
            for (name, folder) in [
                ("Steam.lnk", "Apps"),
                ("Family trip 2026.jpg", "Photos/Family"),
                ("Tarkov.lnk", "Games"),
                ("Project notes.pdf", "Documents"),
                ("Unknown.data", ""),
            ] {
                self.items.push(Item {
                    name: name.into(),
                    folder: folder.into(),
                    ext: "".into(),
                    key: name.to_lowercase(),
                    selected: !folder.is_empty(),
                    stamp: Default::default(),
                    month: String::new(),
                    age: 0,
                });
            }
        }
    }
}

fn family(en: bool) -> Rule {
    Rule::new(
        tr(en, "Fotky/Rodina", "Photos/Family"),
        PHOTOS,
        "rodina, family, babička, grandma",
    )
}
fn row(ui: &mut Ui, h: f32) -> Rect {
    ui.allocate_space(vec2(ui.available_width(), h)).1
}
fn label(ui: &Ui, r: Rect, s: &str, color: Color32, bold: bool) {
    let g = controls::single_line(
        ui,
        s,
        font(if controls::compact(ui) { 13. } else { 14. }, bold),
        color,
        r.width(),
    );
    if g.elided {
        controls::tooltip(
            &ui.interact(r, ui.id().with(("full", s)), Sense::hover()),
            s,
        );
    }
    ui.painter()
        .galley(r.left_center() - vec2(0., g.size().y * 0.5), g, color);
}
fn split(r: Rect, w: f32) -> (Rect, Rect) {
    let right = r.with_min_x(r.right() - w);
    (r.with_max_x(right.left() - 8.), right)
}
fn primary(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    let h = if controls::compact(ui) { 34. } else { 42. };
    ui.add_enabled_ui(enabled, |ui| {
        let r = row(ui, h);
        button(ui, r, text, true, true).clicked()
    })
    .inner
}
fn action(ui: &mut Ui, r: Rect, text: &str, enabled: bool) -> bool {
    let mut child = ui.new_child(UiBuilder::new().max_rect(r));
    if !enabled {
        child.disable();
    }
    button(&mut child, r, text, true, true).clicked()
}
fn field(ui: &mut Ui, text: &mut String, label: &str, hint: &str) {
    ui.label(RichText::new(label).strong());
    let r = row(ui, if controls::compact(ui) { 30. } else { 37. });
    controls::place(
        ui,
        r,
        TextEdit::singleline(text)
            .margin(Margin::symmetric(8, 3))
            .vertical_align(Align::Center)
            .hint_text(hint)
            .char_limit(512),
    );
}
impl App {
    pub fn sorter_ui(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let t = |a, b| tr(en, a, b);
        let p = &mut self.sorter;
        let real = self.a.hwnd != 0;
        if p.root.as_os_str().is_empty() {
            p.root = if real {
                user_folder(true)
            } else {
                "Desktop".into()
            };
        }
        let cfg = &mut self.p.sorter;
        cfg.ensure(en);
        let rules = cfg.profiles.get_mut(&cfg.profile).unwrap();
        let small = controls::compact(ui);
        let h = if small { 31. } else { 39. };
        if p.pending.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t("Zpracovávám soubory…", "Processing files…"));
            });
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            return;
        }
        if p.edit.is_some() {
            edit_rule(ui, p, rules, en);
            return;
        }
        if controls::tabs(
            ui,
            "organizer",
            &mut p.tab,
            &[
                t("Náhled", "Preview"),
                t("Pravidla", "Rules"),
                t("Vrátit", "Undo"),
            ],
        ) {
            p.confirm = false;
            p.remove_profile = false;
            p.report = None;
            p.error.clear();
        }
        ui.add_space(if small { 7. } else { 10. });
        if !p.error.is_empty() {
            let msg = match p.error.as_str() {
                "protected" => t(
                    "Vyber plochu nebo vlastní složku mimo instalaci programu.",
                    "Choose your desktop or a folder outside the program directory.",
                ),
                "folder" => t(
                    "Původní složka není dostupná.",
                    "Original folder unavailable.",
                ),
                _ => t(
                    "Operace se nezdařila. Zkontroluj přístup ke složce.",
                    "Operation failed. Check folder access.",
                ),
            };
            ui.colored_label(RED, msg).on_hover_text(&p.error);
        }
        if let Some((r, undo)) = &p.report {
            ui.colored_label(
                green(),
                format!(
                    "{}  {}",
                    if *undo {
                        t("Vráceno", "Restored")
                    } else {
                        t("Přesunuto", "Moved")
                    },
                    r.success
                ),
            );
            if !r.failed.is_empty() {
                ui.colored_label(
                    RED,
                    format!(
                        "{} {} · {}",
                        t("Vynecháno", "Skipped"),
                        r.failed.len(),
                        t(
                            "Název už existuje, soubor se změnil nebo není dostupný.",
                            "Name conflict, file changed or unavailable."
                        )
                    ),
                );
                for item in r.failed.iter().take(10) {
                    ui.add(Label::new(item).truncate());
                }
            }
        }
        match p.tab {
            1 => {
                let choices = cfg
                    .profiles
                    .keys()
                    .map(|name| (name.clone(), name.clone()))
                    .collect::<Vec<_>>();
                let old = cfg.profile.clone();
                let (select, new) = split(row(ui, h), if small { 109. } else { 146. });
                controls::combo(
                    ui,
                    select,
                    "profile",
                    t("Profil pravidel", "Rule profile"),
                    &mut cfg.profile,
                    &choices,
                );
                if old != cfg.profile {
                    p.invalidate();
                    p.remove_profile = false;
                }
                let key = ui.id().with("profile-tools");
                let mut manage = ui.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
                if choice(ui, new, t("Profily…", "Profiles…"), manage).clicked() {
                    manage = !manage;
                    ui.data_mut(|d| d.insert_temp(key, manage));
                    p.remove_profile = false;
                }
                if manage {
                    field(
                        ui,
                        &mut p.profile_name,
                        t(
                            "Kopírovat pravidla do nového profilu",
                            "Copy rules to a new profile",
                        ),
                        t("Např. Škola", "e.g. School"),
                    );
                    let can = !p.profile_name.trim().is_empty()
                        && !cfg
                            .profiles
                            .keys()
                            .any(|k| k.to_lowercase() == p.profile_name.trim().to_lowercase());
                    if primary(ui, t("Vytvořit kopii", "Create copy"), can)
                        && cfg.copy(&p.profile_name)
                    {
                        p.profile_name.clear();
                        p.invalidate();
                        p.remove_profile = false;
                        ui.data_mut(|d| d.insert_temp(key, false));
                    }
                    if cfg.profiles.len() > 1 {
                        let r = row(ui, h);
                        if choice(
                            ui,
                            r,
                            if p.remove_profile {
                                t("Potvrdit smazání profilu", "Confirm profile removal")
                            } else {
                                t("Smazat aktivní profil…", "Delete current profile…")
                            },
                            p.remove_profile,
                        )
                        .clicked()
                        {
                            if p.remove_profile {
                                cfg.profiles.remove(&cfg.profile);
                                cfg.ensure(en);
                                p.invalidate();
                                p.remove_profile = false;
                            } else {
                                p.remove_profile = true;
                            }
                        }
                    }
                    return;
                }
                rule_list(ui, p, cfg.profiles.get_mut(&cfg.profile).unwrap(), en);
                return;
            }
            2 => {
                if p.history.is_none() && real {
                    match History::load(&history_path()) {
                        Ok(history) => p.history = Some(history),
                        Err(e) => {
                            ui.colored_label(RED, e);
                            return;
                        }
                    }
                }
                let Some(b) = p.history.as_ref().and_then(|x| x.batches.last()) else {
                    controls::hint(
                        ui,
                        t(
                            "Po prvním úklidu tu můžeš vrátit přesuny v opačném pořadí.",
                            "After sorting you can undo batches here, newest first.",
                        ),
                    );
                    return;
                };
                ui.label(RichText::new(format!("{}  ·  {}", b.when, b.moves.len())).strong());
                ui.add(Label::new(b.root.display().to_string()).truncate())
                    .on_hover_text(b.root.display().to_string());
                if primary(ui, t("Vrátit poslední úklid", "Undo last sort"), true) {
                    p.work(|| {
                        History::run(&history_path(), None).map(|r| Finished::Moved(r, true))
                    });
                    return;
                }
                controls::hint(
                    ui,
                    t(
                        "Změněné soubory a obsazená jména přeskočím. Potom můžeš vrácení zopakovat.",
                        "Changed files and name conflicts are skipped. You can retry later.",
                    ),
                );
                for op in b.moves.iter().take(150) {
                    ui.add(Label::new(format!("{}  /  {}", op.folder, op.name)).truncate());
                }
                return;
            }
            _ => {}
        }
        if p.confirm {
            let batch = Batch::from_items(&p.root, &p.items);
            ui.label(
                RichText::new(format!(
                    "{}  {}",
                    t("Přesunout soubory", "Move files"),
                    batch.moves.len()
                ))
                .strong(),
            );
            ui.label(p.root.display().to_string());
            ui.colored_label(MUTED,t("Přesunou se všechny označené soubory i mimo filtr. Existující soubory zůstanou beze změny.","All checked files across filters will move. Existing files are never replaced."));
            let (back, go) = split(row(ui, h), ui.available_width() * 0.55);
            if choice(ui, back, t("Zpět", "Back"), false).clicked() {
                p.confirm = false;
            }
            if action(ui, go, t("Potvrdit přesun", "Confirm move"), real) {
                p.work(move || {
                    History::run(&history_path(), Some(batch)).map(|r| Finished::Moved(r, false))
                });
                return;
            }
            let mut totals = std::collections::BTreeMap::new();
            for m in &batch.moves {
                *totals.entry(&m.folder).or_insert(0) += 1;
            }
            for (folder, n) in totals {
                ui.add(Label::new(format!("{n}  ·  {folder}")).truncate());
            }
            return;
        }
        let (where_, pick) = split(row(ui, h), if small { 82. } else { 116. });
        let path = p.root.display().to_string();
        label(ui, where_, &path, TEXT, true);
        if choice(ui, pick, t("Změnit", "Change"), false).clicked()
            && let Some(root) = rfd::FileDialog::new().pick_folder()
        {
            p.root = root;
            p.invalidate();
        }
        let rescan;
        if !p.scanned {
            let (a, b) = split(row(ui, h), ui.available_width() * 0.49);
            if choice(ui, a, t("Plocha", "Desktop"), false).clicked() && real {
                p.root = user_folder(true);
                p.invalidate();
            }
            if choice(ui, b, t("Stažené", "Downloads"), false).clicked() && real {
                p.root = user_folder(false);
                p.invalidate();
            }
            let count = rules.iter().filter(|r| r.enabled).count();
            let r = row(ui, 19.);
            label(
                ui,
                r,
                &format!(
                    "{}  ·  {} {}",
                    cfg.profile,
                    count,
                    t("aktivních pravidel", "active rules")
                ),
                MUTED,
                false,
            );
            rescan = primary(ui, t("Zobrazit náhled", "Preview changes"), true);
            controls::hint(
                ui,
                t(
                    "Jen soubory a zástupci přímo v této složce. Podsložky zůstanou na místě. Přesun potvrdíš až po kontrole.",
                    "Reviews files and shortcuts in this folder only. Subfolders stay in place. Nothing moves until you confirm.",
                ),
            );
        } else {
            let selected = p.items.iter().filter(|i| i.selected).count();
            let (again, review) = split(row(ui, h), ui.available_width() * 0.6);
            rescan = choice(ui, again, t("Načíst znovu", "Rescan"), false).clicked();
            if action(
                ui,
                review,
                &format!("{}  ·  {selected}", t("Zkontrolovat", "Review moves")),
                selected > 0,
            ) {
                p.confirm = true;
                return;
            }
            if p.items.is_empty() {
                ui.label(t("Žádné vhodné soubory.", "No eligible files."));
            } else {
                review_items(ui, p, rules, en);
            }
            ui.colored_label(
                MUTED,
                format!(
                    "{} {}  ·  {} {}",
                    p.items.len(),
                    t("souborů", "files"),
                    p.skipped,
                    t("chráněných nebo složek", "protected or folders")
                ),
            );
        }
        if rescan && real {
            let root = p.root.clone();
            let rules = rules.clone();
            p.invalidate();
            p.work(move || scan(&root, &rules).map(|(items, n)| Finished::Scan(items, n)));
        }
    }
}
fn review_items(ui: &mut Ui, p: &mut Panel, rules: &[Rule], en: bool) {
    let t = |a, b| tr(en, a, b);
    let small = controls::compact(ui);
    let h = if small { 30. } else { 37. };
    let (search, none) = split(row(ui, h), if small { 98. } else { 126. });
    let edit = controls::place(
        ui,
        search,
        TextEdit::singleline(&mut p.filter).hint_text(t("Hledat soubor…", "Find a file…")),
    );
    if edit.changed() {
        p.page = 0;
    }
    let query = p.filter.trim().to_lowercase();
    let matches = |i: &Item| i.name.to_lowercase().contains(&query);
    let all = p
        .items
        .iter()
        .filter(|i| matches(i) && valid(&i.folder))
        .all(|i| i.selected);
    if choice(
        ui,
        none,
        if all {
            t("Zrušit výběr", "Uncheck all")
        } else {
            t("Vybrat vše", "Select all")
        },
        false,
    )
    .clicked()
    {
        for i in p.items.iter_mut().filter(|i| matches(i)) {
            i.selected = !all && valid(&i.folder);
        }
    }
    ui.collapsing(
        t("Vlastní cíl pro filtr", "Custom folder for filtered files"),
        |ui| {
            let (r, apply) = split(row(ui, h), 90.);
            controls::place(
                ui,
                r,
                TextEdit::singleline(&mut p.bulk).hint_text(t("Fotky/Rodina", "Photos/Family")),
            );
            if action(ui, apply, t("Přiřadit", "Assign"), valid(&p.bulk)) {
                for i in p.items.iter_mut().filter(|i| matches(i)) {
                    i.folder = p.bulk.clone();
                    i.selected = true;
                }
            }
            controls::hint(
                ui,
                t(
                    "Přiřadí podsložku všem výsledkům filtru na všech stránkách.",
                    "Assigns a subfolder to every matching file on all pages.",
                ),
            );
        },
    );
    let mut targets = vec![(String::new(), t("Ponechat", "Keep here").to_owned())];
    for r in rules.iter().filter(|r| r.enabled && !r.ignore) {
        if !targets.iter().any(|(s, _)| s == &r.folder) {
            targets.push((r.folder.clone(), r.folder.clone()));
        }
    }
    for i in &p.items {
        if !i.folder.is_empty() && !targets.iter().any(|(s, _)| s == &i.folder) {
            targets.push((i.folder.clone(), i.folder.clone()));
        }
        if targets.len() > 128 {
            break;
        }
    }
    let num = p.items.iter().filter(|i| matches(i)).count();
    let pages = num.div_ceil(40).max(1);
    p.page = p.page.min(pages - 1);
    if pages > 1 {
        let (prev, next) = split(row(ui, h), ui.available_width() * 0.48);
        if choice(ui, prev, &format!("‹   {} / {pages}", p.page + 1), false).clicked() {
            p.page = p.page.saturating_sub(1);
        }
        if choice(ui, next, t("Další ›", "Next ›"), false).clicked() {
            p.page = (p.page + 1).min(pages - 1);
        }
    }
    if num == 0 {
        ui.label(t("Žádná shoda", "No matches"));
    }
    for item in p
        .items
        .iter_mut()
        .filter(|i| matches(i))
        .skip(p.page * 40)
        .take(40)
    {
        let r = row(ui, h);
        if !ui.is_rect_visible(r) {
            continue;
        }
        let (name, dest) = split(r, ui.available_width() * 0.44);
        let old = item.folder.clone();
        let mut child = ui.new_child(UiBuilder::new().id_salt(&item.name).max_rect(r));
        {
            let ui = &mut child;
            let check = name.with_max_x(name.left() + 26.);
            if controls::checkbox_at(ui, check, &mut item.selected, &item.name).changed()
                && !valid(&item.folder)
            {
                item.selected = false;
            }
            let nr = name.with_min_x(check.right() + 3.);
            let conflict = item.selected && p.root.join(&item.folder).join(&item.name).exists();
            label(
                ui,
                nr,
                &item.name,
                if conflict {
                    RED
                } else if item.selected {
                    TEXT
                } else {
                    MUTED
                },
                false,
            );
            controls::combo(
                ui,
                dest,
                "target",
                t("Cílová složka", "Destination"),
                &mut item.folder,
                &targets,
            );
            if item.folder != old {
                item.selected = valid(&item.folder);
            }
        }
        if item.selected && p.root.join(&item.folder).join(&item.name).exists() {
            ui.colored_label(
                RED,
                t(
                    "Cíl existuje, soubor přeskočím.",
                    "Name conflict. This file will be skipped.",
                ),
            );
        }
    }
}

fn rule_list(ui: &mut Ui, p: &mut Panel, rules: &mut Vec<Rule>, en: bool) {
    let t = |a, b| tr(en, a, b);
    let small = controls::compact(ui);
    let h = if small { 31. } else { 38. };
    let (add, preset) = split(row(ui, h), ui.available_width() * 0.49);
    if action(ui, add, t("+ Nové pravidlo", "+ New rule"), true) {
        p.confirm = false;
        p.edit = Some((None, Rule::new("", "", "")));
    }
    if choice(ui, preset, t("+ Rodinné fotky", "+ Family photos"), false).clicked() {
        p.confirm = false;
        p.edit = Some((None, family(en)));
    }
    ui.colored_label(
        MUTED,
        t(
            "Vyhrává první shoda shora. Klikni na název pro úpravy.",
            "First match wins. Click a name to edit.",
        ),
    );
    for i in 0..rules.len() {
        let r = row(ui, h);
        let (left, down) = split(r, h);
        let (left, up) = split(left, h);
        let check = left.with_max_x(left.left() + 26.);
        let rule = &mut rules[i];
        if controls::checkbox_at(ui, check, &mut rule.enabled, &rule.folder).changed() {
            p.invalidate();
        }
        let name = left.with_min_x(check.right() + 4.);
        let title = if rules[i].ignore {
            format!("{} · {}", t("Vynechat", "Skip"), rules[i].folder)
        } else {
            rules[i].folder.clone()
        };
        if choice(ui, name, &title, false).clicked() {
            p.confirm = false;
            p.edit = Some((Some(i), rules[i].clone()));
        }
        if choice(ui, up, "↑", false).clicked() && i > 0 {
            rules.swap(i, i - 1);
            p.invalidate();
            break;
        }
        if choice(ui, down, "↓", false).clicked() && i + 1 < rules.len() {
            rules.swap(i, i + 1);
            p.invalidate();
            break;
        }
    }
    controls::hint(
        ui,
        t(
            "Hry se poznávají podle názvu a značek spouštěče v zástupci. Před přesunem zkontroluj výběr.",
            "Games are matched by name and launcher markers in shortcuts. Review matches before moving.",
        ),
    );
    if p.confirm {
        let (no, yes) = split(row(ui, h), ui.available_width() * 0.53);
        if choice(ui, no, t("Zrušit", "Cancel"), false).clicked() {
            p.confirm = false;
        }
        if choice(ui, yes, t("Obnovit výchozí", "Restore defaults"), true).clicked() {
            *rules = defaults(en);
            p.invalidate();
        }
    } else {
        let r = row(ui, h);
        if choice(
            ui,
            r,
            t("Obnovit výchozí pravidla…", "Restore default rules…"),
            false,
        )
        .clicked()
        {
            p.confirm = true;
        }
    }
}
fn edit_rule(ui: &mut Ui, p: &mut Panel, rules: &mut Vec<Rule>, en: bool) {
    let t = |a, b| tr(en, a, b);
    let (index, rule) = p.edit.as_mut().unwrap();
    let small = controls::compact(ui);
    let h = if small { 32. } else { 40. };
    let (back, save) = split(row(ui, h), ui.available_width() * 0.55);
    let cancel = choice(ui, back, t("Zrušit", "Cancel"), false).clicked();
    let ok = valid(rule.folder.trim())
        && (!rule.ext.trim().is_empty()
            || !rule.words.trim().is_empty()
            || rule.days > 0
            || rule.min_mb > 0);
    let commit = action(ui, save, t("Uložit pravidlo", "Save rule"), ok);
    field(
        ui,
        &mut rule.folder,
        if rule.ignore {
            t("Název pravidla", "Rule name")
        } else {
            t("Cílová podsložka", "Destination subfolder")
        },
        t("Fotky/Rodina", "Photos/Family"),
    );
    if !rule.folder.trim().is_empty() && !valid(rule.folder.trim()) {
        ui.colored_label(
            RED,
            t(
                "Použij platný název podsložky.",
                "Enter a valid relative folder.",
            ),
        );
    }
    field(
        ui,
        &mut rule.ext,
        t("Přípony · odděl čárkou", "Extensions · comma separated"),
        "jpg, jpeg, heic, png",
    );
    field(
        ui,
        &mut rule.words,
        t("Název obsahuje alespoň jedno", "Name includes any of"),
        t("rodina, babička, prázdniny", "family, grandma, vacation"),
    );
    controls::hint(
        ui,
        t(
            "Porovnává názvy souborů. Přípony i název musí souhlasit, pokud vyplníš obojí. Hvězdička * bere všechny typy.",
            "Matches filenames. Both filters must match when filled. Use * for all types.",
        ),
    );
    field(
        ui,
        &mut rule.exclude,
        t("Vynechat názvy obsahující", "Exclude names containing"),
        t("práce, soukromé", "work, private"),
    );
    for (name, value, max) in [
        (
            t("Min. velikost (MB)", "Minimum size (MB)"),
            &mut rule.min_mb,
            999999u32,
        ),
        (
            t("Min. stáří ve dnech", "Minimum age (days)"),
            &mut rule.days,
            36500u32,
        ),
    ] {
        let (a, b) = split(row(ui, h), 98.);
        label(ui, a, name, TEXT, false);
        controls::place(ui, b, DragValue::new(value).range(0..=max));
    }
    controls::switch(
        ui,
        &mut rule.ignore,
        t("Nechat shody na místě", "Keep matches in place"),
    );
    if !rule.ignore {
        let groups = [
            ("none", t("Žádné", "None")),
            ("year", t("Rok", "Year")),
            ("month", t("Rok a měsíc", "Year & month")),
            ("type", t("Přípona", "Extension")),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()));
        layout::choose(
            ui,
            "group-by",
            t(
                "Další členění podle data změny nebo typu",
                "Subfolders by modified date or type",
            ),
            &mut rule.group,
            &groups,
        );
    }
    controls::switch(ui, &mut rule.enabled, t("Pravidlo zapnuté", "Enable rule"));
    if index.is_none() {
        controls::hint(
            ui,
            t(
                "Nové pravidlo bude první v pořadí.",
                "New rules go to the top of the list.",
            ),
        );
    }
    let mut duplicate = false;
    let mut delete = false;
    if index.is_some() {
        let (a, b) = split(row(ui, h), ui.available_width() * 0.48);
        duplicate = choice(ui, a, t("Duplikovat", "Duplicate"), false).clicked();
        delete = choice(
            ui,
            b,
            if p.confirm {
                t("Potvrdit smazání", "Confirm removal")
            } else {
                t("Smazat pravidlo", "Delete rule")
            },
            p.confirm,
        )
        .clicked();
    }
    if commit {
        rule.folder = rule.folder.trim().replace('\\', "/");
        if let Some(i) = *index {
            rules[i] = rule.clone();
        } else {
            rules.insert(0, rule.clone());
        }
        p.edit = None;
        p.invalidate();
    } else if duplicate {
        *index = None;
        p.confirm = false;
    } else if cancel {
        p.edit = None;
        p.confirm = false;
    } else if delete {
        if p.confirm {
            rules.remove(index.unwrap());
            p.edit = None;
            p.invalidate();
        } else {
            p.confirm = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_rules_and_undo() {
        let tmp = tempfile::tempdir().unwrap();
        let journal = tmp.path().join("history.json");
        let root = tmp.path().join("Desk");
        fs::create_dir(&root).unwrap();
        let mut rules = defaults(true);
        rules.insert(0, family(true));
        let mut keep = Rule::new("Private", "*", "private");
        keep.ignore = true;
        rules.insert(0, keep);
        for name in [
            "Babička.JPG",
            "private.jpg",
            "photo.png",
            "docs.pdf",
            "Editor.lnk",
            "Game.url",
            "data.unknown",
            "desktop.ini",
            "x.tmp",
        ] {
            fs::write(
                root.join(name),
                if name.ends_with("url") {
                    "[InternetShortcut]\r\nURL=steam://rungameid/100"
                } else {
                    "ok"
                },
            )
            .unwrap();
        }
        fs::create_dir(root.join("Unrelated")).unwrap();
        let (items, skip) = scan(&root, &rules).unwrap();
        assert_eq!(skip, 3);
        assert!(!root.join("Photos").exists());
        let result = History::run(&journal, Some(Batch::from_items(&root, &items))).unwrap();
        assert_eq!(result.success, 5, "{:?}", result.failed);
        for name in [
            "Photos/Family/Babička.JPG",
            "Photos/photo.png",
            "Documents/docs.pdf",
            "Apps/Editor.lnk",
            "Games/Game.url",
            "private.jpg",
            "data.unknown",
        ] {
            assert!(root.join(name).is_file(), "{name}");
        }
        fs::write(root.join("photo.png"), "new").unwrap();
        let result = History::run(&journal, None).unwrap();
        assert_eq!(result.success, 4);
        assert_eq!(result.failed, ["photo.png"]);
        assert_eq!(fs::read(root.join("photo.png")).unwrap(), b"new");
        fs::rename(root.join("photo.png"), root.join("new.png")).unwrap();
        assert_eq!(History::run(&journal, None).unwrap().success, 1);
        assert!(!root.join("Photos").exists());
        assert!(root.join("Unrelated").is_dir());
        assert!(History::load(&journal).unwrap().batches.is_empty());
    }
    #[test]
    fn no_clobber_changed_files_or_unsafe_paths() {
        for f in [
            "",
            ".",
            "..",
            "a/../b",
            "c:\\folder",
            "x:ads",
            "CON",
            "nul.txt",
            "\\\\share",
            "a/",
            "a.b.",
            "COM1",
            "a/b?",
        ] {
            assert!(!valid(f), "{f}")
        }
        assert!(valid("Rodinné fotky/2026"));
        let tmp = tempfile::tempdir().unwrap();
        let journal = tmp.path().join("log");
        let root = tmp.path().join("Desk");
        fs::create_dir_all(root.join("Photos")).unwrap();
        fs::write(root.join("Photos/a.jpg"), "existing").unwrap();
        fs::write(root.join("a.jpg"), "new").unwrap();
        fs::write(root.join("b.jpg"), "new").unwrap();
        let (items, _) = scan(&root, &defaults(true)).unwrap();
        fs::write(root.join("b.jpg"), "changed").unwrap();
        let report = History::run(&journal, Some(Batch::from_items(&root, &items))).unwrap();
        assert_eq!(report.success, 0);
        assert_eq!(report.failed.len(), 2);
        assert_eq!(fs::read(root.join("Photos/a.jpg")).unwrap(), b"existing");
        assert_eq!(fs::read(root.join("b.jpg")).unwrap(), b"changed");
        assert!(History::load(&journal).unwrap().batches.is_empty());
    }
    #[test]
    fn filters_priority_and_dates() {
        let mut r = Rule::new("Photos", "*.png, jpg", "family; car");
        r.exclude = "private".into();
        r.min_mb = 2;
        r.days = 7;
        let mut item = Item {
            name: "family.jpg".into(),
            key: "family.jpg".into(),
            ext: "jpg".into(),
            month: "2025-11".into(),
            age: 8,
            stamp: Stamp {
                len: 2097152,
                ..Default::default()
            },
            folder: String::new(),
            selected: false,
        };
        assert!(r.matches(&item));
        r.group = "month".into();
        assert_eq!(r.dest(&item), "Photos/2025-11");
        r.group = "year".into();
        assert_eq!(r.dest(&item), "Photos/2025");
        r.group = "type".into();
        assert_eq!(r.dest(&item), "Photos/jpg");
        item.age = 1;
        assert!(!r.matches(&item));
        item.age = 9;
        item.key.push_str(" private");
        assert!(!r.matches(&item));
    }
}

#[test]
fn profiles_are_independent_and_persistent() {
    let mut c = Config::default();
    c.ensure(true);
    let initial = c.profile.clone();
    assert!(c.copy("Family"));
    assert!(!c.copy(" family "));
    c.profiles
        .get_mut("Family")
        .unwrap()
        .insert(0, family(true));
    let restored: Config = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
    assert_eq!(restored.profile, "Family");
    assert_eq!(
        restored.profiles["Family"].len(),
        restored.profiles[&initial].len() + 1
    );
}
