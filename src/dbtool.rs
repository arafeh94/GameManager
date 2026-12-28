//! Turns Ludusavi's manifest.yaml (MIT, data from PCGamingWiki) into the compact index.
use crate::{norm, Res};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Item {
    alias: Option<String>,
    files: BTreeMap<String, Rule>,
    registry: BTreeMap<String, Rule>,
    install_dir: BTreeMap<String, serde_yaml_ng::Value>,
    launch: BTreeMap<String, Vec<Launch>>,
    steam: Id,
    gog: Id,
    id: Extra,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Id {
    id: Option<u64>,
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Extra {
    steam_extra: Vec<u64>,
    gog_extra: Vec<u64>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Rule {
    tags: Vec<String>,
    when: Vec<When>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Launch {
    when: Vec<When>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct When {
    os: Option<String>,
}

fn windows(w: &[When]) -> bool {
    w.is_empty() || w.iter().any(|w| w.os.as_deref().is_none_or(|o| o == "windows"))
}
fn is_save(r: &Rule) -> bool {
    windows(&r.when) && (r.tags.is_empty() || r.tags.iter().any(|t| t == "save"))
}
fn ids(main: Option<u64>, extra: &[u64]) -> String {
    main.iter().chain(extra).map(|i| i.to_string()).collect::<Vec<_>>().join("|")
}

/// Downloads the newest list and installs it as `data\saves.db`.
pub fn update() -> Res<()> {
    let dir = crate::config::data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let yaml = dir.join("manifest.tmp");
    let url = "https://raw.githubusercontent.com/mtkennerly/ludusavi-manifest/master/data/manifest.yaml";
    let r = crate::art::download(url, &yaml).and_then(|_| std::fs::read_to_string(&yaml).map_err(|e| e.to_string()));
    let _ = std::fs::remove_file(&yaml);
    let db = build(&r?)?;
    // A cut-off or changed file must not replace a good list.
    if db.lines().count() < 30_000 {
        return Err("The downloaded list looks incomplete".into());
    }
    let tmp = dir.join("saves.tmp");
    std::fs::write(&tmp, db).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join("saves.db")).map_err(|e| e.to_string())
}

pub fn build(yaml: &str) -> Res<String> {
    let all: BTreeMap<String, Item> = serde_yaml_ng::from_str(yaml).map_err(|e| e.to_string())?;
    let mut out = String::new();
    for (name, it) in &all {
        let src = it.alias.as_ref().and_then(|a| all.get(a)).unwrap_or(it);
        let mut keys = vec![norm(name)];
        for k in src.install_dir.keys().map(|d| norm(d)) {
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        let pick = |m: &BTreeMap<String, Rule>| {
            m.iter()
                .filter(|(p, r)| is_save(r) && !p.contains("<xdg") && !p.contains(['|', '\t', '\n']))
                .map(|(p, _)| p.as_str())
                .collect::<Vec<_>>()
                .join("|")
        };
        let launch: Vec<&str> = src
            .launch
            .iter()
            .filter(|(p, l)| p.to_lowercase().ends_with(".exe") && l.iter().any(|l| windows(&l.when)))
            .map(|(p, _)| p.as_str())
            .collect();
        out += &[
            name.replace(['\t', '\n'], " "),
            keys.join("|"),
            ids(src.steam.id, &src.id.steam_extra),
            ids(src.gog.id, &src.id.gog_extra),
            pick(&src.files),
            pick(&src.registry),
            launch.join("|"),
        ]
        .join("\t");
        out.push('\n');
    }
    Ok(out)
}
