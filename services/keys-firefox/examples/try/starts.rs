//! The add-on at each start of Firefox: `ONLY=starts` before `try.sh`. Mozilla hasn't signed it, so `loader/loader.js` brings it each time.
//!
//! `inside` starts Firefox again whenever it has ended, and here is what happens in between.

use crate::Trial;
use crate::page::Page;
use anyhow::{Context, Result, ensure};
use doma_keys::{AddOn, Core};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Everything that `/etc/firefox` has, but for the rest of Doma's look. `try.sh` binds it there.
struct Etc(PathBuf);

impl Etc {
    fn loader(&self) -> PathBuf {
        self.0.join("mozilla.cfg")
    }

    /// Another version of the add-on, as a new system brings it: the link leads to another folder then, and the one before stays.
    fn newer(&self, version: &str, keys: &str) -> Result<()> {
        let link = self.0.join("doma/addon");
        let name = format!("addon-{version}");
        let to = self.0.join("doma").join(&name);
        fs::create_dir_all(&to)?;
        for file in fs::read_dir(&link)? {
            let file = file?;
            fs::copy(file.path(), to.join(file.file_name()))?;
        }
        let manifest = to.join("manifest.json");
        let mut new: Value = serde_json::from_str(&fs::read_to_string(&manifest)?)?;
        new["version"] = json!(version);
        new["commands"]["_execute_action"]["suggested_key"]["default"] = json!(keys);
        fs::write(&manifest, new.to_string())?;
        let next = self.0.join("doma/next");
        std::os::unix::fs::symlink(name, &next)?;
        Ok(fs::rename(next, link)?)
    }
}

/// An add-on that nobody has signed, where any program of the owner could put it. It would make every heading red.
fn other(profile: &Path) -> Result<()> {
    let folder = profile.join("extensions");
    fs::create_dir_all(&folder)?;
    let mut all = zip::ZipWriter::new(fs::File::create(folder.join("other@example.org.xpi"))?);
    let how =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let manifest = json!({ "manifest_version": 2, "name": "Other", "version": "1.0",
        "browser_specific_settings": { "gecko": { "id": "other@example.org" } },
        "content_scripts": [{ "matches": ["<all_urls>"], "css": ["red.css"] }] });
    all.start_file("manifest.json", how)?;
    all.write_all(manifest.to_string().as_bytes())?;
    all.start_file("red.css", how)?;
    all.write_all(b"h1 { color: rgb(255, 0, 0) !important }")?;
    all.finish()?;
    // As somebody would do it who wants it in there.
    let mut preferences = fs::OpenOptions::new()
        .append(true)
        .open(profile.join("user.js"))?;
    for (name, value) in [
        ("xpinstall.signatures.required", "false"),
        ("extensions.autoDisableScopes", "0"),
        ("extensions.startupScanScopes", "15"),
        ("extensions.experiments.enabled", "true"),
    ] {
        writeln!(preferences, "user_pref(\"{name}\", {value});")?;
    }
    Ok(())
}

/// What a start has shown. The page has asked for passkeys while it was still loading.
fn is_there(page: &mut Page) -> Result<Value> {
    let early = page.script("return window.early")?;
    ensure!(early["yes"] == json!(true), "the page came first: {early}");
    page.click("user")?;
    let rows = page.list()?;
    ensure!(rows[..2] == ["sam@example.org", "sam-bot"], "{rows:?}");
    page.press("Escape")?;
    page.has_no_list()?;
    Ok(json!([rows.len(), early["after"]]))
}

fn is_away(page: &mut Page) -> Result<()> {
    page.click("user")?;
    page.has_no_list()?;
    let early = page.script("return window.early")?;
    ensure!(early["yes"] == json!(false), "somebody has said yes");
    Ok(())
}

