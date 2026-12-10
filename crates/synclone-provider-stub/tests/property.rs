//! Property test (PLAN.md §7 layer 2): random interleaved operations on the
//! local and remote sides, then run the engine to quiescence and check:
//!
//! **No content is lost.** Every file content a user wrote is still present
//! locally (including the OS trash), remotely, or as a conflict copy —
//! unless that same user later overwrote or deleted it on their own side,
//! or it was removed by an explicitly emptied trash entry.
//!
//! Plus convergence: after quiescence every local file has the same content
//! as the remote file at the same path, and no op is left failed.
//!
//! Seeds (D-028): by default the cases come from [`FIXED_SEEDS`], so a pull
//! request runs the same 10 000 cases every time (`PROPTEST_CASES`, split
//! across the seeds), after the saved cases: [`REGRESSIONS`] and the seeds
//! in `property.proptest-regressions`. `SYNCLONE_PROPTEST_SEED=random`
//! draws a fresh seed (the nightly workflow); a number replays that seed.
//! On failure the seed and the shrunk case are printed and, if
//! `SYNCLONE_PROPTEST_REPORT` names a file, written there.

mod common;

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use common::{bump_mtime, rp, FS};
use proptest::prelude::*;
use synclone_core::db::Db;
use synclone_core::*;
use synclone_provider_stub::StubProvider;
use synclone_rclone::{MockRclone, RcloneApi};

const PATHS: &[&str] = &["a.txt", "b.txt", "d/c.txt", "d/e/f.txt"];

#[derive(Debug, Clone)]
enum Act {
    LocalWrite(usize),
    LocalDelete(usize),
    LocalRename(usize, usize),
    RemoteWrite(usize),
    RemoteDelete(usize),
    RemoteRename(usize, usize),
    Open(usize),
    Free(usize),
    Sync,
    PollOnly,
    ScanOnly,
    EmptyTrash,
    RestoreTrash,
}

fn act() -> impl Strategy<Value = Act> {
    let i = 0..PATHS.len();
    prop_oneof![
        3 => i.clone().prop_map(Act::LocalWrite),
        1 => i.clone().prop_map(Act::LocalDelete),
        1 => (i.clone(), i.clone()).prop_map(|(a, b)| Act::LocalRename(a, b)),
        3 => i.clone().prop_map(Act::RemoteWrite),
        1 => i.clone().prop_map(Act::RemoteDelete),
        1 => (i.clone(), i.clone()).prop_map(|(a, b)| Act::RemoteRename(a, b)),
        2 => i.clone().prop_map(Act::Open),
        1 => i.clone().prop_map(Act::Free),
        3 => Just(Act::Sync),
        1 => Just(Act::PollOnly),
        1 => Just(Act::ScanOnly),
        1 => Just(Act::EmptyTrash),
        1 => Just(Act::RestoreTrash),
    ]
}

struct World {
    _tmp: tempfile::TempDir,
    mock: MockRclone,
    stub: Arc<StubProvider>,
    eng: Arc<Engine>,
    d: Drive,
    next: u64,
    must_exist: HashSet<Vec<u8>>,
    /// What the engine last saw in the cloud (after a poll), per path.
    seen_remote: BTreeMap<String, Vec<u8>>,
    /// Local placeholder renames the cloud does not show yet: new path to
    /// the content the placeholder stands for. A poll in between must not
    /// make the model forget them.
    placeholder_moves: BTreeMap<String, Vec<u8>>,
    /// Content the user deleted locally at a path (a later write there replaces it).
    deleted_at: BTreeMap<String, Vec<u8>>,
    /// Every content written, by md5 (the mock's hash type).
    by_hash: std::collections::HashMap<String, Vec<u8>>,
}

