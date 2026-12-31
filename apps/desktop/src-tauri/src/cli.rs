//! The command line (DESIGN §7.1): its flags, the exit codes, the flags that only print,
//! and what the running Files does with a launch it's handed.

use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, Prefix};

use clap::{Parser, ValueEnum};
use files_settings::DataDir;

/// Files, a file manager for Windows.
#[derive(Debug, Default, Parser)]
#[command(name = "files", version, about = "Files, a file manager for Windows.")]
pub struct Cli {
    /// Open a window, at this folder when given.
    pub folder: Option<String>,
    /// Another window in the running Files.
    #[arg(long)]
    pub new_window: bool,
    /// Reveal a file, selected, in Windows Explorer.
    #[arg(long, value_name = "PATH")]
    pub select_in_explorer: Option<String>,
    /// Reveal a file or folder, selected, in Files (in a new tab).
    #[arg(long, value_name = "PATH")]
    pub select: Option<String>,
    /// Open a folder in a new tab in the running Files' active pane.
    #[arg(long, value_name = "PATH")]
    pub open_tab: Option<String>,
    /// Run a palette command, by its id, in the running Files.
    #[arg(long, value_name = "COMMAND.ID")]
    pub run: Option<String>,
    /// The command's arguments, as JSON.
    #[arg(long, value_name = "JSON", requires = "run")]
    pub args: Option<String>,
    /// Start or serve the resident helper (the tray icon and hotkeys).
    #[arg(long)]
    pub capture: bool,
    /// A tray action in the running Files.
    #[arg(long, value_name = "ACTION")]
    pub tray: Option<TrayAction>,
    /// Ask the running Files to quit.
    #[arg(long)]
    pub exit: bool,
    /// Check GitHub Releases now, and install a newer version.
    #[arg(long)]
    pub update: bool,
    /// Give Win+E and folder opening back to Explorer.
    #[arg(long)]
    pub restore_explorer: bool,
    /// Check config.toml; problems are printed as file:line:column.
    #[arg(long)]
    pub check_config: bool,
    /// Open a picture in Files' viewer.
    #[arg(long, value_name = "FILE")]
    pub viewer: Option<String>,
    /// Open a file in Files' text editor.
    #[arg(long, value_name = "FILE")]
    pub text: Option<String>,
    /// Open a PDF in Files' PDF reader.
    #[arg(long, value_name = "FILE")]
    pub pdf: Option<String>,
    /// Open a book (EPUB, MOBI, AZW3, FB2, CBZ) in Files' books reader.
    #[arg(long, value_name = "FILE")]
    pub book: Option<String>,
    /// A files-app:// link, as Windows passes one (B-11). Nothing may come with it: a
    /// launcher that doesn't escape the link could otherwise append flags.
    #[arg(long, hide = true, exclusive = true)]
    pub uri: Option<String>,
    /// Win+E, handed over by the stub or the tray: a window at Files' Win+E folder.
    #[arg(long, hide = true)]
    pub win_e: bool,
    /// What the uninstaller runs: gives back everything Files registered with Windows.
    #[arg(long, hide = true)]
    pub uninstall: bool,
    /// The elevated helper (DESIGN §7.4).
    #[arg(long, hide = true)]
    pub files_admin: bool,
    #[arg(long, hide = true)]
    pub pipe: Option<String>,
    #[arg(long, hide = true)]
    pub parent: Option<u32>,
}

/// What `--tray` asks of the running Files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TrayAction {
    Show,
    NewWindow,
    Disconnect,
    ServeOn,
    ServeOff,
    KeepAwakeOn,
    KeepAwakeOff,
}

/// DESIGN §7.1's exit codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitCode {
    Ok = 0,
    Error = 1,
    Usage = 2,
    NoAnswer = 3,
    ConfigProblems = 4,
    UpdateRefused = 5,
    ElevationRefused = 6,
}

/// Where the print-only flags print (results to stdout, errors to stderr), and the data
/// folder they read.
pub trait CliIo {
    fn out(&mut self, text: &str);
    fn err(&mut self, text: &str);
    fn data_dir(&self) -> io::Result<DataDir>;
}

/// The terminal Files was started from, joined at the first line printed.
#[derive(Default)]
pub struct ConsoleIo {
    joined: bool,
}

impl ConsoleIo {
    fn join(&mut self) {
        if !self.joined {
            self.joined = true;
            files_win::attach_parent_console();
        }
    }
}

impl CliIo for ConsoleIo {
    fn out(&mut self, text: &str) {
        self.join();
        println!("{text}");
    }

    fn err(&mut self, text: &str) {
        self.join();
        eprintln!("{text}");
    }

    fn data_dir(&self) -> io::Result<DataDir> {
        DataDir::resolve()
    }
}

/// What the running Files does with a launch: its own first, or one it was handed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchAction {
    /// Brings Files to the front.
    Front,
    /// Opens a window, at the folder when given.
    NewWindow(Option<String>),
    /// Win+E: a window at Files' Win+E folder (`[explorer] win_e_folder`).
    WinE,
    /// A `files-app://` link (`--uri`), read strictly by the running Files.
    OpenLink(String),
    /// `--viewer <file>` or a `files.viewer:` link: the picture in Files' viewer.
    OpenViewer(String),
    /// `--text <file>` or a `files.text:` link: the file in Files' text editor.
    OpenText(String),
    /// `--pdf <file>`: the PDF in Files' reader.
    OpenPdf(String),
    /// `--book <file>` or a `files.book:` link: the book in Files' books reader.
    OpenBook(String),
    /// A `files.link:<id>` link: Connect… at Link with that PC's id typed, to open or not.
    OpenLinkPrompt(String),
    /// `--tray disconnect`, `serve-on`, `serve-off`, `keep-awake-on` or `keep-awake-off`.
    Tray(TrayAction),
    /// `--update`: the running Files checks now, and installs a newer one once no job runs.
    Update,
    /// Quits, asking first while jobs run.
    Quit,
    /// `--run <id> [--args <json>]` (B-37): the window in front runs the palette command.
    RunCommand { id: String, args: Option<String> },
    /// `--open-tab <path>` (B-37): a new tab in the active pane of the window in front.
    OpenTab(String),
    /// `--select <path>` (B-37): the item shown, selected, in its folder in a new tab.
    Select(String),
}

