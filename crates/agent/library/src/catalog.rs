mod reclaim;

use crate::{
    collection::{Details, PAGE_SIZE, Space, SpacePage},
    paths::{DATABASE, PREFIX, checked_path, key, linked, reserved, shared_file},
};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher, event::ModifyKind};
use rusqlite::{
    Connection, OptionalExtension, TransactionBehavior, functions::FunctionFlags, params,
    params_from_iter,
};
use std::{
    collections::BTreeSet,
    fs, io,
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Changes {
    full: bool,
    paths: BTreeSet<String>,
}

pub(super) struct Catalog {
    db: Connection,
    reclaim: reclaim::Reclaimer,
    pending: Arc<Mutex<Changes>>,
    _watcher: RecommendedWatcher,
}

impl Catalog {
    pub(super) fn open(space: &Space) -> io::Result<Self> {
        let pending = Arc::new(Mutex::new(Changes {
            full: true,
            ..Default::default()
        }));
        let queue = Arc::clone(&pending);
        let root = space.root.clone();
        let mut watcher =
            notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
                let mut queue = queue
                    .lock()
                    .unwrap_or_else(|_| panic!("Personal space queue poisoned"));
                let Ok(event) = result else {
                    queue.full = true;
                    return;
                };
                if event.need_rescan() {
                    queue.full = true;
                }
                if queue.full
                    || !matches!(
                        event.kind,
                        EventKind::Create(_)
                            | EventKind::Remove(_)
                            | EventKind::Modify(ModifyKind::Name(_))
                    )
                {
                    return;
                }
                for path in event.paths {
                    let Ok(relative) = path.strip_prefix(&root) else {
                        queue.full = true;
                        return;
                    };
                    let name = relative.to_string_lossy().replace('\\', "/");
                    if !reserved(name.split('/').next().unwrap_or_default()) {
                        queue.paths.insert(name);
                    }
                }
            })
            .map_err(io::Error::other)?;
        watcher
            .watch(&space.root, RecursiveMode::Recursive)
            .map_err(io::Error::other)?;
        let path = space.root.join(DATABASE);
        let mut db = Connection::open(&path).map_err(io::Error::other)?;
        // Avoid a read-to-write lock upgrade racing a maintenance transaction.
        db.set_transaction_behavior(TransactionBehavior::Immediate);
        let mode = reclaim::configure(&db).map_err(io::Error::other)?;
        // Match the Unicode folding used by the index, including the extension.
        db.create_scalar_function(
            "file_name",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                let path = context.get::<String>(0)?;
                Ok(path
                    .rsplit_once('/')
                    .map_or(path.as_str(), |(_, name)| name)
                    .to_lowercase())
            },
        )
        .map_err(io::Error::other)?;
        let tx = db.transaction().map_err(io::Error::other)?;
        let initialized: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='files')",
                [],
                |row| row.get(0),
            )
            .map_err(io::Error::other)?;
        if !initialized {
            tx.execute_batch(
                "CREATE TABLE files(
                path TEXT PRIMARY KEY, details TEXT NOT NULL,
                stem TEXT NOT NULL, tags TEXT NOT NULL, searchable TEXT NOT NULL
            ) WITHOUT ROWID",
            )
            .map_err(io::Error::other)?;
            crate::builtins::install(&space.root, |name, details| store(&tx, name, details))?;
        }
        tx.commit().map_err(io::Error::other)?;
        let reclaim = reclaim::Reclaimer::start(path, mode);
        Ok(Self {
            db,
            reclaim,
            pending,
            _watcher: watcher,
        })
    }

    pub(super) fn sync(&mut self, space: &Space, refresh: bool) -> io::Result<()> {
        let changes = std::mem::take(
            &mut *self
                .pending
                .lock()
                .unwrap_or_else(|_| panic!("Personal space queue poisoned")),
        );
        if !refresh && !changes.full && changes.paths.is_empty() {
            return Ok(());
        }
        let result = (|| {
            let tx = self.db.transaction().map_err(io::Error::other)?;
            if refresh || changes.full {
                reconcile(&tx, &space.root, "")?;
            } else {
                for name in changes.paths {
                    let Ok(path) = key(&name).and_then(|k| checked_path(&space.root, &k)) else {
                        reconcile(&tx, &space.root, "")?;
                        break;
                    };
                    reconcile(&tx, &path, &name)?;
                }
            }
            tx.commit().map_err(io::Error::other)
        })();
        if result.is_err() {
            self.require_refresh();
        } else {
            self.reclaim.request();
        }
        result
    }

    fn require_refresh(&self) {
        self.pending
            .lock()
            .unwrap_or_else(|_| panic!("Personal space queue poisoned"))
            .full = true;
    }

    pub(super) fn details(&self, name: &str) -> io::Result<Details> {
        let raw: Option<String> = self
            .db
            .query_row("SELECT details FROM files WHERE path=?1", [name], |r| {
                r.get(0)
            })
            .optional()
            .map_err(io::Error::other)?;
        Ok(raw
            .map(|text| serde_json::from_str(&text))
            .transpose()?
            .unwrap_or_default())
    }

    pub(super) fn apply(
        &mut self,
        name: &str,
        target: Option<(&str, &Details)>,
        write: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let tx = self.db.transaction().map_err(io::Error::other)?;
        if target.is_none_or(|(path, _)| path != name) {
            tx.execute("DELETE FROM files WHERE path=?1", [name])
                .map_err(io::Error::other)?;
        }
        if let Some((path, details)) = target {
            store(&tx, path, details)?;
        }
        write()?;
        // The filesystem change survives a failed database commit.
        tx.commit().map_err(|error| {
            self.require_refresh();
            io::Error::other(format!("资料文件已变更，但索引提交失败：{error}"))
        })?;
        self.reclaim.request();
        Ok(())
    }

    pub(super) fn search(
        &self,
        folder: Option<&str>,
        query: &str,
        offset: usize,
    ) -> io::Result<SpacePage> {
        let mut args = Vec::new();
        let mut filters = Vec::new();
        if let Some(folder) = folder {
            filters.push("path >= ?1 AND path < ?2".to_owned());
            args.extend(bounds(folder));
        }
        let mut ranks = Vec::new();
        for term in query.split_whitespace() {
            args.push(term.to_lowercase());
            let n = args.len();
            filters.push(format!("instr(searchable, ?{n}) > 0"));
            ranks.push(format!(
                "(CASE
                WHEN stem = ?{n} OR file_name(path) = ?{n} THEN 3
                WHEN instr(tags, char(0) || ?{n} || char(0)) > 0 THEN 2
                WHEN instr(stem, ?{n}) > 0 THEN 1
                ELSE 0 END)"
            ));
        }
        let condition = if filters.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", filters.join(" AND "))
        };
        let total: usize = self
            .db
            .query_row(
                &format!("SELECT count(*) FROM files{condition}"),
                params_from_iter(&args),
                |row| row.get(0),
            )
            .map_err(io::Error::other)?;
        let mut page = SpacePage {
            files: Default::default(),
            total,
            next_offset: None,
        };
        if offset >= total {
            return Ok(page);
        }
        let mut order = Vec::new();
        if ranks.len() > 1 {
            args.push(query.trim().to_lowercase());
            let n = args.len();
            order.push(format!(
                "(stem = ?{n} OR file_name(path) = ?{n} OR instr(tags, char(0) || ?{n} || char(0)) > 0) DESC"
            ));
        }
        if !ranks.is_empty() {
            order.push(format!("{} DESC", ranks.join(" + ")));
        }
        order.push("path".to_owned());
        let order = order.join(", ");
        let sql = format!(
            "SELECT path, details FROM files{condition} ORDER BY {order} LIMIT {PAGE_SIZE} OFFSET {offset}"
        );
        let mut stmt = self.db.prepare(&sql).map_err(io::Error::other)?;
        let rows = stmt
            .query_map(params_from_iter(&args), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(io::Error::other)?;
        for row in rows {
            let (path, details) = row.map_err(io::Error::other)?;
            page.files
                .insert(format!("{PREFIX}{path}"), serde_json::from_str(&details)?);
        }
        let end = offset + page.files.len();
        page.next_offset = (end < total).then_some(end);
        Ok(page)
    }
}

