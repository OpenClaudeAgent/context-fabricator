//! Retain one isolated SQLite index per immutable public snapshot.
use std::{
    collections::HashMap,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

use super::super::SqliteStore;
use super::{
    COLLECTION,
    reference::{build, from_store},
};
use crate::{
    adapters::outbound::benchmark_files::storage_key,
    application::{
        answers::benchmark::{
            BenchmarkReference as Reference,
            storage::{
                CorpusCache, CorpusEntry as Entry, CorpusInfo as Info, LoadedCorpus as Loaded,
            },
        },
        github::current::Objects,
        ports::SnapshotStore,
    },
    domain::github::Error,
};

const DATABASE: &str = "index.sqlite3";
const METADATA: &str = "corpus.json";
const DISABLED: &str = "inactive";

pub(super) struct Cache {
    root: Option<PathBuf>,
    open: HashMap<Reference, Loaded>,
}

impl Cache {
    pub(super) fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            open: HashMap::new(),
        }
    }
}

impl CorpusCache for Cache {
    fn list(&self) -> Result<Vec<Entry>, Error> {
        let Some(root) = &self.root else {
            return Ok(self
                .open
                .values()
                .map(|loaded| Entry {
                    info: loaded.info.clone(),
                    active: true,
                })
                .collect());
        };
        let mut entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(Error::Storage),
        }
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name();
            let name = name.to_str()?;
            if name.len() != 64 || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            match read_entry(&entry.path()) {
                Ok(Some(saved)) if storage_key(&saved.info.reference) == name => Some(Ok(saved)),
                Ok(_) => None,
                Err(error) => Some(Err(error)),
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
        entries.sort_by(|left, right| {
            left.info
                .reference
                .sort_key()
                .cmp(&right.info.reference.sort_key())
        });
        Ok(entries)
    }

    fn get(&mut self, reference: &Reference, activate: bool) -> Result<Option<&Loaded>, Error> {
        if self.open.contains_key(reference) {
            return Ok(self.open.get(reference));
        }
        let Some(path) = self.path(reference) else {
            return Ok(None);
        };
        let Some(entry) = read_entry(&path)? else {
            return Ok(None);
        };
        if entry.info.reference != *reference || (!entry.active && !activate) {
            return Ok(None);
        }
        let store = SqliteStore::open(&path.join(DATABASE)).map_err(|_| Error::Storage)?;
        if store
            .active_snapshot(COLLECTION)
            .map_err(|_| Error::Storage)?
            .is_none_or(|snapshot| snapshot.revision != reference.revision)
        {
            return Err(Error::Storage);
        }
        if !entry.active {
            fs::remove_file(path.join(DISABLED)).map_err(|_| Error::Storage)?;
        }
        self.open
            .insert(reference.clone(), from_store(store, entry.info));
        Ok(self.open.get(reference))
    }

    fn import(&mut self, reference: Reference, objects: &dyn Objects) -> Result<Info, Error> {
        let loaded = if let (Some(root), Some(path)) = (&self.root, self.path(&reference)) {
            fs::create_dir_all(root).map_err(|_| Error::Storage)?;
            let scratch = tempfile::Builder::new()
                .prefix(".import-")
                .tempdir_in(root)
                .map_err(|_| Error::Storage)?;
            let staged = build(reference.clone(), objects, &scratch.path().join(DATABASE))?;
            let metadata = serde_json::to_vec(&staged.info).map_err(|_| Error::Storage)?;
            fs::write(scratch.path().join(METADATA), metadata).map_err(|_| Error::Storage)?;
            // Close SQLite before moving the complete database and metadata together.
            drop(staged);
            fs::rename(scratch.path(), path).map_err(|_| Error::Storage)?;
            return self
                .get(&reference, false)?
                .map(|loaded| loaded.info.clone())
                .ok_or(Error::Storage);
        } else {
            build(reference.clone(), objects, Path::new(":memory:"))?
        };
        let info = loaded.info.clone();
        self.open.insert(reference, loaded);
        Ok(info)
    }