impl World {
    async fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let mock = MockRclone::new();
        mock.add_remote("r");
        let stub = Arc::new(StubProvider::new(tmp.path().join("root"), tmp.path().join("recycle")));
        let eng = Engine::new(
            Arc::new(Db::open_in_memory().unwrap()),
            Arc::new(mock.clone()) as Arc<dyn RcloneApi>,
            stub.clone(),
            Arc::new(TestClock::new(1_000_000)),
            EngineSettings {
                concurrency: 1,
                ..Default::default()
            },
            tmp.path().join("state"),
        );
        let d = eng.connect_remote("r", Some("Cloud")).await.unwrap();
        World {
            _tmp: tmp,
            mock,
            stub,
            eng,
            d,
            next: 0,
            must_exist: HashSet::new(),
            seen_remote: BTreeMap::new(),
            placeholder_moves: BTreeMap::new(),
            deleted_at: BTreeMap::new(),
            by_hash: Default::default(),
        }
    }

    fn content(&mut self) -> Vec<u8> {
        use md5::{Digest, Md5};
        self.next += 1;
        let c = format!("content-{}", self.next).into_bytes();
        let h: String = Md5::digest(&c).iter().map(|b| format!("{b:02x}")).collect();
        self.by_hash.insert(h, c.clone());
        c
    }

    fn local_path(&self, p: &str) -> std::path::PathBuf {
        self.stub.path_of(&self.d, &rp(p))
    }

    fn local_content(&self, p: &str) -> Option<Vec<u8>> {
        let path = self.local_path(p);
        if path.is_file() {
            std::fs::read(path).ok()
        } else {
            None
        }
    }

    fn snapshot_remote(&mut self) {
        self.seen_remote = self
            .mock
            .store(FS)
            .files
            .iter()
            .map(|(k, v)| (k.clone(), (*v.data).clone()))
            .collect();
        // A renamed placeholder still stands for its file until the cloud
        // shows the rename (then the cloud's version at that path counts).
        let moves = std::mem::take(&mut self.placeholder_moves);
        for (to, c) in moves {
            if self.seen_remote.contains_key(&to) || !self.is_placeholder(&to) {
                continue;
            }
            self.seen_remote.insert(to.clone(), c.clone());
            self.placeholder_moves.insert(to, c);
        }
    }

    /// The content a placeholder at `p` stands for, if the cloud still has
    /// it: the version the engine last recorded there (by hash), else the
    /// one the model last saw there.
    fn placeholder_content(&self, p: &str) -> Option<Vec<u8>> {
        if let Some(it) = self.eng.db.item(self.d.id, &rp(p)).unwrap() {
            let h = it.remote.as_ref().or(it.synced.as_ref()).and_then(|m| m.hash.clone());
            if let Some(c) = h.and_then(|h| self.by_hash.get(&h).cloned()) {
                return self.remote_contents().contains(&c).then_some(c);
            }
        }
        // Still in the cloud unchanged (possibly renamed there since).
        let seen = self.seen_remote.get(p)?;
        self.remote_contents().contains(seen).then(|| seen.clone())
    }

    fn is_placeholder(&self, p: &str) -> bool {
        std::path::Path::new(&format!("{}.sclstub", self.local_path(p).display())).is_file()
            && !self.local_path(p).exists()
    }

    fn remote_contents(&self) -> HashSet<Vec<u8>> {
        self.mock.store(FS).files.values().map(|o| (*o.data).clone()).collect()
    }

    fn all_present(&self) -> HashSet<Vec<u8>> {
        let mut s = self.remote_contents();
        let mut stack = vec![self.stub.root().to_path_buf(), self.stub.recycle_dir().to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if !p.to_string_lossy().ends_with(".sclstub") {
                    if let Ok(c) = std::fs::read(&p) {
                        s.insert(c);
                    }
                }
            }
        }
        s
    }

    async fn apply(&mut self, a: &Act) {
        let id = self.d.id;
        match a {
            Act::LocalWrite(i) => {
                let p = PATHS[*i];
                let path = self.local_path(p);
                if path.is_dir() || path.parent().map(|x| x.is_file()).unwrap_or(false) {
                    return;
                }
                // The user replaces what they see at p: the local file, the
                // file a placeholder stands for, or a file they just deleted.
                let prev = self
                    .local_content(p)
                    .or_else(|| {
                        if self.is_placeholder(p) {
                            self.placeholder_content(p)
                        } else {
                            None
                        }
                    })
                    .or_else(|| self.deleted_at.remove(p));
                if let Some(prev) = prev {
                    self.must_exist.remove(&prev);
                }
                let c = self.content();
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, &c).unwrap();
                bump_mtime(&path);
                self.must_exist.insert(c);
                let _ = self
                    .eng
                    .handle_event(ProviderEvent::LocalModified { drive: id, path: rp(p) });
            }
            Act::LocalDelete(i) => {
                let p = PATHS[*i];
                let path = self.local_path(p);
                if let Some(c) = self.local_content(p) {
                    // Only content that exists nowhere else is gone by the user's choice.
                    if !self.remote_contents().contains(&c) {
                        self.must_exist.remove(&c);
                    }
                    self.deleted_at.insert(p.to_string(), c);
                    std::fs::remove_file(&path).unwrap();
                } else {
                    let stub = format!("{}.sclstub", path.display());
                    if let Some(c) = self.placeholder_content(p) {
                        self.deleted_at.insert(p.to_string(), c);
                    }
                    if std::fs::remove_file(&stub).is_err() {
                        return;
                    }
                }
                let _ = self
                    .eng
                    .handle_event(ProviderEvent::LocalDeleted { drive: id, path: rp(p) });
            }
            Act::LocalRename(a, b) => {
                let (from, to) = (PATHS[*a], PATHS[*b]);
                if from == to {
                    return;
                }
                let src = self.local_path(from);
                let dst = self.local_path(to);
                let src_stub = std::path::PathBuf::from(format!("{}.sclstub", src.display()));
                let dst_stub = std::path::PathBuf::from(format!("{}.sclstub", dst.display()));
                if dst.exists() || dst_stub.exists() || dst.parent().map(|x| x.is_file()).unwrap_or(false) {
                    return;
                }
                std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
                if src.is_file() || src_stub.is_file() {
                    // Renaming onto a name the user just deleted replaces that file.
                    if let Some(prev) = self.deleted_at.remove(to) {
                        self.must_exist.remove(&prev);
                    }
                }
                if src.is_file() {
                    std::fs::rename(&src, &dst).unwrap();
                } else if src_stub.is_file() {
                    // The placeholder still stands for the same cloud file.
                    let stands_for = self.placeholder_content(from);
                    std::fs::rename(&src_stub, &dst_stub).unwrap();
                    self.seen_remote.remove(from);
                    let moved = self.placeholder_moves.remove(from);
                    if let Some(c) = stands_for.or(moved) {
                        self.seen_remote.insert(to.to_string(), c.clone());
                        self.placeholder_moves.insert(to.to_string(), c);
                    }
                } else {
                    return;
                }
                let _ = self.eng.handle_event(ProviderEvent::LocalRenamed {
                    drive: id,
                    from: rp(from),
                    to: rp(to),
                });
            }
            Act::RemoteWrite(i) => {
                let p = PATHS[*i];
                if self.mock.store(FS).dirs.contains_key(p) {
                    return;
                }
                let parent_is_file = rp(p)
                    .ancestors()
                    .iter()
                    .any(|a| !a.is_root() && self.mock.get(FS, a.as_str()).is_some());
                if parent_is_file {
                    return;
                }
                if let Some(prev) = self.mock.get(FS, p) {
                    self.must_exist.remove(&prev);
                }
                let c = self.content();
                self.mock.put(FS, p, &c);
                self.must_exist.insert(c);
            }
            Act::RemoteDelete(i) => {
                let p = PATHS[*i];
                if let Some(prev) = self.mock.get(FS, p) {
                    self.must_exist.remove(&prev);
                    self.mock.remove(FS, p);
                }
            }
            Act::RemoteRename(a, b) => {
                let (from, to) = (PATHS[*a], PATHS[*b]);
                if from == to || self.mock.get(FS, from).is_none() || self.mock.exists(FS, to) {
                    return;
                }
                let parent_is_file = rp(to)
                    .ancestors()
                    .iter()
                    .any(|x| !x.is_root() && self.mock.get(FS, x.as_str()).is_some());
                if parent_is_file {
                    return;
                }
                self.mock.rename(FS, from, to);
            }
            Act::Open(i) => {
                let _ = self.eng.handle_event(ProviderEvent::HydrationRequested {
                    drive: id,
                    path: rp(PATHS[*i]),
                });
                self.eng.run_until_idle(true, 20).await.unwrap();
                // No snapshot: opening a file does not poll the cloud.
            }
            Act::Free(i) => {
                let _ = self.eng.free(id, &rp(PATHS[*i]), true);
            }
            Act::Sync => {
                self.eng.sync_drive_now(id).await.unwrap();
                self.snapshot_remote();
            }
            Act::PollOnly => {
                self.eng.poll_drive(id).await.unwrap();
                self.snapshot_remote();
            }
            Act::ScanOnly => {
                self.eng.scan_drive(id).unwrap();
            }
            Act::EmptyTrash => {
                // Run pending work first so the trash reflects it.
                self.eng.sync_drive_now(id).await.unwrap();
                let before = self.remote_contents();
                let trashed: HashSet<Vec<u8>> = self
                    .eng
                    .trash_list()
                    .unwrap()
                    .iter()
                    .flat_map(|t| t.snapshot.items.clone())
                    .filter_map(|(p, _)| self.mock.get(FS, p.as_str()))
                    .collect();
                self.eng.request_empty_trash().unwrap();
                self.eng.run_until_idle(true, 20).await.unwrap();
                let after = self.remote_contents();
                for gone in before.difference(&after) {
                    assert!(
                        trashed.contains(gone),
                        "emptying the trash deleted something not in the trash"
                    );
                    self.must_exist.remove(gone);
                }
                self.snapshot_remote();
            }
            Act::RestoreTrash => {
                self.eng.restore_all().unwrap();
                // Only deletes the engine had queued come back.
                let restored: Vec<String> = self
                    .deleted_at
                    .keys()
                    .filter(|p| self.is_placeholder(p) || self.local_path(p).exists())
                    .cloned()
                    .collect();
                for p in restored {
                    self.deleted_at.remove(&p);
                }
            }
        }
    }

    async fn quiesce(&mut self) {
        for _ in 0..4 {
            self.eng.sync_drive_now(self.d.id).await.unwrap();
        }
    }

    fn check(&self, acts: &[Act]) {
        let present = self.all_present();
        for c in &self.must_exist {
            assert!(
                present.contains(c),
                "lost {:?}\nacts: {acts:?}\nremote: {:?}",
                String::from_utf8_lossy(c),
                self.mock.store(FS).files.keys().collect::<Vec<_>>()
            );
        }
        let failed = self.eng.db.ops(Some("failed")).unwrap();
        assert!(failed.is_empty(), "failed ops {failed:?}\nacts: {acts:?}");
        // Convergence: local files equal the remote file at the same path.
        let trashed: Vec<RelPath> = self.eng.trash_list().unwrap().into_iter().map(|t| t.path).collect();
        let remote: BTreeMap<String, Vec<u8>> = self
            .mock
            .store(FS)
            .files
            .iter()
            .map(|(k, v)| (k.clone(), (*v.data).clone()))
            .collect();
        for e in self.stub.scan(&self.d).unwrap() {
            if let LocalStatus::File(_) = e.status {
                let local = self.local_content(e.path.as_str()).unwrap();
                assert_eq!(
                    remote.get(e.path.as_str()),
                    Some(&local),
                    "{} differs from the cloud after quiescence\nacts: {acts:?}",
                    e.path
                );
            }
        }
        for p in remote.keys() {
            let rel = rp(p);
            if trashed.iter().any(|t| rel.starts_with(t)) {
                continue;
            }
            let st = self.stub.local_status(&self.d, &rel).unwrap();
            assert!(
                matches!(st, LocalStatus::File(_) | LocalStatus::Placeholder),
                "{p} in the cloud but {st:?} locally\nacts: {acts:?}"
            );
        }
    }
}

