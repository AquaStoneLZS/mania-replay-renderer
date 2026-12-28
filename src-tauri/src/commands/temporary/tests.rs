use super::*;

const FIRST: &[u8] = b"[General]\nMode:3\n[Metadata]\nVersion:First\n";
const SECOND: &[u8] = b"\xef\xbb\xbf[General]\r\nMode:3\r\n[Metadata]\r\nVersion:Second\r\n";

fn isolated(test: impl FnOnce(&Path, &Path)) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("temp");
    fs::create_dir_all(&base).unwrap();
    let dir = base.join(format!("temporary-beatmap-test-{}-{n}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let cache = dir.join("cache");
    fs::create_dir(&cache).unwrap();
    test(&dir, &cache);
    fs::remove_dir_all(dir).unwrap();
}

fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    for &(name, bytes) in entries {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn pack(resource: &[u8]) -> Vec<u8> {
    archive(&[
        ("a.osu", FIRST),
        ("b.osu", SECOND),
        ("sub/sidecar", resource),
    ])
}

#[test]
fn exact_nested_hit_is_pinned_until_last_use() {
    isolated(|dir, cache| {
        let path = dir.join("charts.zip");
        let bytes = archive(&[("a.osu", FIRST), ("folder/pack.osz", &pack(b"sidecar"))]);
        fs::write(&path, &bytes).unwrap();
        let hit = unpack(cache, &path, &import::md5_hex(SECOND))
            .unwrap()
            .unwrap();
        assert_eq!(hit.name, "pack");
        assert_eq!(hit.charts.len(), 2);
        let chart = hit.chart_path.clone();
        assert_eq!(fs::read(&chart).unwrap(), SECOND);
        assert!(!hit.workspace.dir.join("data/0").exists());
        let mut registry = Registry::default();
        registry.packs.insert("current".into(), Arc::new(hit));
        assert!(registry.get("unknown", Some(&chart)).is_err());
        assert!(
            registry
                .get("current", Some(&chart.with_file_name("a.osu")))
                .is_err()
        );
        use crate::export::queue::{Item, Next, Queue};
        let queue = Queue::default();
        let enqueue = |id| {
            queue.push(Item {
                id,
                output: dir.join(format!("{id}.mp4")),
                job: registry.get("current", Some(&chart)).unwrap(),
            })
        };
        assert!(enqueue(1).unwrap());
        assert!(enqueue(1).is_err());
        assert!(!enqueue(2).unwrap());
        assert!(!enqueue(3).unwrap());
        let save = registry.get("current", None).unwrap();
        registry.packs.clear();
        drop(save);
        drop(queue.cancel(2).unwrap());
        let Next::Job(Item { job, .. }, cancelled) = queue.next() else {
            panic!("missing job");
        };
        assert!(queue.close());
        assert!(cancelled.load(Ordering::Relaxed));
        assert_eq!(
            fs::read(job.source.join("sub/sidecar")).unwrap(),
            b"sidecar"
        );
        drop(job);
        assert!(fs::read_dir(cache).unwrap().next().is_none());
        assert_eq!(fs::read(path).unwrap(), bytes);
    });
}

#[test]
fn rejected_packages_leave_no_workspace() {
    isolated(|dir, cache| {
        let path = dir.join("pack.zip");
        let md5 = import::md5_hex(SECOND);
        fs::write(&path, archive(&[("first.osu", FIRST)])).unwrap();
        assert!(unpack(cache, &path, &md5).unwrap().is_none());
        fs::write(&path, archive(&[("other.osu", b"[General]\nMode:0")])).unwrap();
        assert!(matches!(unpack(cache, &path, &md5), Err(e) if e == "no_mania"));
        for bad in [
            archive(&[("map.osu", SECOND), ("skin.ini", b"")]),
            archive(&[("map.osu", b"broken")]),
            archive(&[("a.osu", FIRST), ("nested.osz", b"broken")]),
            b"broken".to_vec(),
        ] {
            fs::write(&path, bad).unwrap();
            assert!(unpack(cache, &path, &md5).is_err());
        }
        assert!(fs::read_dir(cache).unwrap().next().is_none());
    });
}

#[test]
fn stale_cache_requires_ownership_and_released_lock() {
    isolated(|_, cache| {
        let mut live = Workspace::create(cache).unwrap();
        let dir = live.dir.clone();
        fs::create_dir(dir.join("data")).unwrap();
        assert!(Workspace::abandoned(dir.clone()).is_none());
        drop(live.lock.take());
        drop(live);
        assert!(dir.is_dir());
        drop(Workspace::abandoned(dir.clone()).unwrap());
        assert!(!dir.exists());
        let unrelated = cache.join("pack-1-2-3");
        fs::create_dir(&unrelated).unwrap();
        fs::write(unrelated.join(MARKER), vec![0; SIGNATURE.len()]).unwrap();
        assert!(Workspace::abandoned(unrelated.clone()).is_none());
        assert!(unrelated.exists());
    });
}

#[test]
fn save_compares_resources_and_rolls_back_index_failure() {
    isolated(|dir, cache| {
        let path = dir.join("pack.osz");
        let root = dir.join("library");
        let save =
            |p: &Pack| storage::save_snapshot(&root, &p.source, &p.name, &p.charts, &p.files);
        let open = |resource: &[u8]| {
            fs::write(&path, pack(resource)).unwrap();
            unpack(cache, &path, &import::md5_hex(SECOND))
                .unwrap()
                .unwrap()
        };
        let initial = open(b"old");
        assert!(!save(&initial).unwrap());
        assert!(save(&initial).unwrap());
        assert_eq!(storage::read_index(&root, false).unwrap().len(), 2);
        let changed = open(b"new");
        let before = fs::read(root.join("index.json")).unwrap();
        let blocker = root.join(format!("index-{}.json.tmp", std::process::id()));
        fs::write(&blocker, b"occupied").unwrap();
        assert!(save(&changed).is_err());
        assert_eq!(fs::read(root.join("index.json")).unwrap(), before);
        assert_eq!(fs::read(&blocker).unwrap(), b"occupied");
        assert!(!root.join("pack (1)").exists());
        fs::remove_file(blocker).unwrap();
        assert!(!save(&changed).unwrap());
        assert_eq!(fs::read(root.join("pack/sub/sidecar")).unwrap(), b"old");
        assert_eq!(fs::read(root.join("pack (1)/sub/sidecar")).unwrap(), b"new");
        assert!(save(&changed).unwrap());
        assert!(save(&initial).unwrap());
        assert_eq!(fs::read(&changed.chart_path).unwrap(), SECOND);
    });
}

#[test]
fn nested_members_share_outer_budget() {
    isolated(|_, cache| {
        let inner = pack(b"sidecar");
        let outer = archive(&[("nested.osz", &inner)]);
        let mut remaining = inner.len() as u64 + FIRST.len() as u64;
        let zip = zip::ZipArchive::new(io::Cursor::new(outer)).unwrap();
        let result = import::extract_into(zip, cache, &mut remaining, |_, bytes, budget| {
            let inner = zip::ZipArchive::new(io::Cursor::new(bytes)).unwrap();
            import::extract_into(inner, cache, budget, |_, _, _| Ok(())).map(|_| ())
        });
        assert_eq!(result.unwrap_err(), "package too large");
        assert_eq!(remaining, 0);
        assert!(!cache.join("b.osu").exists());
    });
}

#[test]
#[ignore = "requires MRR_TEST_OSR and MRR_TEST_OSZ pointing to a real replay and its beatmap package"]
fn local_replay_without_clients() {
    use crate::{
        export::{
            self,
            queue::{Item, Next, Queue},
        },
        osr::Replay,
    };
    let osr = PathBuf::from(std::env::var_os("MRR_TEST_OSR").unwrap());
    let osz = PathBuf::from(std::env::var_os("MRR_TEST_OSZ").unwrap());
    let replay = Replay::parse(&fs::read(&osr).unwrap()).unwrap();
    let original = fs::read(&osz).unwrap();
    isolated(|dir, cache| {
        let pack = unpack(cache, &osz, &replay.beatmap_md5).unwrap().unwrap();
        let root = dir.join("library");
        let chart = pack.chart_path.clone();
        let queue = Queue::default();
        let preview = Arc::new(pack);
        queue
            .push(Item {
                id: 1,
                output: dir.join("out.mp4"),
                job: preview.clone(),
            })
            .unwrap();
        let save = || {
            storage::save_snapshot(
                &root,
                &preview.source,
                &preview.name,
                &preview.charts,
                &preview.files,
            )
        };
        assert!(!save().unwrap());
        assert!(save().unwrap());
        drop(preview);
        let Next::Job(item, _) = queue.next() else {
            panic!("missing export")
        };
        let mut layers = Vec::new();
        if let Some(osk) = std::env::var_os("MRR_TEST_OSK") {
            use crate::shell::import::{inspect_skin_packs, install_skin_packs};
            let paths = [PathBuf::from(osk)];
            let bytes = fs::read(&paths[0]).unwrap();
            let expected = inspect_skin_packs(&paths).unwrap();
            let library = dir.join("skins");
            assert!(!library.exists());
            let install = || install_skin_packs(&paths, &library, true, &expected).unwrap();
            let ids = install();
            assert_eq!(ids, install());
            assert_eq!(fs::read_dir(&library).unwrap().count(), ids.len());
            let stable = dir.join("client/Skins");
            assert_eq!(ids, install_skin_packs(&paths, &stable, false, &expected).unwrap());
            assert_eq!(fs::read(&paths[0]).unwrap(), bytes);
            layers.extend(ids.iter().map(|id| library.join(id)));
            let stack = crate::skin::SkinStack::new(&layers);
            assert_eq!(stack.layers(), ids.len() + 1);
            assert!(stack.read("skin0/skin.ini").is_some());

            // A traditional skin enabled in lazer mode gets its own copy.
            use crate::lazer::skin::import as lazer_import;
            let store = dir.join("lazer-skins");
            let copy = || {
                let entries = lazer_import::folder_entries(&layers[0]).unwrap();
                lazer_import::import(&ids[0], entries, &store).unwrap()
            };
            let first = copy();
            assert!(!first.reused);
            let again = copy();
            assert!(again.reused);
            assert_eq!(again.skin.id, first.skin.id);
            assert_eq!(lazer_import::list(&store), [first.skin]);
        }
        let load = |path| {
            let source = export::Source::Replay {
                osr: osr.clone(),
                chart: Some(path),
            };
            export::open(
                &source,
                None,
                &layers,
                replay.native_score_mode(),
                &Default::default(),
                &Default::default(),
            )
            .unwrap()
        };
        let play = load(chart.clone());
        let audio = fs::read(play.resources.audio_path.unwrap()).unwrap();
        assert!(!audio.is_empty());
        drop(item);
        assert!(!chart.exists());
        let saved = storage::read_index(&root, false)
            .unwrap()
            .into_iter()
            .find(|entry| entry.md5.eq_ignore_ascii_case(&replay.beatmap_md5))
            .unwrap();
        let play = load(root.join(saved.path));
        assert_eq!(fs::read(play.resources.audio_path.unwrap()).unwrap(), audio);
        assert_eq!(fs::read(&osz).unwrap(), original);
    });
}