/// The ids `--run` may name: the main window's palette commands, as
/// `apps/desktop/src/commands/command-ids.test.ts` writes them from the registry.
const COMMAND_IDS: &str = include_str!("../../src/commands/command-ids.json");

fn command_ids() -> Vec<String> {
    serde_json::from_str(COMMAND_IDS).unwrap_or_default()
}

/// Up to three ids closest to `asked`: the fewest edits first, then those sharing its
/// first part ("frame." for "frame.veiw.tiles").
fn closest_ids<'a>(asked: &str, known: &'a [String]) -> Vec<&'a str> {
    let asked = asked.to_lowercase();
    let area = asked.split('.').next().unwrap_or_default();
    let mut scored: Vec<(usize, &str)> = known
        .iter()
        .map(|id| (edit_distance(&asked, id), id.as_str()))
        .filter(|(distance, id)| {
            *distance <= (asked.len() / 3).max(2) || (!area.is_empty() && id.starts_with(area))
        })
        .collect();
    scored.sort();
    scored.into_iter().take(3).map(|(_, id)| id).collect()
}

/// Levenshtein distance over characters.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1)
                .min(row[j] + 1)
                .min(diagonal + usize::from(ca != *cb));
            diagonal = above;
        }
    }
    row[b.len()]
}

/// Checks a launch before it starts or reaches Files: a `--run` id Files doesn't have
/// and `--args` that aren't JSON exit 2 (DESIGN §7.1), a path with nothing at it exits
/// 1, so nothing else runs in their place.
pub fn check_launch(cli: &Cli, io: &mut dyn CliIo) -> Result<(), ExitCode> {
    if let Some(id) = &cli.run {
        let known = command_ids();
        if !known.iter().any(|k| k == id) {
            let closest = closest_ids(id, &known);
            let hint = if closest.is_empty() {
                " The palette (Ctrl+Shift+P) lists every command.".to_owned()
            } else {
                format!(" Did you mean {}?", closest.join(", "))
            };
            io.err(&format!("Files has no command “{id}”.{hint}"));
            return Err(ExitCode::Usage);
        }
        if let Some(args) = &cli.args
            && let Err(e) = serde_json::from_str::<serde_json::Value>(args)
        {
            io.err(&format!("--args isn't JSON: {e}"));
            return Err(ExitCode::Usage);
        }
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    for path in [&cli.open_tab, &cli.select].into_iter().flatten() {
        let full = resolve_folder(path, &cwd);
        if !Path::new(&full).exists() {
            io.err(&format!("There's nothing at “{full}”."));
            return Err(ExitCode::Error);
        }
    }
    Ok(())
}

/// What the window in front is handed for `--run`: the command, as a files-app link's.
pub fn run_answer(id: &str, args: Option<&str>) -> crate::commands::links::LinkAnswer {
    crate::commands::links::LinkAnswer::Command {
        id: id.to_owned(),
        args: args.map(str::to_owned),
    }
}

fn open_tab(folder: &Path, name: Option<&std::ffi::OsStr>) -> crate::commands::links::LinkAnswer {
    crate::commands::links::LinkAnswer::OpenTab {
        folder: folder.display().to_string(),
        name: name.map(|n| n.to_string_lossy().into_owned()),
    }
}

/// What the window in front is handed for `--open-tab <path>`: a folder in a new tab; a
/// file's folder, with the cursor on the file.
pub fn open_tab_answer(path: &Path) -> crate::commands::links::LinkAnswer {
    if path.is_dir() {
        return open_tab(path, None);
    }
    select_answer(path)
}

/// What the window in front is handed for `--select <path>`: its folder in a new tab, the
/// cursor on it, as Explorer's /select shows it; a drive, having no folder above, itself.
pub fn select_answer(path: &Path) -> crate::commands::links::LinkAnswer {
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => open_tab(folder, Some(name)),
        _ => open_tab(path, None),
    }
}

impl Cli {
    /// Flags that print and end, with no Files running.
    pub fn is_print_only(&self) -> bool {
        self.check_config
            || self.select_in_explorer.is_some()
            || self.restore_explorer
            || self.uninstall
    }
}

/// Parses `args`, the program first. Help, the version and mistakes are printed, with the
/// exit code to end on.
pub fn parse_or_print<I, T>(args: I, io: &mut dyn CliIo) -> Result<Cli, ExitCode>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    Cli::try_parse_from(args).map_err(|e| {
        let text = e.to_string();
        if e.use_stderr() {
            io.err(text.trim_end());
            ExitCode::Usage
        } else {
            io.out(text.trim_end());
            ExitCode::Ok
        }
    })
}

/// Runs the print-only flags.
pub fn run_cli(cli: Cli, io: &mut dyn CliIo) -> ExitCode {
    if cli.check_config {
        return check_config(io);
    }
    if let Some(path) = &cli.select_in_explorer {
        return select_in_explorer(path, io);
    }
    if cli.restore_explorer {
        return restore_explorer(io);
    }
    if cli.uninstall {
        return uninstall(io);
    }
    ExitCode::Ok
}