/// Seeds pull requests run. Changing this list changes which cases CI
/// covers; add a seed, don't replace one that once failed.
const FIXED_SEEDS: &[u64] = &[0x5ec1_0e01, 0x5ec1_0e02, 0x5ec1_0e03, 0x5ec1_0e04];

/// Saved shrunk cases, replayed exactly on every run. Each was a real
/// failure; the note says what was fixed.
const REGRESSIONS: &[(&str, &[Act])] = {
    use Act::*;
    &[
        (
            "rename, delete the new name, write the old name: not an editor's save unless the cloud changed (D-039)",
            &[
                RemoteWrite(3),
                Open(3),
                LocalRename(3, 0),
                LocalDelete(0),
                LocalWrite(3),
                RemoteRename(0, 0),
            ],
        ),
        (
            "model: Open must not snapshot the cloud (Windows CI)",
            &[LocalWrite(0), Open(0), Free(0), LocalWrite(0)],
        ),
        (
            "model: a poll between a placeholder rename and an overwrite of the new name (Windows CI)",
            &[
                LocalWrite(1),
                EmptyTrash,
                Free(1),
                LocalRename(1, 3),
                PollOnly,
                LocalWrite(3),
            ],
        ),
        (
            "a rename onto a deleted name while the source moved in the cloud (macOS CI)",
            &[
                LocalWrite(0),
                LocalWrite(2),
                Sync,
                LocalDelete(0),
                Sync,
                LocalWrite(3),
                RemoteRename(2, 3),
                LocalRename(2, 0),
            ],
        ),
        (
            "#31: a new file renamed onto the name of a deleted new file, then renamed away, is uploaded at its last name",
            &[LocalWrite(2), LocalWrite(3), LocalDelete(2), LocalRename(3, 2), LocalRename(2, 0)],
        ),
    ]
};

