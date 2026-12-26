//! Browser extensions, read from the browsers' own files. Removing one is left to its browser, which would otherwise put it back or complain.
use crate::shell::run;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub browser: String,
    pub profile: String,
    pub version: String,
    pub about: String,
    /// None when the browser doesn't let others see it.
    pub on: Option<bool>,
    pub from_store: Option<bool>,
    /// It came with the browser.
    pub bundled: bool,
    pub every_site: bool,
    pub sites: Vec<String>,
    pub powers: Vec<&'static str>,
    pub installed: Option<i64>,
    pub path: String,
    /// The page inside the browser where it can be turned off or removed.
    pub page: Option<String>,
}

/// (browser, its folder in Application Support, the start of its own addresses)
const CHROMIUM: [(&str, &str, &str); 11] = [
    ("Google Chrome", "Google/Chrome", "chrome"), ("Brave Browser", "BraveSoftware/Brave-Browser", "brave"), ("Microsoft Edge", "Microsoft Edge", "edge"),
    ("Arc", "Arc/User Data", "chrome"), ("Vivaldi", "Vivaldi", "vivaldi"), ("Opera", "com.operasoftware.Opera", "opera"), ("Opera GX", "com.operasoftware.OperaGX", "opera"),
    ("Comet", "Comet", "chrome"), ("Chromium", "Chromium", "chrome"), ("Yandex", "Yandex/YandexBrowser", "browser"), ("Ulaa", "Zoho/Ulaa", "chrome"),
];

pub fn find(home: &str) -> Vec<Extension> {
    let base = Path::new(home).join("Library/Application Support");
    let mut out = vec![];
    for (browser, folder, scheme) in CHROMIUM {
        let root = base.join(folder);
        for p in std::iter::once(root.clone()).chain(dirs(&root)).filter(|p| p.join("Extensions").is_dir() || p.join("Secure Preferences").is_file()) { out.extend(chromium(browser, scheme, &p)); }
    }
    for p in dirs(&base.join("Firefox/Profiles")) { out.extend(firefox(&p)); }
    out.extend(safari());
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    out
}
fn dirs(p: &Path) -> Vec<PathBuf> { std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect() }
fn json(p: &Path) -> Value { std::fs::read(p).ok().and_then(|b| serde_json::from_slice(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)).ok()).unwrap_or_default() }
fn text(v: &Value) -> String { v.as_str().unwrap_or("").trim().to_string() }
fn words(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(str::to_string).collect() }

