use crate::{
    context::{mode_of, valid_mode, Action, Layout, Timing},
    controls::{validate, Profile},
};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::Mutex};

pub struct Memory(Mutex<Connection>);
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Note {
    pub id: i64,
    pub at: String,
    pub kind: String,
    pub text: String,
}
pub fn game_name(game: &str) -> Result<()> {
    ensure!(
        !game.trim().is_empty()
            && game.len() <= 100
            && game
                .chars()
                .all(|c| c.is_alphanumeric() || " -_.".contains(c)),
        "Неверное имя игры"
    );
    Ok(())
}
impl Memory {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch("PRAGMA journal_mode=WAL;
 CREATE TABLE IF NOT EXISTS log(id INTEGER PRIMARY KEY,game TEXT,at TEXT DEFAULT (datetime('now','localtime')),kind TEXT,body TEXT);
 CREATE INDEX IF NOT EXISTS latest ON log(game,id);
 CREATE TABLE IF NOT EXISTS modes(game TEXT,mode TEXT,label TEXT,PRIMARY KEY(game,mode));
 CREATE TABLE IF NOT EXISTS timing(game TEXT,k TEXT,ms INTEGER,repeats INTEGER,evidence TEXT,PRIMARY KEY(game,k));
 CREATE TABLE IF NOT EXISTS keys(game TEXT,k TEXT,v TEXT,source TEXT,PRIMARY KEY(game,k));
 INSERT OR IGNORE INTO timing(game,k,ms,repeats,evidence) SELECT game,k,0,0,'' FROM keys;")?;
        let this = Self(Mutex::new(db));
        for (name, src) in [
            ("Универсальный", include_str!("../profiles/generic.toml")),
            ("Minecraft", include_str!("../profiles/minecraft.toml")),
            ("GTA VI", include_str!("../profiles/gta6.toml")),
        ] {
            let p: Profile = toml::from_str(src)?;
            this.merge(name, &p, "preset")?;
        }
        Ok(this)
    }
    pub fn note(&self, game: &str, kind: &str, text: &str) -> Result<()> {
        let db = self.0.lock().unwrap();
        db.execute(
            "INSERT INTO log(game,kind,body) VALUES(?,?,?)",
            params![game, kind, text],
        )?;
        Ok(())
    }
    pub fn history(&self, game: &str, n: u32) -> Result<Vec<Note>> {
        let db = self.0.lock().unwrap();
        let mut st =
            db.prepare("SELECT id,at,kind,body FROM log WHERE game=? ORDER BY id DESC LIMIT ?")?;
        let rows = st.query_map(params![game, n.min(500)], |r| {
            Ok(Note {
                id: r.get(0)?,
                at: r.get(1)?,
                kind: r.get(2)?,
                text: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn games(&self) -> Result<Vec<String>> {
        let db = self.0.lock().unwrap();
        let mut st = db.prepare(
            "SELECT DISTINCT game FROM keys UNION SELECT DISTINCT game FROM log UNION SELECT DISTINCT game FROM modes ORDER BY 1",
        )?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn layout(&self, game: &str) -> Result<Layout> {
        let db = self.0.lock().unwrap();
        let mut layout = Layout::default();
        let mut st = db.prepare("SELECT mode,label FROM modes WHERE game=?")?;
        let mut rows = st.query([game])?;
        while let Some(r) = rows.next()? {
            layout.modes.insert(r.get(0)?, r.get(1)?);
        }
        let mut st=db.prepare("SELECT k,v,source,coalesce(ms,0),coalesce(repeats,0),coalesce(evidence,'') FROM keys LEFT JOIN timing USING(game,k) WHERE game=? AND source!='hidden'")?;
        let mut rows = st.query([game])?;
        while let Some(r) = rows.next()? {
            let key: String = r.get(0)?;
            layout.modes.entry(mode_of(&key).to_string()).or_default();
            layout.actions.insert(
                key,
                Action {
                    button: r.get(1)?,
                    source: r.get(2)?,
                    timing: Timing {
                        ms: r.get(3)?,
                        repeats: r.get(4)?,
                    },
                    evidence: r.get(5)?,
                },
            );
        }
        Ok(layout)
    }
    pub fn mode(&self, game: &str, id: &str, label: &str) -> Result<()> {
        game_name(game)?;
        ensure!(
            valid_mode(id) && label.chars().count() <= 48 && !label.chars().any(char::is_control),
            "Код режима — латиница, цифры, точка, дефис или подчёркивание"
        );
        self.0.lock().unwrap().execute("INSERT INTO modes VALUES(?,?,?) ON CONFLICT(game,mode) DO UPDATE SET label=excluded.label",params![game,id,label])?;
        Ok(())
    }
    pub fn bindings(&self, game: &str) -> Result<(Profile, Profile)> {
        let l = self.layout(game)?;
        Ok((
            l.actions
                .iter()
                .map(|(k, a)| (k.clone(), a.button.clone()))
                .collect(),
            l.actions.into_iter().map(|(k, a)| (k, a.source)).collect(),
        ))
    }
    pub fn merge(&self, game: &str, binds: &Profile, source: &str) -> Result<()> {
        game_name(game)?;
        validate(binds)?;
        for (k, v) in binds {
            self.save_action(
                game,
                k,
                &Action {
                    button: v.clone(),
                    ..Default::default()
                },
                source,
            )?;
        }
        Ok(())
    }
    pub fn save_action(&self, game: &str, key: &str, a: &Action, source: &str) -> Result<bool> {
        game_name(game)?;
        a.check(key)?;
        ensure!(
            matches!(source, "manual" | "screen" | "preset"),
            "Неверный источник"
        );
        let mut db = self.0.lock().unwrap();
        let tx = db.transaction()?;
        let changed = tx.execute(
            "INSERT INTO keys VALUES(?,?,?,?)
             ON CONFLICT(game,k) DO UPDATE SET v=excluded.v,source=excluded.source
             WHERE excluded.source='manual' OR (keys.source NOT IN ('manual','hidden')
             AND excluded.source='screen' AND (keys.source='preset' OR keys.v<>excluded.v
             OR EXISTS (SELECT 1 FROM timing WHERE game=keys.game AND k=keys.k
             AND (ms<>?5 OR repeats<>?6))))",
            params![game, key, a.button, source, a.timing.ms, a.timing.repeats],
        )?;
        if changed > 0 {
            tx.execute(
                "INSERT OR REPLACE INTO timing VALUES(?,?,?,?,'')",
                params![game, key, a.timing.ms, a.timing.repeats],
            )?;
        }
        tx.commit()?;
        Ok(changed > 0)
    }
    pub fn hide(&self, game: &str, key: &str) -> Result<()> {
        self.0.lock().unwrap().execute(
            "UPDATE keys SET source='hidden' WHERE game=? AND k=?",
            params![game, key],
        )?;
        Ok(())
    }
    pub fn evidence(&self, game: &str, key: &str, a: &Action, effect: &str) -> Result<bool> {
        if !matches!(effect, "yes" | "no") {
            return Ok(false);
        }
        let n=self.0.lock().unwrap().execute("INSERT INTO timing SELECT game,k,?3,?4,?5 FROM keys WHERE game=?1 AND k=?2 AND v=?6 AND source=?7 ON CONFLICT(game,k) DO UPDATE SET evidence=excluded.evidence WHERE timing.ms=excluded.ms AND timing.repeats=excluded.repeats",
           params![game,key,a.timing.ms,a.timing.repeats,effect,a.button,a.source])?;
        Ok(n > 0)
    }
}
#[test]
fn manual_priority() {
    let db = Memory::open(Path::new(":memory:")).unwrap();
    for (src, value) in [("manual", "square"), ("screen", "circle")] {
        db.merge(
            "Game",
            &Profile::from([("foot.pick".into(), value.into())]),
            src,
        )
        .unwrap();
    }
    assert_eq!(db.bindings("Game").unwrap().0["foot.pick"], "square");
}
#[test]
fn timing_and_review_are_kept_across_rescans() {
    let db = Memory::open(Path::new(":memory:")).unwrap();
    let key = "minigame.fishing.cast";
    db.mode("T", "minigame.fishing", "Рыбалка").unwrap();
    let mut a: Action =
        serde_json::from_str(r#"{"button":"ls_up+l1","ms":100,"repeats":2}"#).unwrap();
    assert!(db.save_action("T", key, &a, "screen").unwrap());
    let layout = db.layout("T").unwrap();
    assert_eq!(layout.modes["minigame.fishing"], "Рыбалка");
    let before = &layout.actions[key];
    assert_eq!(before.timing.repeats, 2);
    assert!(db.evidence("T", key, before, "yes").unwrap());
    assert!(!db.save_action("T", key, &a, "screen").unwrap());
    assert_eq!(db.layout("T").unwrap().actions[key].evidence, "yes");
    a.timing.ms = 200;
    assert!(db.save_action("T", key, &a, "screen").unwrap());
    assert!(!db.evidence("T", key, before, "no").unwrap());
    assert!(db.layout("T").unwrap().actions[key].evidence.is_empty());
    db.hide("T", key).unwrap();
    assert!(!db.save_action("T", key, &a, "screen").unwrap());
    assert!(db.layout("T").unwrap().actions.is_empty());
    assert!(db.save_action("T", key, &a, "manual").unwrap());
}