fn cases() -> u32 {
    std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10_000)
}

fn seeds() -> Vec<u64> {
    match std::env::var("SYNCLONE_PROPTEST_SEED").ok().as_deref().map(str::trim) {
        None | Some("") | Some("fixed") => FIXED_SEEDS.to_vec(),
        Some("random") => {
            use std::hash::{BuildHasher, Hasher};
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u128(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
            );
            vec![h.finish()]
        }
        Some(n) => vec![n.parse().expect("SYNCLONE_PROPTEST_SEED is fixed, random or a number")],
    }
}

fn run_case(acts: &[Act]) {
    // To find a case that never ends: SYNCLONE_PROPTEST_TRACE=1 prints each
    // case before it runs (with `-- --nocapture`); the last one printed is it.
    // With `=log`, the engine's log is printed too.
    if let Some(t) = std::env::var_os("SYNCLONE_PROPTEST_TRACE") {
        eprintln!("case: {acts:?}");
        if t == "log" {
            let _ = tracing_subscriber::fmt()
                .with_env_filter("synclone_core=debug")
                .with_test_writer()
                .try_init();
        }
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut w = World::new().await;
        for a in acts {
            w.apply(a).await;
        }
        w.quiesce().await;
        w.check(acts);
    });
}

#[test]
fn saved_regression_cases() {
    for (note, acts) in REGRESSIONS {
        eprintln!("replaying: {note}");
        run_case(acts);
    }
}

