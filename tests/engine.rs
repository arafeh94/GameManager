use gm::backup::{self, Kind, Outcome};
use gm::{env::Env, saves::wild, Game, SaveRoot};
use std::fs;
use std::path::{Path, PathBuf};

struct T(PathBuf);
impl T {
    fn new(n: &str) -> T {
        let p = std::env::temp_dir().join(format!("gm-test-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join("game")).unwrap();
        fs::create_dir_all(p.join("saves/slot")).unwrap();
        fs::write(p.join("saves/a.sav"), "one").unwrap();
        fs::write(p.join("saves/slot/b.sav"), "two").unwrap();
        T(p)
    }
    fn game(&self, pattern: Option<&str>) -> Game {
        Game {
            id: "pc:t".into(), name: "Test: Game".into(), store: "PC".into(), dir: self.0.join("game"), exe: None, uri: None,
            steam_id: None, gog_id: None, reg: vec![], art_id: None, last_played: 0,
            saves: vec![SaveRoot { dir: self.0.join("saves"), pattern: pattern.map(Into::into) }],
        }
    }
    fn b(&self) -> PathBuf {
        self.0.join("backups")
    }
    fn leftovers(&self) -> usize {
        fs::read_dir(&self.0).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".gm-")).count()
    }
}
impl Drop for T {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap()
}
fn saved(o: Outcome) -> PathBuf {
    match o {
        Outcome::Saved(b) => b.path,
        Outcome::Unchanged => panic!("unchanged"),
    }
}

#[test]
fn wildcards() {
    assert!(wild("*.sav", "A.SAV") && wild("*", "x") && wild("slot?_*.dat", "Slot1_x.dat"));
    assert!(!wild("*.sav", "a.sav.bak") && !wild("a?", "a"));
}

#[test]
fn restore_folder_and_undo() {
    let (t, env) = (T::new("dir"), Env::load());
    let g = t.game(None);
    let time = fs::metadata(t.0.join("saves/a.sav")).unwrap().modified().unwrap();
    let first = saved(backup::create(&t.b(), &g, &env, Kind::Manual, 20).unwrap());
    assert!(matches!(backup::create(&t.b(), &g, &env, Kind::Auto, 20).unwrap(), Outcome::Unchanged));
    fs::write(t.0.join("saves/a.sav"), "changed").unwrap();
    fs::write(t.0.join("saves/new.sav"), "new").unwrap();
    fs::remove_file(t.0.join("saves/slot/b.sav")).unwrap();
    backup::restore(&t.b(), &g, &env, &first).unwrap();
    assert_eq!(read(&t.0.join("saves/a.sav")), "one");
    assert_eq!(read(&t.0.join("saves/slot/b.sav")), "two");
    assert!(!t.0.join("saves/new.sav").exists());
    let back = fs::metadata(t.0.join("saves/a.sav")).unwrap().modified().unwrap();
    assert!(time.duration_since(back).unwrap_or_default().as_millis() < 2);
    assert_eq!(t.leftovers(), 0);
    let undo = backup::list(&t.b(), &g).into_iter().find(|b| b.kind == Kind::Undo).unwrap();
    backup::restore(&t.b(), &g, &env, &undo.path).unwrap();
    assert_eq!(read(&t.0.join("saves/a.sav")), "changed");
    assert_eq!(read(&t.0.join("saves/new.sav")), "new");
}

#[test]
fn restore_pattern_leaves_other_files() {
    let (t, env) = (T::new("pat"), Env::load());
    let g = t.game(Some("*.sav"));
    let first = saved(backup::create(&t.b(), &g, &env, Kind::Manual, 20).unwrap());
    fs::write(t.0.join("saves/a.sav"), "changed").unwrap();
    fs::write(t.0.join("saves/late.sav"), "x").unwrap();
    fs::write(t.0.join("saves/config.ini"), "keep").unwrap();
    backup::restore(&t.b(), &g, &env, &first).unwrap();
    assert_eq!(read(&t.0.join("saves/a.sav")), "one");
    assert!(!t.0.join("saves/late.sav").exists());
    assert_eq!(read(&t.0.join("saves/config.ini")), "keep");
    assert_eq!(read(&t.0.join("saves/slot/b.sav")), "two");
}

#[test]
fn locked_save_changes_nothing() {
    use std::os::windows::fs::OpenOptionsExt;
    let (t, env) = (T::new("lock"), Env::load());
    let g = t.game(None);
    let first = saved(backup::create(&t.b(), &g, &env, Kind::Manual, 20).unwrap());
    fs::write(t.0.join("saves/a.sav"), "changed").unwrap();
    // Readable by others but not movable, as a running game may hold it.
    let hold = fs::OpenOptions::new().read(true).share_mode(1).open(t.0.join("saves/slot/b.sav")).unwrap();
    assert!(backup::restore(&t.b(), &g, &env, &first).is_err());
    drop(hold);
    assert_eq!(read(&t.0.join("saves/a.sav")), "changed");
    assert_eq!(read(&t.0.join("saves/slot/b.sav")), "two");
    assert_eq!(t.leftovers(), 0);
}

#[test]
fn damaged_backup_is_refused() {
    let (t, env) = (T::new("bad"), Env::load());
    let g = t.game(None);
    let first = saved(backup::create(&t.b(), &g, &env, Kind::Manual, 20).unwrap());
    let mut b = fs::read(&first).unwrap();
    for x in &mut b[30..60] {
        *x ^= 0xff;
    }
    fs::write(&first, b).unwrap();
    fs::write(t.0.join("saves/a.sav"), "changed").unwrap();
    assert!(backup::restore(&t.b(), &g, &env, &first).is_err());
    assert_eq!(read(&t.0.join("saves/a.sav")), "changed");
}

#[test]
fn old_auto_backups_go_manual_stay() {
    let (t, env) = (T::new("keep"), Env::load());
    let g = t.game(None);
    backup::create(&t.b(), &g, &env, Kind::Manual, 2).unwrap();
    for i in 0..4 {
        fs::write(t.0.join("saves/a.sav"), "x".repeat(10 + i)).unwrap();
        backup::create(&t.b(), &g, &env, Kind::Auto, 2).unwrap();
    }
    let l = backup::list(&t.b(), &g);
    assert_eq!(l.iter().filter(|b| b.kind == Kind::Auto).count(), 2);
    assert_eq!(l.iter().filter(|b| b.kind == Kind::Manual).count(), 1);
}
