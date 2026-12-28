//! The save-location index: one line per game, tab separated, built by `dbtool`.
//! Columns: name, keys, steam ids, gog ids, save paths, registry keys, launch paths ('|' between values).
use std::collections::HashMap;

pub struct Db {
    text: std::borrow::Cow<'static, str>,
}

#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    pub name: &'a str,
    pub steam: &'a str,
    pub saves: &'a str,
    pub reg: &'a str,
    pub launch: &'a str,
}

impl Entry<'_> {
    pub fn list(s: &str) -> impl Iterator<Item = &str> {
        s.split('|').filter(|x| !x.is_empty())
    }
}

/// What a caller knows about a game. Ids win over names, names over install folder names.
#[derive(Default, Clone)]
pub struct Want {
    pub steam: Option<String>,
    pub gog: Option<String>,
    pub names: Vec<String>,
}

impl Db {
    /// `data\saves.db` when present (a newer list), else the one inside the program.
    pub fn load() -> Db {
        match std::fs::read_to_string(crate::config::data_dir().join("saves.db")) {
            Ok(s) => Db { text: s.into() },
            Err(_) => Db { text: include_str!("../assets/saves.db").into() },
        }
    }

    pub fn from_text(s: String) -> Db {
        Db { text: s.into() }
    }

    /// Looks all games up in one pass over the text.
    pub fn find(&self, wants: &[Want]) -> Vec<Option<Entry<'_>>> {
        let (mut steam, mut gog, mut names) = (HashMap::new(), HashMap::new(), HashMap::new());
        for (i, w) in wants.iter().enumerate() {
            if let Some(s) = &w.steam {
                steam.entry(s.as_str()).or_insert_with(Vec::new).push(i);
            }
            if let Some(s) = &w.gog {
                gog.entry(s.as_str()).or_insert_with(Vec::new).push(i);
            }
            for n in w.names.iter().filter(|n| n.len() > 1) {
                names.entry(n.as_str()).or_insert_with(Vec::new).push(i);
            }
        }
        let mut best: Vec<(u8, Option<Entry>)> = vec![(0, None); wants.len()];
        for line in self.text.lines() {
            let mut c = line.split('\t');
            let mut col = || c.next().unwrap_or("");
            let (name, keys, st, gg) = (col(), col(), col(), col());
            let e = Entry { name, steam: st, saves: col(), reg: col(), launch: col() };
            let mut hit = |map: &HashMap<&str, Vec<usize>>, k: &str, score: u8| {
                for &i in map.get(k).into_iter().flatten() {
                    if score > best[i].0 {
                        best[i] = (score, Some(e));
                    }
                }
            };
            st.split('|').for_each(|k| hit(&steam, k, 4));
            gg.split('|').for_each(|k| hit(&gog, k, 4));
            keys.split('|').enumerate().for_each(|(n, k)| hit(&names, k, if n == 0 { 3 } else { 2 }));
        }
        best.into_iter().map(|b| b.1).collect()
    }
}
