use crate::controls::{validate, Profile};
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
 CREATE TABLE IF NOT EXISTS keys(game TEXT,k TEXT,v TEXT,source TEXT,PRIMARY KEY(game,k));")?;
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
            "SELECT DISTINCT game FROM keys UNION SELECT DISTINCT game FROM log ORDER BY 1",
        )?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn bindings(&self, game: &str) -> Result<(Profile, Profile)> {
        let db = self.0.lock().unwrap();
        let mut st = db.prepare("SELECT k,v,source FROM keys WHERE game=?")?;
        let mut rows = st.query([game])?;
        let (mut binds, mut sources) = (Profile::new(), Profile::new());
        while let Some(r) = rows.next()? {
            binds.insert(r.get(0)?, r.get(1)?);
            sources.insert(r.get(0)?, r.get(2)?);
        }
        Ok((binds, sources))
    }
    pub fn merge(&self, game: &str, binds: &Profile, source: &str) -> Result<()> {
        game_name(game)?;
        validate(binds)?;
        let mut db = self.0.lock().unwrap();
        let tx = db.transaction()?;
        for (key, v) in binds {
            tx.execute("INSERT INTO keys VALUES(?,?,?,?) ON CONFLICT(game,k) DO UPDATE SET v=excluded.v,source=excluded.source WHERE excluded.source='manual' OR (keys.source!='manual' AND excluded.source!='preset')",params![game,key,v,source])?;
        }
        tx.commit()?;
        Ok(())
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