fn chromium(browser: &str, scheme: &str, profile: &Path) -> Vec<Extension> {
    let (secure, plain) = (json(&profile.join("Secure Preferences")), json(&profile.join("Preferences")));
    let setting = |id: &str| { [&secure, &plain].iter().flat_map(|v| ["settings", "opsettings"].map(|k| v["extensions"][k][id].clone())).find(Value::is_object).unwrap_or_default() };
    let mut folders: Vec<(String, PathBuf)> = vec![];
    for d in dirs(&profile.join("Extensions")) {
        let id = d.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // Old versions can linger, so take the one written last.
        let newest = dirs(&d).into_iter().filter(|v| v.join("manifest.json").is_file()).max_by_key(|v| v.metadata().and_then(|m| m.modified()).ok());
        if let (true, Some(v)) = (id.len() == 32, newest) { folders.push((id, v)); }
    }
    // Extensions loaded from a folder of their own aren't copied into the profile.
    for (id, s) in [&secure, &plain].iter().filter_map(|v| v["extensions"]["settings"].as_object()).flatten() {
        let p = text(&s["path"]);
        if s["location"].as_i64() == Some(4) && p.starts_with('/') && !folders.iter().any(|f| f.0 == *id) { folders.push((id.clone(), p.into())); }
    }
    let who = profile.file_name().unwrap_or_default().to_string_lossy().into_owned();
    folders.into_iter().filter_map(|(id, path)| {
        let m = json(&path.join("manifest.json"));
        if !m.is_object() || m.get("theme").is_some() || m.get("mod").is_some() { return None; } // Themes only change looks.
        let s = setting(&id);
        // 5 and 10 are parts of the browser itself.
        if matches!(s["location"].as_i64(), Some(5 | 10)) { return None; }
        let off = s["state"].as_i64() == Some(0) || match &s["disable_reasons"] { Value::Array(a) => !a.is_empty(), Value::Number(n) => n.as_i64() != Some(0), _ => false };
        let mut asks = [words(&m["permissions"]), words(&m["host_permissions"])].concat();
        for c in m["content_scripts"].as_array().into_iter().flatten() { asks.extend(words(&c["matches"])); }
        let update = text(&m["update_url"]);
        let mut e = Extension {
            id: format!("ext:{browser}/{who}/{id}"), name: local(&path, &m, &text(&m["name"])), browser: browser.into(), profile: who.clone(), version: text(&m["version"]),
            about: local(&path, &m, &text(&m["description"])), on: s.is_object().then_some(!off),
            from_store: Some(s["location"].as_i64() != Some(4) && (s["from_webstore"].as_bool() == Some(true) || ["google.com/", "microsoft.com/", "opera.com/", "googleapis.com/"].iter().any(|h| update.split("//").nth(1).is_some_and(|u| u.split('/').next().is_some_and(|d| format!("{d}/").ends_with(h)))))),
            // Counted in millionths of a second since 1601.
            installed: s["first_install_time"].as_str().or(s["install_time"].as_str()).and_then(|t| t.parse::<i64>().ok()).filter(|t| *t > 0).map(|t| t / 1_000_000 - 11_644_473_600),
            bundled: s["was_installed_by_default"].as_bool() == Some(true),
            path: path.to_string_lossy().into_owned(), page: Some(format!("{scheme}://extensions/?id={id}")), ..Default::default()
        };
        weigh(&mut e, &asks);
        Some(e)
    }).collect()
}
/// Names such as "__MSG_appName__" stand for a line in the extension's language files.
fn local(path: &Path, m: &Value, s: &str) -> String {
    let Some(key) = s.strip_prefix("__MSG_").and_then(|k| k.strip_suffix("__")) else { return s.into() };
    let lang = text(&m["default_locale"]);
    ["en", "en_US", lang.as_str()].iter().filter(|l| !l.is_empty()).find_map(|l| {
        let all = json(&path.join("_locales").join(l).join("messages.json"));
        all.as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| text(&v["message"])).filter(|t| !t.is_empty())
    }).unwrap_or_else(|| "Unnamed extension".into())
}
fn firefox(profile: &Path) -> Vec<Extension> {
    let who = profile.file_name().unwrap_or_default().to_string_lossy().into_owned();
    json(&profile.join("extensions.json"))["addons"].as_array().into_iter().flatten()
        .filter(|a| a["type"] == "extension" && !text(&a["location"]).starts_with("app-system") && a["location"] != "app-builtin" && a["location"] != "app-builtin-addons").map(|a| {
            let id = text(&a["id"]);
            let mut e = Extension {
                id: format!("ext:Firefox/{who}/{id}"), name: text(&a["defaultLocale"]["name"]), browser: "Firefox".into(), profile: who.clone(), version: text(&a["version"]), about: text(&a["defaultLocale"]["description"]),
                on: a["active"].as_bool(), from_store: Some(text(&a["sourceURI"]).starts_with("https://addons.mozilla.org/")), installed: a["installDate"].as_i64().map(|t| t / 1000), path: text(&a["path"]),
                page: Some("about:addons".into()), ..Default::default()
            };
            weigh(&mut e, &[words(&a["userPermissions"]["permissions"]), words(&a["userPermissions"]["origins"])].concat());
            e
        }).collect()
}
/// Safari's come inside apps. Which of them are on is kept where only Safari may look.
fn safari() -> Vec<Extension> {
    ["com.apple.Safari.web-extension", "com.apple.Safari.extension", "com.apple.Safari.content-blocker"].iter()
        .flat_map(|k| run("/usr/bin/pluginkit", &["-mAvv", "-p", k], Duration::from_secs(20)).out.split("\n\n").filter_map(|b| plugin(b, k.ends_with("blocker"))).collect::<Vec<_>>()).collect()
}
fn plugin(block: &str, blocker: bool) -> Option<Extension> {
    let head = block.lines().find(|l| l.contains('(') && !l.contains(" = "))?.trim_start_matches(['+', '-', '!', '?', ' ']);
    let (id, version) = head.trim_end_matches(')').split_once('(')?;
    let field = |k: &str| block.lines().find_map(|l| l.trim().strip_prefix(k)?.trim().strip_prefix("= ")).map(str::to_string);
    let path = field("Path")?;
    if id.starts_with("com.apple.") || path.starts_with("/System/") { return None; }
    let name = field("Display Name").unwrap_or_else(|| id.into());
    let mut e = Extension { id: format!("ext:Safari//{id}"), name, browser: "Safari".into(), version: version.into(), path, ..Default::default() };
    if blocker { e.powers.push("block content"); }
    let m = json(&Path::new(&e.path).join("Contents/Resources/manifest.json"));
    if m.is_object() {
        let mut asks = [words(&m["permissions"]), words(&m["host_permissions"])].concat();
        for c in m["content_scripts"].as_array().into_iter().flatten() { asks.extend(words(&c["matches"])); }
        weigh(&mut e, &asks);
    }
    Some(e)
}
/// Turns what it asked for into what that means.
fn weigh(e: &mut Extension, asks: &[String]) {
    for a in asks {
        match a.as_str() {
            "<all_urls>" | "*://*/*" | "http://*/*" | "https://*/*" | "http*://*/*" | "file:///*" => e.every_site = true,
            "cookies" => e.powers.push("read cookies"), "history" => e.powers.push("read your history"), "webRequestBlocking" | "webRequest" => e.powers.push("watch what pages load"),
            "proxy" => e.powers.push("redirect your traffic"), "nativeMessaging" => e.powers.push("talk to an app on this Mac"), "clipboardRead" => e.powers.push("read the clipboard"),
            "management" => e.powers.push("control other extensions"), "debugger" => e.powers.push("take full control of pages"), "downloads" => e.powers.push("manage downloads"),
            "bookmarks" => e.powers.push("read bookmarks"), "desktopCapture" | "tabCapture" => e.powers.push("record tabs or the screen"),
            s => if let Some((_, rest)) = s.split_once("://") { let h = rest.split('/').next().unwrap_or("").trim_start_matches("*.").to_string(); if !h.is_empty() && h != "*" { e.sites.push(h); } }
        }
    }
    for l in [&mut e.sites] { l.sort(); l.dedup(); }
    e.powers.sort();
    e.powers.dedup();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn reads_what_an_extension_can_do_and_whether_it_is_on() {
        let t = std::env::temp_dir().join(format!("lc-ext-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let p = t.join("Library/Application Support/Google/Chrome/Default");
        let id = "a".repeat(32);
        let v = p.join(format!("Extensions/{id}/1.0_0"));
        fs::create_dir_all(v.join("_locales/en")).unwrap();
        fs::write(v.join("manifest.json"), r#"{"name":"__MSG_n__","version":"1.0","default_locale":"en","permissions":["cookies","https://*.bank.example/*"],"content_scripts":[{"matches":["<all_urls>"]}],"update_url":"https://clients2.google.com/x"}"#).unwrap();
        fs::write(v.join("_locales/en/messages.json"), r#"{"N":{"message":"Helper"}}"#).unwrap();
        let own = "b".repeat(32);
        let side = t.join("side");
        fs::create_dir_all(&side).unwrap();
        fs::write(side.join("manifest.json"), r#"{"name":"Side","version":"2","update_url":"https://evil.example/google.com/x"}"#).unwrap();
        fs::write(p.join("Secure Preferences"), format!(r#"{{"extensions":{{"settings":{{"{id}":{{"location":1,"disable_reasons":[1],"first_install_time":"13300000000000000"}},"{own}":{{"location":4,"path":"{}"}}}}}}}}"#, side.display())).unwrap();
        let f = t.join("Library/Application Support/Firefox/Profiles/x.default");
        fs::create_dir_all(&f).unwrap();
        fs::write(f.join("extensions.json"), r#"{"addons":[{"id":"q@q","type":"extension","location":"app-profile","active":true,"version":"3","defaultLocale":{"name":"Fox"},"sourceURI":"https://addons.mozilla.org/f.xpi","userPermissions":{"permissions":[],"origins":["https://*/*"]}},{"id":"b","type":"extension","location":"app-builtin","active":true}]}"#).unwrap();
        let all: Vec<_> = find(t.to_str().unwrap()).into_iter().filter(|e| e.browser != "Safari").collect();
        assert_eq!(all.iter().map(|e| (e.name.as_str(), e.on, e.from_store, e.every_site)).collect::<Vec<_>>(),
                   [("Fox", Some(true), Some(true), true), ("Helper", Some(false), Some(true), true), ("Side", Some(true), Some(false), false)]);
        assert_eq!((all[1].powers.clone(), all[1].sites.clone(), all[1].installed), (vec!["read cookies"], vec!["bank.example".to_string()], Some(1_655_526_400)));
        fs::remove_dir_all(t).unwrap();
    }
    #[test]
    fn reads_safaris_list() {
        let e = plugin("     com.x.Ext(1.4)\n\t            Path = /Applications/X.app/Contents/PlugIns/E.appex\n\t    Display Name = X Helper\n", false).unwrap();
        assert_eq!((e.name.as_str(), e.version.as_str(), e.on), ("X Helper", "1.4", None));
        assert!(plugin("(3 plug-ins)", false).is_none());
    }
}