/// `[explorer]` as `--restore-explorer` leaves it, so Settings and the tray agree.
fn turn_switches_off(dir: DataDir) -> Result<(), files_settings::EditError> {
    let settings = files_settings::Settings::load(dir);
    let config = settings.config();
    let explorer = &config.explorer;
    let is_off = !explorer.folders
        && explorer.win_e_opens == files_settings::WinEOpens::Explorer
        && !explorer.tray_holds_win_e
        && !config.captures.snip;
    // Off already: writing would make a config.toml (and a settings folder) for nothing.
    if is_off {
        return Ok(());
    }
    settings
        .set_configs(vec![
            ("explorer.folders", toml_edit::value(false)),
            ("explorer.win_e_opens", toml_edit::value("explorer")),
            ("explorer.tray_holds_win_e", toml_edit::value(false)),
            // Win+Shift+S goes back to Explorer with Win+E.
            ("captures.snip", toml_edit::value(false)),
        ])
        .map(drop)
}

/// What `--uninstall` removes besides the takeover: the files-app link (only while it's
/// Files' own) and the helper's sign-in start.
fn remove_registrations(root: &files_shell::RegRoot) -> Result<(), String> {
    for scheme in crate::commands::links::LINK_SCHEMES {
        files_shell::unregister_scheme(root, scheme).map_err(|e| e.to_string())?;
    }
    files_shell::unregister_picture_app(root, &files_media::picture_extensions())
        .map_err(|e| e.to_string())?;
    files_shell::unregister_pdf_app(root).map_err(|e| e.to_string())?;
    // Which exe it named doesn't matter when it goes.
    files_shell::set_helper_at_login(root, Path::new(""), false).map_err(|e| e.to_string())
}

/// `--uninstall`, which the uninstaller runs once Files is closed: what `--restore-explorer`
/// does, then the files-app link and the helper's sign-in start removed.
fn uninstall(io: &mut dyn CliIo) -> ExitCode {
    let restored = restore_explorer(io);
    if let Err(e) = remove_registrations(&files_shell::RegRoot::user()) {
        io.err(&format!("Windows refused a registry change: {e}"));
        return ExitCode::Error;
    }
    restored
}

/// `--restore-explorer`: Win+E, Win+Shift+S and folder opening back to Explorer, the stub
/// gone.
fn restore_explorer(io: &mut dyn CliIo) -> ExitCode {
    let switched_off = io
        .data_dir()
        .map_err(|e| e.to_string())
        .and_then(|dir| turn_switches_off(dir).map_err(|e| e.to_string()));
    if let Err(e) = switched_off {
        io.err(&format!("Settings weren't changed: {e}"));
    }
    give_back_explorer(
        io,
        &files_shell::Takeover::new(files_shell::RegRoot::user()),
        crate::commands::explorer::restore_explorer,
    )
}

/// Gives Win+Shift+S back through `takeover` (only the S Files added, and its record even
/// when the S was taken out by hand, so none stays behind after uninstalling), then Win+E
/// and folder opening through `restore`, and says so (B-I3, A-M13).
fn give_back_explorer(
    io: &mut dyn CliIo,
    takeover: &files_shell::Takeover,
    restore: impl FnOnce() -> Result<files_shell::RestoreReport, files_core::IpcError>,
) -> ExitCode {
    let had_snip = takeover.snip_key_recorded();
    if let Err(e) = takeover.give_back_snip_key() {
        io.err(&format!("Win+Shift+S wasn't given back: {e}"));
    }
    match restore() {
        Ok(report) if report.values > 0 || had_snip => {
            io.out("Win+E, Win+Shift+S and folder opening are Explorer's again.");
            ExitCode::Ok
        }
        Ok(_) => {
            io.out("Explorer has Win+E, Win+Shift+S and folder opening already.");
            ExitCode::Ok
        }
        Err(e) => {
            io.err(&e.message);
            ExitCode::Error
        }
    }
}

/// `--check-config` (B-5): the problem that stops config.toml loading, and every key Files
/// doesn't know (a typo, as often as not), each as file:line:column.
fn check_config(io: &mut dyn CliIo) -> ExitCode {
    let dir = match io.data_dir() {
        Ok(dir) => dir,
        Err(e) => {
            io.err(&e.to_string());
            return ExitCode::Error;
        }
    };
    let path = dir.config();
    let settings = files_settings::Settings::load(dir);
    let found: Vec<_> = settings
        .problems()
        .into_iter()
        .chain(settings.notes())
        .collect();
    for problem in &found {
        io.err(&problem.to_string());
    }
    if found.is_empty() {
        io.out(&format!("{} is fine.", path.display()));
        ExitCode::Ok
    } else {
        ExitCode::ConfigProblems
    }
}

/// `--select-in-explorer`: Windows Explorer shows the folder with `path` selected.
fn select_in_explorer(path: &str, io: &mut dyn CliIo) -> ExitCode {
    use std::os::windows::process::CommandExt;
    if !std::path::Path::new(path).exists() {
        io.err(&format!("There's nothing at “{path}”."));
        return ExitCode::Error;
    }
    // Explorer reads `/select,` and then the path as one quoted argument.
    let started = std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{path}\""))
        .spawn();
    match started {
        Ok(_) => ExitCode::Ok,
        Err(e) => {
            io.err(&format!("Windows Explorer didn't start: {e}"));
            ExitCode::Error
        }
    }
}