    fn deactivate(&mut self, reference: &Reference) -> Result<(), Error> {
        if let Some(path) = self.path(reference)
            && read_entry(&path)?.is_some_and(|entry| entry.active)
        {
            fs::write(path.join(DISABLED), []).map_err(|_| Error::Storage)?;
        }
        self.open.remove(reference);
        Ok(())
    }
}

impl Cache {
    fn path(&self, reference: &Reference) -> Option<PathBuf> {
        self.root
            .as_ref()
            .map(|root| root.join(storage_key(reference)))
    }
}

fn read_entry(path: &Path) -> Result<Option<Entry>, Error> {
    let metadata = match fs::read(path.join(METADATA)) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Error::Storage),
    };
    let info: Info = serde_json::from_slice(&metadata).map_err(|_| Error::Storage)?;
    if info.reference.name().is_none() || !exists(&path.join(DATABASE))? {
        return Err(Error::Storage);
    }
    Ok(Some(Entry {
        info,
        active: !exists(&path.join(DISABLED))?,
    }))
}

fn exists(path: &Path) -> Result<bool, Error> {
    path.try_exists().map_err(|_: io::Error| Error::Storage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{
        SearchQuery,
        retrieval::{Mode, Retrieval},
    };
    use crate::domain::github::current::{Entry as GitEntry, SourceFile};
    use ctxfab_inference::{DIMENSIONS, Embedder, Embedding, EmbeddingError, Input};
    use std::sync::Arc;

    struct Fixture;

    impl Objects for Fixture {
        fn root(&self, _: &str) -> Result<String, Error> {
            Ok("tree".into())
        }

        fn tree(&self, _: &str) -> Result<Vec<GitEntry>, Error> {
            Ok(vec![GitEntry::File(SourceFile {
                path: "cache.rs".into(),
                oid: "b".repeat(40),
                bytes: 24,
            })])
        }

        fn blob(&self, _: &str, _: u32) -> Result<Option<String>, Error> {
            Ok(Some("The local cache persists.".into()))
        }
    }

    impl Embedder for Fixture {
        fn embed(&self, _: Input<'_>) -> Result<Embedding, EmbeddingError> {
            Embedding::new(vec![1.0; DIMENSIONS])
        }
    }

    #[test]
    fn benchmark_cache_reopens_vectors_and_preserves_deactivation()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let reference: Reference = serde_json::from_value(serde_json::json!({
            "repository": "fixture/test", "revision": "a".repeat(40)
        }))?;
        let open = || Cache::new(Some(directory.path().to_owned()));
        let indexed = |loaded: &Loaded| {
            Retrieval::new(
                loaded.store.clone(),
                loaded.store.clone(),
                Arc::new(Fixture),
                "fixture",
            )
        };

        let mut cache = open();
        cache.import(reference.clone(), &Fixture)?;
        let loaded = cache.get(&reference, false)?.ok_or("active corpus")?;
        assert_eq!(indexed(loaded).rebuild(8)?.indexed, 1);
        drop(cache);

        let mut cache = open();
        assert!(cache.list()?[0].active);
        let loaded = cache.get(&reference, false)?.ok_or("restored corpus")?;
        assert_eq!(indexed(loaded).progress()?.indexed, 1);
        let query = SearchQuery::parse("Where does the local cache persist?")?.for_pinned_corpus();
        let ranking = indexed(loaded).search_ranked(&query, Mode::Hybrid, true, false, || None)?;
        let fusion = ranking.fusion.ok_or("missing fusion ranking")?;
        assert!((fusion.dense_weight - 1.25).abs() < f64::EPSILON);
        let hit = &ranking.original[0];
        assert_eq!(hit.revision, reference.revision);
        assert_eq!(
            hit.location
                .as_ref()
                .ok_or("missing source location")?
                .file_url,
            format!(
                "https://github.com/fixture/test/blob/{}/cache.rs",
                reference.revision
            )
        );
        assert!(query.scope().is_none());
        cache.deactivate(&reference)?;
        drop(cache);

        let mut cache = open();
        assert!(!cache.list()?[0].active);
        assert!(cache.get(&reference, false)?.is_none());
        let loaded = cache
            .get(&reference, true)?
            .ok_or("activated local corpus")?;
        assert_eq!(indexed(loaded).progress()?.indexed, 1);
        assert!(cache.list()?[0].active);
        Ok(())
    }
}