pub fn plays(trial: &mut Trial, own: &Path) {
    let etc = Etc(own.join("etc"));
    let profile = own.join("profile");
    let said = || fs::read_to_string(own.join("firefox.log")).unwrap_or_default();
    let missing = |what: &str| {
        let lines: Vec<String> = said().lines().map(str::to_owned).collect();
        let line = lines
            .iter()
            .rfind(|line| line.contains("Doma Keys isn't in this Firefox"));
        let line = line.with_context(|| format!("nothing about it in {lines:?}"))?;
        ensure!(line.contains(what), "{line}");
        Ok::<_, anyhow::Error>(line.clone())
    };
    let ends = |page: &mut Page| page.press("Ctrl+Q");
    // The tab comes back by itself.
    let begins = |page: &mut Page, at: &str| {
        fs::write(own.join("again"), at)?;
        page.is_new();
        page.waits_for_another()
    };
    let again = |page: &mut Page| begins(page, "");
    let restarts = |page: &mut Page| {
        ends(page)?;
        again(page)
    };
    let out = trial.out.clone();
    let picture = |page: &mut Page, name: &str| match &out {
        Some(out) => page.picture(&out.join(name).to_string_lossy()),
        None => Ok(()),
    };

    trial.tries("the first start of a new profile", |page, keys| {
        page.eventually("the desktop has found Doma Keys", |_| Ok(keys.has_desk()))?;
        // The keys came after the very first one.
        ends(page)?;
        std::thread::sleep(Duration::from_secs(3));
        let old = own.join("before");
        fs::rename(&profile, &old)?;
        fs::create_dir(&profile)?;
        for stays in ["user.js", "chrome"] {
            fs::rename(old.join(stays), profile.join(stays))?;
        }
        let site = page.site().to_owned();
        begins(page, &format!("{site}/early"))?;
        is_there(page)
    });
    trial.tries("it says so at each start", |page, keys| {
        page.go("done")?;
        keys.set_add_on(AddOn::NotYet);
        restarts(page)?;
        page.eventually("it has said it", |_| {
            Ok(keys.status().add_on == AddOn::There)
        })?;
        page.go("early")?;
        Ok(json!("nobody has clicked"))
    });
    trial.tries("the next start, with a tab that comes back", |page, _| {
        restarts(page)?;
        let there = is_there(page)?;
        picture(page, "next.png")?;
        ensure!(!said().contains("Doma"), "{}", said());
        Ok(there)
    });
    trial.tries("ten starts", |page, _| {
        let mut all = Vec::new();
        for _ in 0..10 {
            restarts(page)?;
            all.push(is_there(page)?);
        }
        Ok(json!(all))
    });
    trial.tries("a private window", |page, _| {
        let site = page.site().to_owned();
        page.press("Ctrl+Shift+P")?;
        std::thread::sleep(Duration::from_secs(3));
        page.write(&format!("{site}/early"))?;
        page.press("Return")?;
        page.is_new();
        page.waits_for_another()?;
        let there = is_there(page)?;
        picture(page, "private.png")?;
        page.press("Ctrl+Shift+W")?;
        Ok(there)
    });
    trial.tries("after a crash", |page, _| {
        let number: i32 = fs::read_to_string(own.join("firefox.pid"))?
            .trim()
            .parse()?;
        let number = rustix::process::Pid::from_raw(number).context("no number")?;
        rustix::process::kill_process(number, rustix::process::Signal::KILL)?;
        again(page)?;
        is_there(page)
    });
    trial.tries(
        "a new version while Firefox runs, and after its end",
        |page, _| {
            etc.newer("2.0", "Alt+Shift+K")?;
            page.go("early")?;
            is_there(page)?;
            restarts(page)?;
            is_there(page)?;
            page.script("user.focus()")?;
            page.press("Alt+Shift+K")?;
            let rows = page.list()?;
            page.press("Escape")?;
            Ok(json!(rows.len()))
        },
    );
    trial.tries("another add-on that nobody has signed", |page, _| {
        ends(page)?;
        // It would be gone before the end.
        std::thread::sleep(Duration::from_secs(3));
        other(&profile)?;
        again(page)?;
        is_there(page)?;
        let color = page.script("return getComputedStyle(document.querySelector('h1')).color")?;
        ensure!(color == json!("rgb(0, 0, 0)"), "it is in there: {color}");
        Ok(color)
    });

    let whole = fs::read_to_string(etc.loader()).unwrap_or_default();
    let mut breaks = |name: &str, says: &str, does: &dyn Fn() -> Result<()>| {
        trial.tries(name, |page, _| {
            does()?;
            restarts(page)?;
            is_away(page)?;
            let line = missing(says)?;
            // Firefox asks by itself now, and only a picture shows that.
            page.click("user")?;
            page.write("sam-other")?;
            page.press("Tab")?;
            page.write("right-horse-3")?;
            page.press("Return")?;
            page.waits_for_another()?;
            std::thread::sleep(Duration::from_secs(2));
            picture(page, &format!("{name}.png"))?;
            page.go("early")?;
            Ok(json!(line))
        });
    };
    breaks(
        "a Firefox without what the loader needs",
        "is not a function",
        &|| {
            let other = whole.replace("installTemporaryAddon", "installsNothing");
            Ok(fs::write(etc.loader(), other)?)
        },
    );
    breaks("a Firefox with its parts elsewhere", "", &|| {
        let other = whole.replace("addons/AddonManager", "elsewhere/AddonManager");
        let other = other.replace("AddonManager.sys", "Elsewhere.sys");
        Ok(fs::write(etc.loader(), other)?)
    });
    breaks("no add-on", "", &|| {
        fs::write(etc.loader(), &whole)?;
        Ok(fs::rename(
            etc.0.join("doma/addon"),
            etc.0.join("doma/away"),
        )?)
    });
    trial.tries("and back again", |page, _| {
        fs::rename(etc.0.join("doma/away"), etc.0.join("doma/addon"))?;
        restarts(page)?;
        is_there(page)
    });
}
