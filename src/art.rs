//! Covers, banners and logos: from Steam's own files on this PC, else downloaded once into `data\art`.
use crate::env::Env;
use crate::{config, Res};
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Cover,
    Hero,
    Logo,
}
impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Cover, Kind::Hero, Kind::Logo];
    fn file(self) -> &'static str {
        match self {
            Kind::Cover => "cover.jpg",
            Kind::Hero => "hero.jpg",
            Kind::Logo => "logo.png",
        }
    }
    /// Names in Steam's cache, and in its asset list.
    fn steam(self) -> (&'static [&'static str], &'static [&'static str]) {
        match self {
            Kind::Cover => (&["library_600x900.jpg", "library_capsule.jpg"], &["library_capsule_2x", "library_capsule"]),
            Kind::Hero => (&["library_hero.jpg"], &["library_hero_2x", "library_hero"]),
            Kind::Logo => (&["logo.png"], &["library_logo_2x", "library_logo", "logo"]),
        }
    }
}

pub fn download(url: &str, to: &Path) -> Res<()> {
    let ok = Command::new("curl.exe")
        .args(["-sfL", "--proto", "=https", "--proto-redir", "=https", "--max-time", "90", "-o"])
        .arg(to)
        .arg(url)
        .creation_flags(0x0800_0000)
        .status()
        .map_err(|e| e.to_string())?
        .success();
    if ok { Ok(()) } else { Err("Could not download. Check the internet connection".into()) }
}

fn in_steam(env: &Env, id: &str, k: Kind) -> Option<PathBuf> {
    let dir = env.steam.as_ref()?.join("appcache\\librarycache").join(id);
    let names = k.steam().0;
    let direct = names.iter().map(|n| dir.join(n)).find(|p| p.is_file());
    direct.or_else(|| {
        let subs = fs::read_dir(&dir).ok()?.flatten().filter(|e| e.path().is_dir());
        subs.flat_map(|s| names.iter().map(move |n| s.path().join(n))).find(|p| p.is_file())
    })
}

/// The picture's file, or None when this game has none. Slow only the first time.
pub fn get(env: &Env, id: &str, k: Kind) -> Option<PathBuf> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if let Some(p) = in_steam(env, id, k) {
        return Some(p);
    }
    let dir = config::data_dir().join("art").join(id);
    let file = dir.join(k.file());
    if file.is_file() {
        return Some(file);
    }
    // An empty marker means Steam was asked and has no such picture.
    let none = dir.join(format!("{}.none", k.file()));
    if none.is_file() {
        return None;
    }
    fs::create_dir_all(&dir).ok()?;
    let cdn = "https://shared.fastly.steamstatic.com/store_item_assets";
    let tmp = dir.join(format!("{}.tmp", k.file()));
    let mut urls = vec![];
    let list = dir.join(format!("{}.json", k.file()));
    let q = format!(
        "https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json=%7B%22ids%22%3A%5B%7B%22appid%22%3A{id}%7D%5D%2C\
         %22context%22%3A%7B%22language%22%3A%22english%22%2C%22country_code%22%3A%22US%22%7D%2C\
         %22data_request%22%3A%7B%22include_assets%22%3Atrue%7D%7D"
    );
    download(&q, &list).ok()?;
    let j: serde_json::Value = serde_json::from_slice(&fs::read(&list).ok()?).ok()?;
    let _ = fs::remove_file(&list);
    let a = &j["response"]["store_items"][0]["assets"];
    if let (Some(fmt), Some(n)) = (a["asset_url_format"].as_str(), k.steam().1.iter().find_map(|n| a[*n].as_str())) {
        urls.push(format!("{cdn}/{}", fmt.replace("${FILENAME}", n)));
    }
    // Older games keep their pictures under fixed names.
    let fixed = match k {
        Kind::Cover => "library_600x900_2x.jpg",
        Kind::Hero => "library_hero.jpg",
        Kind::Logo => "logo.png",
    };
    urls.push(format!("{cdn}/steam/apps/{id}/{fixed}"));
    for u in urls {
        if download(&u, &tmp).is_ok() && fs::rename(&tmp, &file).is_ok() {
            return Some(file);
        }
    }
    let _ = fs::write(none, "");
    None
}