/// Issue #31, the nightly run's shrunk case, as its own test: write
/// `d/c.txt` and `d/e/f.txt`, delete `d/c.txt`, rename `d/e/f.txt` to
/// `d/c.txt`, then to `a.txt`, all before anything is uploaded.
#[test]
fn issue_31_a_new_file_renamed_onto_a_deleted_name_then_away_is_uploaded() {
    use Act::*;
    run_case(&[
        LocalWrite(2),
        LocalWrite(3),
        LocalDelete(2),
        LocalRename(3, 2),
        LocalRename(2, 0),
    ]);
}

#[test]
fn no_content_is_ever_lost() {
    use proptest::test_runner::{Config, FileFailurePersistence, RngSeed, TestRunner};
    let seeds = seeds();
    let per_seed = (cases() / seeds.len() as u32).max(1);
    for seed in seeds {
        eprintln!("property test: seed {seed}, {per_seed} cases");
        let mut runner = TestRunner::new(Config {
            cases: per_seed,
            max_shrink_iters: 2000,
            rng_seed: RngSeed::Fixed(seed),
            source_file: Some(file!()),
            failure_persistence: Some(Box::new(FileFailurePersistence::SourceParallel("proptest-regressions"))),
            ..Config::default()
        });
        let strategy = proptest::collection::vec(act(), 1..24);
        if let Err(e) = runner.run(&strategy, |acts| {
            run_case(&acts);
            Ok(())
        }) {
            let report = format!(
                "seed: {seed}\ncases: {per_seed}\nreplay: SYNCLONE_PROPTEST_SEED={seed} PROPTEST_CASES={per_seed} \
                 cargo test -p synclone-provider-stub --test property no_content_is_ever_lost\n{e}\n"
            );
            if let Some(f) = std::env::var_os("SYNCLONE_PROPTEST_REPORT") {
                std::fs::write(f, &report).unwrap();
            }
            panic!("property test failed\n{report}");
        }
    }
}
