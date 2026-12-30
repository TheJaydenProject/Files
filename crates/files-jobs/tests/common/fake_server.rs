//! A server held in memory for the remote job tests (review G12), keeping the real
//! servers' rules: a download says the bytes it read, links are links (a walk or a delete
//! never goes through one), a rename never replaces, and a partial file is made anew only
//! when nothing has its name.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use files_core::{ErrorCode, IpcError};
use files_jobs::{RemoteItem, RemoteSide};

/// A server file's time in these tests: 2026-01-01, in milliseconds.
pub const SERVER_TIME: i64 = 1_767_225_600_000;

#[derive(Clone, Debug)]
pub enum Node {
    File {
        data: Vec<u8>,
        mtime: i64,
    },
    Dir,
    /// A symbolic link to the path it holds.
    Link(String),
}

pub type Hook = Box<dyn Fn(&FakeServer) + Send>;
/// Told how many entries a tree delete has removed so far.
pub type RemovedHook = Box<dyn Fn(u64) + Send>;

#[derive(Default)]
pub struct FakeServer {
    pub nodes: Mutex<BTreeMap<String, Node>>,
    /// Partial files by their own paths.
    pub partials: Mutex<BTreeMap<String, Vec<u8>>>,
    /// The next N uploads drop half way, leaving their partial.
    pub drops: AtomicU32,
    /// The next N uploads end one byte short.
    pub shorts: AtomicU32,
    /// The next N downloads drop half way.
    pub download_drops: AtomicU32,
    /// Bytes a download goes on sending past the file's end, as a file still written does.
    pub grow: AtomicU64,
    /// Bytes `partial_size` says beyond what a partial holds.
    pub partial_extra: AtomicU64,
    /// The next N renames fail (the connection drops).
    pub rename_fails: AtomicU32,
    /// Path to the times `stat` fails on it (the connection drops).
    pub stat_fails: Mutex<HashMap<String, u32>>,
    /// Path to the times `remove_file` is refused on it (`u32::MAX`: always).
    pub remove_fails: Mutex<HashMap<String, u32>>,
    /// Where each upload began.
    pub starts: Mutex<Vec<u64>>,
    /// Where each download began.
    pub download_froms: Mutex<Vec<u64>>,
    pub marked: Mutex<Vec<PathBuf>>,
    pub times_set: Mutex<Vec<(String, i64)>>,
    /// Runs half way through each transfer.
    pub at_half: Mutex<Option<Hook>>,
    /// Runs after each entry a tree delete removes, with how many it has removed.
    pub at_removed: Mutex<Option<RemovedHook>>,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn name_of(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

fn is_under(path: &str, folder: &str) -> bool {
    path.starts_with(&format!("{folder}/"))
}

fn dropped() -> IpcError {
    IpcError::new(ErrorCode::RemoteDown, "The connection dropped.").retryable()
}

fn stopped() -> IpcError {
    IpcError::new(ErrorCode::Cancelled, "Stopped.")
}

fn not_found(path: &str) -> IpcError {
    IpcError::new(ErrorCode::NotFound, format!("{path} isn't there."))
}

fn taken(path: &str) -> IpcError {
    IpcError::new(ErrorCode::Invalid, format!("{path} is there."))
}

fn at(from: u64, len: usize) -> usize {
    usize::try_from(from).unwrap_or(usize::MAX).min(len)
}

impl FakeServer {
    /// Files by path and text; a path ending in `/` is an empty folder, and a text that
    /// starts with `->` makes a link to the path after it.
    pub fn with(files: &[(&str, &str)]) -> Arc<Self> {
        let server = Self::default();
        {
            let mut nodes = server.nodes.lock().unwrap();
            for (path, text) in files {
                let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
                let mut folder = String::new();
                for part in &parts[..parts.len() - 1] {
                    folder = format!("{folder}/{part}");
                    nodes.entry(folder.clone()).or_insert(Node::Dir);
                }
                let node = if path.ends_with('/') {
                    Node::Dir
                } else if let Some(target) = text.strip_prefix("->") {
                    Node::Link(target.to_owned())
                } else {
                    Node::File {
                        data: text.as_bytes().to_vec(),
                        mtime: SERVER_TIME,
                    }
                };
                nodes.insert(format!("/{}", path.trim_matches('/')), node);
            }
        }
        Arc::new(server)
    }

    pub fn text(&self, path: &str) -> Option<String> {
        match self.nodes.lock().unwrap().get(path) {
            Some(Node::File { data, .. }) => Some(String::from_utf8_lossy(data).into_owned()),
            _ => None,
        }
    }

    /// Writes a file as someone on the server does: a newer time.
    pub fn put(&self, path: &str, text: &str) {
        self.nodes.lock().unwrap().insert(
            path.to_owned(),
            Node::File {
                data: text.as_bytes().to_vec(),
                mtime: SERVER_TIME + 60_000,
            },
        );
    }

    pub fn paths(&self) -> Vec<String> {
        self.nodes.lock().unwrap().keys().cloned().collect()
    }

    fn halfway(&self) {
        // Taken out while it runs, so it may use the server.
        let hook = self.at_half.lock().unwrap().take();
        if let Some(hook) = hook {
            hook(self);
            let mut slot = self.at_half.lock().unwrap();
            if slot.is_none() {
                *slot = Some(hook);
            }
        }
    }

    fn fails(counts: &Mutex<HashMap<String, u32>>, path: &str) -> bool {
        let mut counts = counts.lock().unwrap();
        match counts.get_mut(path) {
            Some(n) if *n > 0 => {
                if *n != u32::MAX {
                    *n -= 1;
                }
                true
            }
            _ => false,
        }
    }

    /// What `path` holds, through a link at its end (one link deep).
    fn resolved(nodes: &BTreeMap<String, Node>, path: &str) -> Option<(String, Node)> {
        match nodes.get(path)? {
            Node::Link(target) => nodes.get(target).map(|n| (target.clone(), n.clone())),
            node => Some((path.to_owned(), node.clone())),
        }
    }

    fn item_of(nodes: &BTreeMap<String, Node>, path: &str, node: &Node) -> RemoteItem {
        match node {
            Node::File { data, mtime } => RemoteItem {
                name: name_of(path),
                is_dir: false,
                is_link: false,
                size: data.len() as u64,
                modified_ms: *mtime,
            },
            Node::Dir => RemoteItem {
                name: name_of(path),
                is_dir: true,
                is_link: false,
                size: 0,
                modified_ms: SERVER_TIME,
            },
            Node::Link(target) => RemoteItem {
                name: name_of(path),
                is_dir: matches!(nodes.get(target), Some(Node::Dir)),
                is_link: true,
                size: target.len() as u64,
                modified_ms: SERVER_TIME,
            },
        }
    }

    fn children(nodes: &BTreeMap<String, Node>, folder: &str) -> Vec<String> {
        nodes
            .keys()
            .filter(|p| is_under(p, folder) && !p[folder.len() + 1..].contains('/'))
            .cloned()
            .collect()
    }
}

impl RemoteSide for FakeServer {
    fn host(&self) -> String {
        "box.lan".to_owned()
    }

    fn can_resume(&self) -> bool {
        true
    }

    fn stat(&self, path: &str) -> Result<RemoteItem, IpcError> {
        if Self::fails(&self.stat_fails, path) {
            return Err(dropped());
        }
        let nodes = self.nodes.lock().unwrap();
        let node = nodes.get(path).ok_or_else(|| not_found(path))?;
        Ok(Self::item_of(&nodes, path, node))
    }

    fn stat_target(&self, path: &str) -> Result<RemoteItem, IpcError> {
        let nodes = self.nodes.lock().unwrap();
        let (real, node) = Self::resolved(&nodes, path).ok_or_else(|| not_found(path))?;
        let mut item = Self::item_of(&nodes, &real, &node);
        item.name = name_of(path);
        Ok(item)
    }

    fn list(&self, path: &str) -> Result<Vec<RemoteItem>, IpcError> {
        let nodes = self.nodes.lock().unwrap();
        let (folder, node) = Self::resolved(&nodes, path).ok_or_else(|| not_found(path))?;
        if !matches!(node, Node::Dir) {
            return Err(IpcError::new(
                ErrorCode::Invalid,
                format!("{path} isn't a folder."),
            ));
        }
        Ok(Self::children(&nodes, &folder)
            .iter()
            .map(|p| Self::item_of(&nodes, p, &nodes[p]))
            .collect())
    }

    fn download(
        &self,
        path: &str,
        local: &Path,
        from: u64,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<u64, IpcError> {
        self.download_froms.lock().unwrap().push(from);
        let data = {
            let nodes = self.nodes.lock().unwrap();
            match Self::resolved(&nodes, path) {
                Some((_, Node::File { data, .. })) => data,
                Some(_) => {
                    return Err(IpcError::new(
                        ErrorCode::Invalid,
                        format!("{path} is a folder."),
                    ));
                }
                None => return Err(not_found(path)),
            }
        };
        let rest = &data[at(from, data.len())..];
        let mut file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(from > 0)
            .truncate(from == 0)
            .open(local)
            .map_err(IpcError::from)?;
        let half = rest.len() / 2;
        file.write_all(&rest[..half]).map_err(IpcError::from)?;
        self.halfway();
        if !watch(half as u64) {
            return Err(stopped());
        }
        if self.download_drops.load(Ordering::SeqCst) > 0 {
            self.download_drops.fetch_sub(1, Ordering::SeqCst);
            return Err(dropped());
        }
        file.write_all(&rest[half..]).map_err(IpcError::from)?;
        let mut read = rest.len() as u64;
        let grow = self.grow.load(Ordering::SeqCst);
        let mut sent = 0u64;
        while sent < grow {
            let n = usize::try_from(grow - sent).unwrap_or(4096).min(4096);
            file.write_all(&vec![b'+'; n]).map_err(IpcError::from)?;
            sent += n as u64;
            read += n as u64;
            if !watch(read) {
                return Err(stopped());
            }
        }
        watch(read);
        Ok(from + read)
    }

    fn partial_size(&self, partial: &str) -> u64 {
        let extra = self.partial_extra.load(Ordering::SeqCst);
        self.partials
            .lock()
            .unwrap()
            .get(partial)
            .map_or(0, |p| p.len() as u64 + extra)
    }

    fn upload_into(
        &self,
        local: &Path,
        partial: &str,
        path: &str,
        from: u64,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), IpcError> {
        self.starts.lock().unwrap().push(from);
        let bytes = fs::read(local).map_err(IpcError::from)?;
        let mut data = if from == 0 {
            // Made anew, never over another file (SFTP's EXCLUDE).
            let in_nodes = self.nodes.lock().unwrap().contains_key(partial);
            let mut partials = self.partials.lock().unwrap();
            if in_nodes || partials.contains_key(partial) {
                return Err(taken(partial));
            }
            partials.insert(partial.to_owned(), Vec::new());
            Vec::new()
        } else {
            let held = self.partials.lock().unwrap().get(partial).cloned();
            held.ok_or_else(|| not_found(partial))?
        };
        if (data.len() as u64) < from {
            return Err(IpcError::new(
                ErrorCode::Internal,
                "The upload resumed past what its partial file holds.",
            ));
        }
        data.truncate(at(from, data.len()));
        let rest = &bytes[at(from, bytes.len())..];
        let half = rest.len() / 2;
        data.extend_from_slice(&rest[..half]);
        self.partials
            .lock()
            .unwrap()
            .insert(partial.to_owned(), data.clone());
        self.halfway();
        if !watch(half as u64) {
            return Err(stopped());
        }
        if self.drops.load(Ordering::SeqCst) > 0 {
            self.drops.fetch_sub(1, Ordering::SeqCst);
            return Err(dropped());
        }
        data.extend_from_slice(&rest[half..]);
        if self.shorts.load(Ordering::SeqCst) > 0 {
            self.shorts.fetch_sub(1, Ordering::SeqCst);
            data.pop();
        }
        watch(rest.len() as u64);
        // The partial takes its name, never over another file: one there keeps both.
        let is_taken = self.nodes.lock().unwrap().contains_key(path);
        if is_taken {
            self.partials
                .lock()
                .unwrap()
                .insert(partial.to_owned(), data);
            return Err(taken(path));
        }
        self.partials.lock().unwrap().remove(partial);
        self.nodes.lock().unwrap().insert(
            path.to_owned(),
            Node::File {
                data,
                mtime: now_ms(),
            },
        );
        Ok(())
    }

    fn make_folder(&self, path: &str) -> Result<(), IpcError> {
        let mut nodes = self.nodes.lock().unwrap();
        if nodes.contains_key(path) {
            return Err(taken(path));
        }
        nodes.insert(path.to_owned(), Node::Dir);
        Ok(())
    }

    fn rename(&self, from: &str, to: &str) -> Result<(), IpcError> {
        if self.rename_fails.load(Ordering::SeqCst) > 0 {
            self.rename_fails.fetch_sub(1, Ordering::SeqCst);
            return Err(dropped());
        }
        let mut nodes = self.nodes.lock().unwrap();
        if nodes.contains_key(to) {
            return Err(taken(to));
        }
        if !nodes.contains_key(from) {
            return Err(not_found(from));
        }
        let moving: Vec<String> = nodes
            .keys()
            .filter(|p| *p == from || is_under(p, from))
            .cloned()
            .collect();
        for path in moving {
            let node = nodes.remove(&path).unwrap();
            nodes.insert(format!("{to}{}", &path[from.len()..]), node);
        }
        Ok(())
    }

    fn remove_file(&self, path: &str) -> Result<(), IpcError> {
        if Self::fails(&self.remove_fails, path) {
            return Err(IpcError::new(
                ErrorCode::AccessDenied,
                format!("{path} can't be deleted."),
            ));
        }
        let mut nodes = self.nodes.lock().unwrap();
        match nodes.get(path) {
            None => Err(not_found(path)),
            Some(Node::Dir) => Err(IpcError::new(
                ErrorCode::Invalid,
                format!("{path} is a folder."),
            )),
            Some(_) => {
                nodes.remove(path);
                Ok(())
            }
        }
    }

    fn remove_empty_folder(&self, path: &str) -> Result<(), IpcError> {
        let mut nodes = self.nodes.lock().unwrap();
        let holds = nodes.keys().any(|p| is_under(p, path));
        match nodes.get(path) {
            Some(Node::Dir) if !holds => {
                nodes.remove(path);
                Ok(())
            }
            Some(Node::Dir) => Err(IpcError::new(
                ErrorCode::Invalid,
                format!("{path} isn't empty."),
            )),
            Some(_) => Err(IpcError::new(
                ErrorCode::Invalid,
                format!("{path} isn't a folder."),
            )),
            None => Err(not_found(path)),
        }
    }

    fn remove_tree(&self, path: &str, watch: &mut dyn FnMut(u64) -> bool) -> Result<(), IpcError> {
        let doomed: Vec<String> = {
            let nodes = self.nodes.lock().unwrap();
            match nodes.get(path) {
                None => return Err(not_found(path)),
                // A folder with all under it, deepest first; a link inside goes as a link.
                Some(Node::Dir) => {
                    let mut all: Vec<String> = nodes
                        .keys()
                        .filter(|p| is_under(p, path))
                        .cloned()
                        .collect();
                    all.sort_by(|a, b| b.cmp(a));
                    all.push(path.to_owned());
                    all
                }
                // A file, or a link alone.
                Some(_) => vec![path.to_owned()],
            }
        };
        for (gone, doomed_path) in doomed.iter().enumerate() {
            self.nodes.lock().unwrap().remove(doomed_path);
            let count = gone as u64 + 1;
            if let Some(hook) = self.at_removed.lock().unwrap().as_ref() {
                hook(count);
            }
            if !watch(count) {
                return Err(stopped());
            }
        }
        Ok(())
    }

    fn remove_partial(&self, partial: &str) {
        self.partials.lock().unwrap().remove(partial);
    }

    fn mark_downloaded(&self, local: &Path) {
        self.marked.lock().unwrap().push(local.to_path_buf());
    }

    fn set_modified(&self, path: &str, modified_ms: i64) {
        self.times_set
            .lock()
            .unwrap()
            .push((path.to_owned(), modified_ms));
        if let Some(Node::File { mtime, .. }) = self.nodes.lock().unwrap().get_mut(path) {
            *mtime = modified_ms;
        }
    }
}