/// What a launch asks the running Files to do.
pub fn launch_action(cli: &Cli) -> LaunchAction {
    if cli.exit {
        return LaunchAction::Quit;
    }
    if cli.update {
        return LaunchAction::Update;
    }
    if cli.win_e {
        return LaunchAction::WinE;
    }
    if let Some(uri) = &cli.uri {
        if let Some(path) = link_path(uri, VIEWER_SCHEME) {
            return LaunchAction::OpenViewer(path);
        }
        if let Some(path) = link_path(uri, TEXT_SCHEME) {
            return LaunchAction::OpenText(path);
        }
        if let Some(id) = link_peer_id(uri) {
            return LaunchAction::OpenLinkPrompt(id);
        }
        return match link_path(uri, BOOK_SCHEME) {
            Some(path) => LaunchAction::OpenBook(path),
            None => LaunchAction::OpenLink(uri.clone()),
        };
    }
    if let Some(file) = &cli.viewer {
        return LaunchAction::OpenViewer(file.clone());
    }
    if let Some(file) = &cli.text {
        return LaunchAction::OpenText(file.clone());
    }
    if let Some(file) = &cli.pdf {
        return LaunchAction::OpenPdf(file.clone());
    }
    if let Some(file) = &cli.book {
        return LaunchAction::OpenBook(file.clone());
    }
    if let Some(id) = &cli.run {
        return LaunchAction::RunCommand {
            id: id.clone(),
            args: cli.args.clone(),
        };
    }
    if let Some(path) = &cli.open_tab {
        return LaunchAction::OpenTab(path.clone());
    }
    if let Some(path) = &cli.select {
        return LaunchAction::Select(path.clone());
    }
    match cli.tray {
        Some(TrayAction::Show) => return LaunchAction::Front,
        Some(TrayAction::NewWindow) => return LaunchAction::NewWindow(None),
        Some(action) => return LaunchAction::Tray(action),
        None => {}
    }
    if cli.new_window || cli.folder.is_some() {
        return LaunchAction::NewWindow(cli.folder.as_deref().map(shell_folder));
    }
    LaunchAction::Front
}

/// The scheme of viewer links (DESIGN §7.5), registered with Files' links on opt-in.
pub const VIEWER_SCHEME: &str = "files.viewer";
/// The scheme of text links (DESIGN §0), registered with Files' links on opt-in.
pub const TEXT_SCHEME: &str = "files.text";

/// The scheme of book links (DESIGN §7.5), registered with Files' links on opt-in.
pub const BOOK_SCHEME: &str = "files.book";

/// The scheme of Link links (DESIGN §7.5), registered with Files' links on opt-in.
pub const LINK_SCHEME: &str = "files.link";

/// The PC a `files.link:<id>` link names: a Link id (16 of the letters a to z and digits
/// 2 to 7), lowercased; None for anything else, an address included, since a web page
/// could point the prompt at any PC.
fn link_peer_id(uri: &str) -> Option<String> {
    let scheme = format!("{LINK_SCHEME}:");
    let head = uri.get(..scheme.len())?;
    if !head.eq_ignore_ascii_case(&scheme) {
        return None;
    }
    let id = uri[scheme.len()..].trim_matches('/').to_ascii_lowercase();
    let is_id = id.len() == 16
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b));
    is_id.then_some(id)
}

/// The file a `<scheme>:<path>` link (files.viewer:, files.text:, files.book:) names,
/// percent-escapes undone; None unless it names a full path on one of this PC's drives.
/// A link can come from any web page (DESIGN 7.5), and a share (`\\host\...`) or a
/// device (`\\.\pipe\...`) would make Windows reach out to it, handing a stranger's
/// server the user's sign-in.
fn link_path(uri: &str, scheme: &str) -> Option<String> {
    let scheme = format!("{scheme}:");
    let head = uri.get(..scheme.len())?;
    if !head.eq_ignore_ascii_case(&scheme) {
        return None;
    }
    let rest = uri[scheme.len()..].trim_start_matches('/');
    let path = percent_decoded(rest)?;
    let is_on_a_drive = matches!(
        Path::new(&path).components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    );
    (is_on_a_drive && Path::new(&path).is_absolute()).then_some(path)
}