// Under SQLite binary collation, '0' immediately follows '/'.
fn bounds(folder: &str) -> [String; 2] {
    [format!("{folder}/"), format!("{folder}0")]
}

fn store(db: &Connection, path: &str, details: &Details) -> io::Result<()> {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_lowercase();
    let tags = format!("\0{}\0", details.tags.join("\0")).to_lowercase();
    let searchable = format!(
        "{} {} {}",
        path,
        details.description,
        details.tags.join(" ")
    )
    .to_lowercase();
    db.prepare(
        "INSERT OR REPLACE INTO files(path,details,stem,tags,searchable) VALUES (?1,?2,?3,?4,?5)",
    )
    .map_err(io::Error::other)?
    .execute(params![
        path,
        serde_json::to_string(details)?,
        stem,
        tags,
        searchable
    ])
    .map_err(io::Error::other)?;
    Ok(())
}

fn reconcile(db: &Connection, path: &Path, name: &str) -> io::Result<()> {
    let mut actual = BTreeSet::new();
    match path.symlink_metadata() {
        Ok(meta) if !linked(&meta) && meta.is_dir() => scan(path, name, &mut actual)?,
        Ok(meta) if !linked(&meta) && meta.is_file() && !shared_file(path)? => {
            actual.insert(name.to_owned());
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let existing = if name.is_empty() {
        db.prepare("SELECT path FROM files")
            .map_err(io::Error::other)?
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(io::Error::other)?
            .collect::<rusqlite::Result<Vec<_>>>()
    } else {
        let [start, end] = bounds(name);
        db.prepare("SELECT path FROM files WHERE path=?1 OR (path>=?2 AND path<?3)")
            .map_err(io::Error::other)?
            .query_map([name, &start, &end], |row| row.get::<_, String>(0))
            .map_err(io::Error::other)?
            .collect::<rusqlite::Result<Vec<_>>>()
    }
    .map_err(io::Error::other)?;
    for old in existing {
        if !actual.remove(&old) {
            db.execute("DELETE FROM files WHERE path=?1", [old])
                .map_err(io::Error::other)?;
        }
    }
    for new in actual {
        store(db, &new, &Details::default())?;
    }
    Ok(())
}

fn scan(directory: &Path, folder: &str, entries: &mut BTreeSet<String>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if folder.is_empty() && reserved(&name) {
            continue;
        }
        let meta = entry.metadata()?;
        if linked(&meta) {
            continue;
        }
        let path = if folder.is_empty() {
            name
        } else {
            format!("{folder}/{name}")
        };
        if key(&path).is_err() {
            continue;
        }
        if meta.is_dir() {
            scan(&entry.path(), &path, entries)?;
        } else if meta.is_file() && !shared_file(&entry.path())? {
            entries.insert(path);
        }
    }
    Ok(())
}