/// `text` with `%XX` escapes undone; None when they don't make UTF-8.
pub(crate) fn percent_decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && let Some(hex) = text.get(at + 1..at + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// A folder from the command line, made absolute from `cwd`, the launch's working folder.
pub fn resolve_folder(folder: &str, cwd: &Path) -> String {
    let path = Path::new(folder);
    if path.is_absolute() {
        return folder.to_owned();
    }
    // GetFullPathNameW folds the `.` and `..` away.
    std::path::absolute(cwd.join(path))
        .map_or_else(|_| folder.to_owned(), |full| full.display().to_string())
}

/// `folder` as the shell meant it: `"C:\"` reaches Files as `C:"`, its backslash having
/// escaped the closing quote.
fn shell_folder(folder: &str) -> String {
    match folder.strip_suffix('"') {
        Some(rest) if !rest.contains('"') && !rest.ends_with('\\') => format!("{rest}\\"),
        Some(rest) if !rest.contains('"') => rest.to_owned(),
        _ => folder.to_owned(),
    }
}

/// Whether a first launch opens just the window it asks for (a folder, or Win+E when it
/// opens Files) rather than last time's windows as well.
pub fn opens_just_its_window(action: &LaunchAction, win_e_opens_files: bool) -> bool {
    match action {
        LaunchAction::NewWindow(_) => true,
        LaunchAction::WinE => win_e_opens_files,
        _ => false,
    }
}

/// Whether a first launch opens only a reader (`--pdf`, `--book`): last time's windows
/// stay as they were and come back on the next launch that asks for Files (final review
/// F39), as a picture app opens just its picture.
pub fn opens_only_its_reader(action: &LaunchAction) -> bool {
    matches!(action, LaunchAction::OpenPdf(_) | LaunchAction::OpenBook(_))
}

/// What `--exit` adds while Files holds Win+E and folder opening (Gotcha 7, for Files and
/// its handoff stub).
pub fn exit_warning(takeover_on: bool) -> Option<&'static str> {
    takeover_on.then_some(
        "Files still opens Win+E and folders after it quits, through its handoff stub. To give them back to Explorer, run files.exe --restore-explorer, or turn it off in Settings > Windows.",
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[derive(Default)]
    struct Captured {
        out: String,
        err: String,
        dir: Option<PathBuf>,
    }

    impl CliIo for Captured {
        fn out(&mut self, text: &str) {
            self.out.push_str(text);
            self.out.push('\n');
        }

        fn err(&mut self, text: &str) {
            self.err.push_str(text);
            self.err.push('\n');
        }

        fn data_dir(&self) -> io::Result<DataDir> {
            Ok(DataDir::at(self.dir.clone().expect("a data folder")))
        }
    }

    fn parse(args: &[&str]) -> Cli {
        let all = std::iter::once("files").chain(args.iter().copied());
        parse_or_print(all, &mut Captured::default()).expect("parses")
    }

    #[test]
    fn select_equals_form_is_accepted() {
        // B-37: --select reveals in Files; --select-in-explorer keeps Explorer's way.
        assert_eq!(
            parse(&[r"--select-in-explorer=C:\x"])
                .select_in_explorer
                .as_deref(),
            Some(r"C:\x")
        );
        for cli in [parse(&[r"--select=C:\x"]), parse(&["--select", r"C:\x"])] {
            assert_eq!(cli.select.as_deref(), Some(r"C:\x"));
            assert_eq!(cli.select_in_explorer, None);
            assert!(!cli.is_print_only(), "Files reveals it, not Explorer");
        }
    }

    #[test]
    fn run_forwards_a_known_id() {
        let cli = parse(&["--run", "frame.view.tiles"]);
        assert_eq!(
            launch_action(&cli),
            LaunchAction::RunCommand {
                id: "frame.view.tiles".to_owned(),
                args: None
            }
        );
        assert_eq!(check_launch(&cli, &mut Captured::default()), Ok(()));
        let with_args = parse(&["--run", "frame.view.tiles", "--args", r#"{"n":1}"#]);
        assert_eq!(
            launch_action(&with_args),
            LaunchAction::RunCommand {
                id: "frame.view.tiles".to_owned(),
                args: Some(r#"{"n":1}"#.to_owned())
            }
        );
        assert_eq!(check_launch(&with_args, &mut Captured::default()), Ok(()));
        // The running Files hands it to the window in front, as a files-app link's command.
        assert_eq!(
            run_answer("frame.view.tiles", Some(r#"{"n":1}"#)),
            crate::commands::links::LinkAnswer::Command {
                id: "frame.view.tiles".to_owned(),
                args: Some(r#"{"n":1}"#.to_owned())
            }
        );
    }

    #[test]
    fn unknown_command_id_exits_2_with_suggestions() {
        let cli = parse(&["--run", "frame.view.tile"]);
        let mut io = Captured::default();
        assert_eq!(check_launch(&cli, &mut io), Err(ExitCode::Usage));
        assert!(io.err.contains("frame.view.tile"), "{}", io.err);
        assert!(
            io.err.contains("frame.view.tiles"),
            "the closest ids are offered: {}",
            io.err
        );
        assert_eq!(io.out, "", "nothing else is printed");
        // A name nothing resembles still exits 2, with no command run in its place.
        let mut io = Captured::default();
        assert_eq!(
            check_launch(&parse(&["--run", "zzzz"]), &mut io),
            Err(ExitCode::Usage)
        );
        assert!(io.err.contains("zzzz"), "{}", io.err);
        // Arguments that aren't JSON are refused the same way.
        let mut io = Captured::default();
        let bad = parse(&["--run", "frame.view.tiles", "--args", "{nope"]);
        assert_eq!(check_launch(&bad, &mut io), Err(ExitCode::Usage));
        assert!(io.err.contains("--args"), "{}", io.err);
        // --args without --run is a usage mistake clap catches.
        let all = ["files", "--args", "{}"];
        assert_eq!(
            parse_or_print(all, &mut Captured::default()).err(),
            Some(ExitCode::Usage)
        );
    }

    #[test]
    fn open_tab_and_select_forward() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("sub");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let folder_text = folder.display().to_string();
        let file_text = file.display().to_string();
        let open = parse(&["--open-tab", &folder_text]);
        assert_eq!(
            launch_action(&open),
            LaunchAction::OpenTab(folder_text.clone())
        );
        assert_eq!(check_launch(&open, &mut Captured::default()), Ok(()));
        let select = parse(&[&format!("--select={file_text}")]);
        assert_eq!(
            launch_action(&select),
            LaunchAction::Select(file_text.clone())
        );
        assert_eq!(check_launch(&select, &mut Captured::default()), Ok(()));
        // What the window in front is handed: a folder opens in a new tab; a file opens
        // its folder with the cursor on it; --select shows the item in its folder.
        use crate::commands::links::LinkAnswer;
        let tab = |folder: &std::path::Path, name: Option<&str>| LinkAnswer::OpenTab {
            folder: folder.display().to_string(),
            name: name.map(str::to_owned),
        };
        assert_eq!(open_tab_answer(&folder), tab(&folder, None));
        assert_eq!(open_tab_answer(&file), tab(&folder, Some("a.txt")));
        assert_eq!(select_answer(&file), tab(&folder, Some("a.txt")));
        assert_eq!(select_answer(&folder), tab(dir.path(), Some("sub")));
        // A drive has no folder above it: it opens itself.
        assert_eq!(
            select_answer(std::path::Path::new(r"C:\")),
            tab(std::path::Path::new(r"C:\"), None)
        );
        // Nothing at the path: said, exit 1, and nothing reaches Files.
        let gone = dir.path().join("gone").display().to_string();
        for cli in [parse(&["--open-tab", &gone]), parse(&["--select", &gone])] {
            let mut io = Captured::default();
            assert_eq!(check_launch(&cli, &mut io), Err(ExitCode::Error));
            assert!(io.err.contains("gone"), "{}", io.err);
        }
    }

    #[test]
    fn uninstalling_takes_out_the_link_and_the_sign_in_start() {
        /// Removes the test's sandbox however the test ends.
        struct Sandbox(files_shell::RegRoot);
        impl Drop for Sandbox {
            fn drop(&mut self) {
                let _ = self.0.remove_sandbox();
            }
        }
        let sandbox = Sandbox(files_shell::RegRoot::sandbox("uninstall"));
        let root = &sandbox.0;
        let files = std::path::Path::new(r"C:\Users\me\AppData\Local\Files\files.exe");
        files_shell::register_scheme(root, "files-app", files).unwrap();
        files_shell::register_scheme(root, BOOK_SCHEME, files).unwrap();
        files_shell::register_pdf_app(root, files).unwrap();
        files_shell::set_helper_at_login(root, files, true).unwrap();
        remove_registrations(root).unwrap();
        assert!(!files_shell::scheme_is_ours(root, "files-app"));
        assert!(!files_shell::scheme_is_ours(root, BOOK_SCHEME));
        assert!(!files_shell::pdf_app_registered(root));
        assert_eq!(files_shell::helper_at_login(root).unwrap(), None);
    }

    #[test]
    fn restoring_explorer_writes_no_settings_it_does_not_need() {
        let dir = tempfile::tempdir().unwrap();
        turn_switches_off(DataDir::at(dir.path().to_path_buf())).unwrap();
        assert!(
            !dir.path().join("config.toml").exists(),
            "the switches are off already: nothing to write"
        );
    }

    #[test]
    fn restoring_explorer_turns_the_switches_off() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("config.toml"),
            "[explorer]\nfolders = true\nwin_e_opens = \"files\"\ntray_holds_win_e = true\n",
        )
        .unwrap();
        turn_switches_off(DataDir::at(dir.path().to_path_buf())).unwrap();
        let settings = files_settings::Settings::load(DataDir::at(dir.path().to_path_buf()));
        let explorer = &settings.config().explorer;
        assert!(!explorer.folders && !explorer.tray_holds_win_e);
        assert_eq!(explorer.win_e_opens, files_settings::WinEOpens::Explorer);
    }

    #[test]
    fn restoring_explorer_turns_the_snip_key_off_too() {
        // Win+Shift+S is Explorer's key as much as Win+E is (DESIGN 7.11, FR-16).
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), "[captures]\nsnip = true\n").unwrap();
        turn_switches_off(DataDir::at(dir.path().to_path_buf())).unwrap();
        let settings = files_settings::Settings::load(DataDir::at(dir.path().to_path_buf()));
        assert!(!settings.config().captures.snip);
    }

    #[test]
    fn check_config_reports_line_and_column_and_exits_4() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), "[look]\ntheme = dark\n").unwrap();
        let mut io = Captured {
            dir: Some(dir.path().to_path_buf()),
            ..Captured::default()
        };
        assert_eq!(
            run_cli(parse(&["--check-config"]), &mut io),
            ExitCode::ConfigProblems
        );
        assert!(io.err.contains("config.toml:2:9"), "{}", io.err);
        assert!(io.out.is_empty(), "{}", io.out);
    }

    #[test]
    fn version_prints_to_stdout() {
        let mut io = Captured::default();
        let ended = parse_or_print(["files", "--version"], &mut io).unwrap_err();
        assert_eq!(ended, ExitCode::Ok);
        assert!(io.out.contains(env!("CARGO_PKG_VERSION")), "{}", io.out);
        assert!(io.err.is_empty(), "{}", io.err);
    }

    #[test]
    fn unknown_flag_exits_2() {
        let mut io = Captured::default();
        let ended = parse_or_print(["files", "--frobnicate"], &mut io).unwrap_err();
        assert_eq!(ended, ExitCode::Usage);
        assert!(io.err.contains("--frobnicate"), "{}", io.err);
    }

    #[test]
    fn a_quoted_drive_root_from_a_terminal_arrives_whole() {
        // `files "C:\"` reaches Files as `C:"`: the backslash escaped the quote.
        assert_eq!(
            launch_action(&parse(&[r#"C:""#])),
            LaunchAction::NewWindow(Some(r"C:\".to_owned()))
        );
    }

    #[test]
    fn relative_folders_open_from_where_the_launch_was_made() {
        let cwd = Path::new(r"C:\work");
        assert_eq!(resolve_folder(".", cwd), r"C:\work");
        assert_eq!(resolve_folder("src", cwd), r"C:\work\src");
        assert_eq!(resolve_folder(r"..\other", cwd), r"C:\other");
        assert_eq!(resolve_folder(r"D:\y", cwd), r"D:\y");
        assert_eq!(resolve_folder(r"\\server\share", cwd), r"\\server\share");
    }

    #[test]
    fn a_cold_start_for_a_folder_opens_just_that_window() {
        assert!(opens_just_its_window(
            &LaunchAction::NewWindow(Some(r"D:\x".into())),
            true
        ));
        assert!(opens_just_its_window(&LaunchAction::WinE, true));
        assert!(
            !opens_just_its_window(&LaunchAction::WinE, false),
            "Win+E is Explorer's"
        );
        assert!(
            !opens_just_its_window(&LaunchAction::Front, true),
            "a plain start"
        );
        assert!(!opens_just_its_window(
            &LaunchAction::OpenLink("files-app://settings".into()),
            true
        ));
    }

    /// A registry sandbox of the test's own, removed however the test ends: the real
    /// DisabledHotkeys is never read or written (privacy rule 4).
    struct Sandbox(files_shell::RegRoot);

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = self.0.remove_sandbox();
        }
    }

    #[test]
    fn restoring_explorer_gives_back_win_shift_s_and_says_so() {
        // Even an S taken out by hand clears Files' record (else it stays behind after
        // uninstalling), and the output names Win+Shift+S beside Win+E (B-I3, A-M13).
        let sandbox = Sandbox(files_shell::RegRoot::sandbox("cli-snip"));
        let root = &sandbox.0;
        let takeover = files_shell::Takeover::new(root.clone());
        takeover.take_snip_key().unwrap();
        files_win::hkcu_delete_value(&root.path(files_shell::ADVANCED), files_shell::HOTKEYS)
            .unwrap();
        let mut io = Captured::default();
        let code = give_back_explorer(&mut io, &takeover, || {
            Ok(files_shell::RestoreReport {
                values: 2,
                ..Default::default()
            })
        });
        assert_eq!(code, ExitCode::Ok);
        assert!(!files_win::hkcu_key_exists(
            &root.path(files_shell::SNIP_RECORD)
        ));
        assert!(
            io.out
                .contains("Win+E, Win+Shift+S and folder opening are Explorer's again."),
            "{}",
            io.out
        );
    }

    #[test]
    fn a_first_launch_for_a_pdf_or_book_opens_only_its_reader() {
        assert!(opens_only_its_reader(&LaunchAction::OpenPdf(
            r"C:\docs\manual.pdf".into()
        )));
        assert!(opens_only_its_reader(&LaunchAction::OpenBook(
            r"C:\books\novel.epub".into()
        )));
        // A plain start, a folder or a picture bring Files' windows as they always did.
        for other in [
            LaunchAction::Front,
            LaunchAction::NewWindow(None),
            LaunchAction::OpenViewer(r"C:\photo.jpg".into()),
        ] {
            assert!(!opens_only_its_reader(&other), "{other:?}");
        }
    }

    #[test]
    fn a_link_carries_nothing_but_itself() {
        // A launcher that doesn't escape the link could append flags to `--uri "%1"`.
        for smuggled in ["--uninstall", "--restore-explorer", "--exit", "--update"] {
            let args = ["files", "--uri", "files-app://settings", smuggled];
            assert!(Cli::try_parse_from(args).is_err(), "{smuggled}");
        }
        assert!(Cli::try_parse_from(["files", "--uri", "files-app://settings"]).is_ok());
    }

    #[test]
    fn a_picture_opens_in_the_viewer_from_the_flag_or_a_viewer_link() {
        assert_eq!(
            launch_action(&parse(&["--viewer", r"D:\photos\a.jpg"])),
            LaunchAction::OpenViewer(r"D:\photos\a.jpg".to_owned())
        );
        // As Windows hands a files.viewer: link over, spaces escaped or not.
        assert_eq!(
            launch_action(&parse(&["--uri", "files.viewer:D:%5Cmy%20photos%5Ca.jpg"])),
            LaunchAction::OpenViewer(r"D:\my photos\a.jpg".to_owned())
        );
        assert_eq!(
            launch_action(&parse(&["--uri", r"FILES.VIEWER:C:\a b.png"])),
            LaunchAction::OpenViewer(r"C:\a b.png".to_owned())
        );
        // Only a full path opens: anything else is an unknown link, as before.
        assert_eq!(
            launch_action(&parse(&["--uri", "files.viewer:a.png"])),
            LaunchAction::OpenLink("files.viewer:a.png".to_owned())
        );
        // A link may come from any web page (DESIGN 7.5): a share or a device would make
        // Windows reach out to it, so only this PC's own drives open.
        for uri in [
            r"files.viewer:\\host\share\a.jpg",
            "files.viewer:%5C%5Chost%5Cshare%5Ca.jpg",
            r"files.viewer:\\?\UNC\host\share\a.jpg",
            r"files.viewer:\\.\pipe\x",
            r"files.viewer:\\?\GLOBALROOT\Device\x",
        ] {
            assert_eq!(
                launch_action(&parse(&["--uri", uri])),
                LaunchAction::OpenLink(uri.to_owned()),
                "{uri}"
            );
        }
        assert_eq!(
            launch_action(&parse(&["--uri", r"files.viewer:\\?\C:\a.png"])),
            LaunchAction::OpenViewer(r"\\?\C:\a.png".to_owned())
        );
        // A picture on a share still opens from its own file type (not a web page).
        assert_eq!(
            launch_action(&parse(&["--viewer", r"\\host\share\a.jpg"])),
            LaunchAction::OpenViewer(r"\\host\share\a.jpg".to_owned())
        );
        // A first launch for a picture opens last time's windows too (a ruling).
        assert!(!opens_just_its_window(
            &LaunchAction::OpenViewer(r"C:\a.png".into()),
            false
        ));
    }

    #[test]
    fn a_text_file_opens_in_the_editor_from_the_flag_or_a_text_link() {
        assert_eq!(
            launch_action(&parse(&["--text", r"C:\src\notes.md"])),
            LaunchAction::OpenText(r"C:\src\notes.md".to_owned())
        );
        assert_eq!(
            launch_action(&parse(&["--uri", "files.text:C:%5Cmy%20docs%5Ca.txt"])),
            LaunchAction::OpenText(r"C:\my docs\a.txt".to_owned())
        );
        // The viewer's rules hold: a full path on this PC's own drives, or nothing opens.
        for uri in ["files.text:notes.md", r"files.text:\\host\share\a.txt"] {
            assert_eq!(
                launch_action(&parse(&["--uri", uri])),
                LaunchAction::OpenLink(uri.to_owned()),
                "{uri}"
            );
        }
    }

    #[test]
    fn a_pdf_opens_in_the_reader_from_the_flag() {
        assert_eq!(
            launch_action(&parse(&["--pdf", r"D:\books\manual.pdf"])),
            LaunchAction::OpenPdf(r"D:\books\manual.pdf".to_owned())
        );
        // Like a picture's, a first launch for a PDF opens last time's windows too.
        assert!(!opens_just_its_window(
            &LaunchAction::OpenPdf(r"C:\a.pdf".into()),
            false
        ));
    }

    #[test]
    fn a_book_opens_in_the_reader_from_the_flag_or_a_book_link() {
        assert_eq!(
            launch_action(&parse(&["--book", r"D:\books\novel.epub"])),
            LaunchAction::OpenBook(r"D:\books\novel.epub".to_owned())
        );
        assert_eq!(
            launch_action(&parse(&[
                "--uri",
                "files.book:D:%5Cmy%20books%5Cnovel.epub"
            ])),
            LaunchAction::OpenBook(r"D:\my books\novel.epub".to_owned())
        );
        // Like a viewer link, a book link opens only a full path on this PC's drives.
        for uri in [
            "files.book:novel.epub",
            r"files.book:\\host\share\novel.epub",
            r"files.book:\\.\pipe\x",
        ] {
            assert_eq!(
                launch_action(&parse(&["--uri", uri])),
                LaunchAction::OpenLink(uri.to_owned()),
                "{uri}"
            );
        }
        assert!(!opens_just_its_window(
            &LaunchAction::OpenBook(r"C:\a.epub".into()),
            false
        ));
    }

    #[test]
    fn a_link_launch_hands_over_the_link_as_given() {
        assert_eq!(
            launch_action(&parse(&["--uri", "files-app://settings"])),
            LaunchAction::OpenLink("files-app://settings".to_owned())
        );
    }

    #[test]
    fn a_handed_launch_opens_what_it_names() {
        assert_eq!(launch_action(&parse(&[])), LaunchAction::Front);
        assert_eq!(
            launch_action(&parse(&[r"D:\photos"])),
            LaunchAction::NewWindow(Some(r"D:\photos".to_owned()))
        );
        assert_eq!(
            launch_action(&parse(&["--new-window"])),
            LaunchAction::NewWindow(None)
        );
        assert_eq!(launch_action(&parse(&["--exit"])), LaunchAction::Quit);
        assert_eq!(
            launch_action(&parse(&["--tray", "show"])),
            LaunchAction::Front
        );
        assert_eq!(
            launch_action(&parse(&["--tray", "new-window"])),
            LaunchAction::NewWindow(None)
        );
        assert_eq!(launch_action(&parse(&["--win-e"])), LaunchAction::WinE);
        assert!(parse(&["--restore-explorer"]).is_print_only());
        assert!(parse(&["--uninstall"]).is_print_only());
        assert_eq!(launch_action(&parse(&["--update"])), LaunchAction::Update);
    }

    #[test]
    fn a_link_link_opens_the_connect_prompt_for_an_id_only() {
        // DESIGN 7.5: files.link:<peer-id> opens the Link connect prompt for that PC; it
        // connects nowhere by itself, since any web page can open it.
        // An id is 16 of base32's letters and digits 2 to 7.
        assert_eq!(
            launch_action(&parse(&["--uri", "files.link:abcdefgh234567ab"])),
            LaunchAction::OpenLinkPrompt("abcdefgh234567ab".to_owned())
        );
        assert_eq!(
            launch_action(&parse(&["--uri", "FILES.LINK:ABCDEFGH234567AB/"])),
            LaunchAction::OpenLinkPrompt("abcdefgh234567ab".to_owned()),
            "as a browser may hand it over"
        );
        // Anything but an id is a link Files doesn't know: an address could point the
        // prompt at a stranger's PC.
        for uri in [
            "files.link:abcd",
            "files.link:abcdefgh234567a!",
            "files.link:abcdefgh234567ab2",
            "files.link:abcdefgh23456789",
            "files.link:192.168.1.20",
            "files.link:",
        ] {
            assert_eq!(
                launch_action(&parse(&["--uri", uri])),
                LaunchAction::OpenLink(uri.to_owned()),
                "{uri}"
            );
        }
    }

    #[test]
    fn the_trays_link_choices_reach_the_running_files() {
        for (name, action) in [
            ("disconnect", TrayAction::Disconnect),
            ("serve-on", TrayAction::ServeOn),
            ("serve-off", TrayAction::ServeOff),
            ("keep-awake-on", TrayAction::KeepAwakeOn),
            ("keep-awake-off", TrayAction::KeepAwakeOff),
        ] {
            assert_eq!(
                launch_action(&parse(&["--tray", name])),
                LaunchAction::Tray(action),
                "{name}"
            );
        }
    }

    #[test]
    fn exit_warns_while_files_holds_win_e() {
        assert!(exit_warning(true).is_some_and(|w| w.contains("--restore-explorer")));
        assert_eq!(exit_warning(false), None);
    }
}
