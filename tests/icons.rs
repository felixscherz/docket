//! Icons of bots and projects (docs/specs/icons.md).

mod common;
use common::{dk_bin, Env};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot much of a picture";
const SVG: &str = "<!DOCTYPE svg>\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>";

/// One request to `dk serve`, as a client sends it.
fn ask(e: &Env, req: Value) -> Value {
    let mut s = std::os::unix::net::UnixStream::connect(e.root().join("state/dk.sock")).unwrap();
    writeln!(s, "{req}").unwrap();
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

fn snapshot(e: &Env) -> Value {
    ask(e, json!({"op": "watch"}))["snapshot"].clone()
}

/// The bot's or project's icon in the snapshot, found by its folder; checks that it is as available as `ok` says.
fn icon_in_snapshot(e: &Env, dir: &Path) -> Value {
    let snap = snapshot(e);
    let at = json!(dir);
    let all = snap["bots"].as_array().unwrap().iter();
    let all = all.chain(snap["projects"].as_array().unwrap());
    let found = all.clone().find(|x| x["path"] == at);
    let x = found.unwrap_or_else(|| panic!("{} not in {snap:#}", dir.display()));
    assert!(x["status"] == "ok" || x["available"] == true, "{x:#}");
    x["icon"].clone()
}

/// A bot `po` and a project `acme`, each with its config file and its `dk … icon` command.
struct Kind {
    dir: PathBuf,
    file: PathBuf,
    cmd: [&'static str; 3],
    space: String,
    what: &'static str,
}

fn both(e: &Env) -> [Kind; 2] {
    let bot = e.bot("po");
    let project = e.project("acme", &[]);
    [
        Kind {
            file: bot.join("bot.toml"),
            dir: bot,
            cmd: ["bot", "icon", "po"],
            space: "bot:po".into(),
            what: "bot",
        },
        Kind {
            file: project.join("docket.toml"),
            dir: project,
            cmd: ["project", "icon", "acme"],
            space: "project:acme".into(),
            what: "project",
        },
    ]
}

fn icon(e: &Env, k: &Kind, args: &[&str]) -> common::Out {
    e.dk(&[&k.cmd[..], args].concat())
}

fn show(e: &Env, k: &Kind) -> Value {
    icon(e, k, &["--json"]).ok().json()
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn defaults_come_from_the_name() {
    let e = Env::serving();
    let [bot, project] = both(&e);
    for (k, text, color) in [(&bot, "P", "#8560ac"), (&project, "A", "#008478")] {
        let want = json!({"text": text, "color": color, "image": null, "problem": null});
        assert_eq!(icon_in_snapshot(&e, &k.dir), want);
        assert_eq!(
            show(&e, k),
            json!({"settings": {"color": null, "text": null, "image": null}, "icon": want})
        );
    }
    let out = icon(&e, &bot, &[]);
    assert!(
        out.ok().stdout.contains("#8560ac (default)"),
        "{}",
        out.stdout
    );
    // The project around the current folder.
    let out = e.dk_in(&project.dir, &["project", "icon", "--text", "AC", "--json"]);
    assert_eq!(out.ok().json()["icon"]["text"], "AC");
    e.dk(&["project", "icon"]).fails();
}

#[test]
fn each_setting_is_set_and_cleared_keeping_the_file() {
    let e = Env::serving();
    for k in both(&e) {
        let before = format!("# kept above\n{}\n# kept below\n", read(&k.file));
        std::fs::write(&k.file, &before).unwrap();
        std::fs::write(k.dir.join("logo.png"), PNG).unwrap();
        let logo = k.dir.join("logo.png");
        for (flag, value, key, written, resolved) in [
            ("--color", "violet", "color", "violet", json!("#8560ac")),
            ("--color", "#AaBbCc", "color", "#AaBbCc", json!("#aabbcc")),
            ("--text", "é🦀", "text", "é🦀", json!("é🦀")),
            (
                "--image",
                logo.to_str().unwrap(),
                "image",
                "logo.png",
                Value::Null,
            ),
        ] {
            let v = icon(&e, &k, &[flag, value, "--json"]).ok().json();
            assert_eq!(v["settings"][key], written);
            if key == "image" {
                let token = v["icon"]["image"].as_str().unwrap();
                assert!(
                    token.len() == 16
                        && token
                            .bytes()
                            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                    "{token}"
                );
            } else {
                assert_eq!(v["icon"][key], resolved);
            }
            assert_eq!(v["icon"]["problem"], Value::Null);
            assert_eq!(icon_in_snapshot(&e, &k.dir), v["icon"]);
            let text = read(&k.file);
            assert!(
                text.contains("# kept above") && text.contains("# kept below"),
                "{text}"
            );
            assert!(text.contains(&format!("{key} = \"{written}\"")), "{text}");
        }
        let v = icon(&e, &k, &["--no-color", "--json"]).ok().json();
        assert_eq!(v["settings"]["color"], Value::Null);
        assert_eq!(v["settings"]["text"], "é🦀");
        icon(&e, &k, &["--no-text", "--no-image"]).ok();
        let text = read(&k.file);
        assert!(!text.contains("icon"), "{text}");
        assert!(
            text.contains("# kept above") && text.contains("# kept below"),
            "{text}"
        );
        assert!(logo.exists(), "--no-image deletes no file");
    }
}

#[test]
fn a_flag_and_its_no_form_do_not_go_together() {
    let e = Env::serving();
    let [bot, _] = both(&e);
    let before = read(&bot.file);
    for (args, k) in [
        (["--color", "red", "--no-color"], "color"),
        (["--text", "x", "--no-text"], "text"),
        (["--image", "x.png", "--no-image"], "image"),
    ] {
        let out = icon(&e, &bot, &args);
        let want = format!("--{k} and --no-{k} cannot be combined");
        assert!(out.fails().stderr.contains(&want), "{}", out.stderr);
    }
    let r = ask(
        &e,
        json!({"op": "icon_set", "space": "bot:po", "clear": ["shape"]}),
    );
    assert_eq!(r["error"], "no icon setting shape");
    assert_eq!(read(&bot.file), before);
}

/// Files for the problems in a folder, and `outside` beside it.
fn problem_files(e: &Env, dir: &Path) {
    std::fs::write(e.root().join("outside.png"), PNG).unwrap();
    std::fs::write(dir.join("notes.txt"), "hello").unwrap();
    std::fs::write(dir.join("locked.png"), PNG).unwrap();
    std::fs::set_permissions(
        dir.join("locked.png"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("folder")).unwrap();
    let mut big = PNG.to_vec();
    big.resize(1024 * 1024 * 3 / 2, 0);
    std::fs::write(dir.join("big.png"), big).unwrap();
    symlink(e.root().join("outside.png"), dir.join("leads-out.png")).unwrap();
    // A FIFO must not block, and is no file.
    let fifo = std::ffi::CString::new(dir.join("fifo").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
}

#[test]
fn every_problem_is_reported_and_breaks_nothing() {
    let e = Env::serving();
    let root = unsafe { libc::geteuid() } == 0;
    for k in both(&e) {
        problem_files(&e, &k.dir);
        let base = read(&k.file);
        let outside = |p: &str| format!("icon image {p} is outside the {} folder", k.what);
        let abs = e.root().join("outside.png").display().to_string();
        let mut cases = vec![
            (
                "image",
                "\"gone.png\"".to_string(),
                "icon image gone.png: not found".to_string(),
            ),
            ("image", format!("{abs:?}"), outside(&abs)),
            ("image", "\"~/x.png\"".into(), outside("~/x.png")),
            (
                "image",
                "\"../outside.png\"".into(),
                outside("../outside.png"),
            ),
            (
                "image",
                "\"leads-out.png\"".into(),
                outside("leads-out.png"),
            ),
            (
                "image",
                "\"folder\"".into(),
                "icon image folder is not a file".into(),
            ),
            (
                "image",
                "\"fifo\"".into(),
                "icon image fifo is not a file".into(),
            ),
            (
                "image",
                "\"big.png\"".into(),
                "icon image big.png is larger than 1 MiB (1.5 MiB)".into(),
            ),
            (
                "image",
                "\"notes.txt\"".into(),
                "icon image notes.txt is not PNG, JPEG, GIF, WebP or SVG".into(),
            ),
            ("image", "3".into(), "icon image 3 is not a path".into()),
            (
                "color",
                "\"mauve\"".into(),
                "icon color \"mauve\" is not a palette name or #rrggbb".into(),
            ),
            (
                "color",
                "\"#12345\"".into(),
                "icon color \"#12345\" is not a palette name or #rrggbb".into(),
            ),
            (
                "color",
                "3".into(),
                "icon color \"3\" is not a palette name or #rrggbb".into(),
            ),
            (
                "text",
                "\"abc\"".into(),
                "icon text \"abc\" must be one or two characters".into(),
            ),
            (
                "text",
                "\"\"".into(),
                "icon text \"\" must be one or two characters".into(),
            ),
            (
                "text",
                "\"a \"".into(),
                "icon text \"a \" must be one or two characters".into(),
            ),
        ];
        // Root reads any file.
        if !root {
            cases.push((
                "image",
                "\"locked.png\"".into(),
                "icon image locked.png: cannot be read: Permission denied (os error 13)".into(),
            ));
        }
        for (key, value, problem) in &cases {
            std::fs::write(&k.file, format!("{base}\n[icon]\n{key} = {value}\n")).unwrap();
            let got = icon_in_snapshot(&e, &k.dir);
            assert_eq!(got["problem"], *problem);
            assert_eq!(got["image"], Value::Null);
            assert!(icon(&e, &k, &[]).ok().stdout.contains(problem));
            if *key == "image" {
                let r = ask(&e, json!({"op": "icon_read", "space": k.space}));
                assert_eq!(r["error"], *problem);
            }
        }
        // Each part falls back on its own, and the problems come in order.
        std::fs::write(
            &k.file,
            format!("{base}\n[icon]\nimage = \"gone.png\"\ntext = \"PO\"\ncolor = \"mauve\"\n"),
        )
        .unwrap();
        let got = icon_in_snapshot(&e, &k.dir);
        assert_eq!(got["text"], "PO");
        assert_eq!(
            got["problem"],
            "icon color \"mauve\" is not a palette name or #rrggbb; icon image gone.png: not found"
        );
        // Not a table at all: the defaults, and nothing to set until it is mended.
        std::fs::write(&k.file, format!("icon = \"x\"\n{base}")).unwrap();
        assert_eq!(
            icon_in_snapshot(&e, &k.dir)["problem"],
            "icon is not a table"
        );
        let out = icon(&e, &k, &["--color", "red"]);
        assert!(
            out.fails().stderr.contains("icon is not a table"),
            "{}",
            out.stderr
        );
        assert_eq!(read(&k.file), format!("icon = \"x\"\n{base}"));
    }
}

#[test]
fn setting_what_cannot_be_used_is_refused_and_changes_nothing() {
    let e = Env::serving();
    let root = unsafe { libc::geteuid() } == 0;
    for k in both(&e) {
        problem_files(&e, &k.dir);
        let before = read(&k.file);
        let p = |s: &str| k.dir.join(s).display().to_string();
        let mut cases = vec![
            (
                "--color",
                "mauve".to_string(),
                "is not a palette name or #rrggbb",
            ),
            ("--text", "abc".into(), "must be one or two characters"),
            ("--image", p("gone.png"), "not found"),
            (
                "--image",
                "nowhere/gone.png".into(),
                "icon image nowhere/gone.png: not found",
            ),
            ("--image", p("leads-out.png"), "is outside the"),
            ("--image", p("folder"), "is not a file"),
            ("--image", e.root().display().to_string(), "is not a file"),
            ("--image", p("big.png"), "is larger than 1 MiB (1.5 MiB)"),
            (
                "--image",
                p("notes.txt"),
                "is not PNG, JPEG, GIF, WebP or SVG",
            ),
        ];
        if !root {
            cases.push(("--image", p("locked.png"), "cannot be read"));
        }
        for (flag, value, problem) in cases {
            // With a good value beside it: none is written.
            let good = if flag == "--color" {
                ["--text", "OK"]
            } else {
                ["--color", "red"]
            };
            let out = icon(&e, &k, &[flag, &value, good[0], good[1]]);
            assert!(
                out.fails().stderr.contains(problem),
                "{problem}: {}",
                out.stderr
            );
            assert_eq!(read(&k.file), before);
            assert!(!k.dir.join("icon.png").exists());
        }
    }
}

#[test]
fn a_symlink_inside_the_folder_is_an_image_recorded_as_given() {
    let e = Env::serving();
    let [bot, _] = both(&e);
    std::fs::create_dir(bot.dir.join("art")).unwrap();
    std::fs::write(bot.dir.join("art/real.png"), PNG).unwrap();
    symlink("art/real.png", bot.dir.join("link.png")).unwrap();
    let v = e
        .dk_in(
            &bot.dir,
            &["bot", "icon", "po", "--image", "link.png", "--json"],
        )
        .ok()
        .json();
    assert_eq!(v["settings"]["image"], "link.png");
    assert!(v["icon"]["image"].is_string());
}

#[test]
fn an_image_from_outside_is_copied_in() {
    let e = Env::serving();
    for k in both(&e) {
        let svg = e.root().join("logo.txt");
        std::fs::write(&svg, SVG).unwrap();
        // The type, not the name, gives the extension.
        let v = icon(&e, &k, &["--image", "logo.txt", "--json"]).ok().json();
        assert_eq!(v["settings"]["image"], "icon.svg");
        assert_eq!(read(&k.dir.join("icon.svg")), SVG);
        // The current image is replaced, and its token changes.
        let newer = SVG.replace("/>", " width=\"9\"/>");
        std::fs::write(&svg, &newer).unwrap();
        let v2 = icon(&e, &k, &["--image", "logo.txt", "--json"]).ok().json();
        assert_eq!(read(&k.dir.join("icon.svg")), newer);
        assert_ne!(v["icon"]["image"], v2["icon"]["image"]);
        // A file that is not the current image is not.
        std::fs::write(k.dir.join("icon.png"), "mine").unwrap();
        std::fs::write(e.root().join("p.png"), PNG).unwrap();
        let before = read(&k.file);
        let out = icon(&e, &k, &["--image", "p.png"]);
        let want = format!("{} already exists", k.dir.join("icon.png").display());
        assert!(out.fails().stderr.contains(&want), "{}", out.stderr);
        assert_eq!(read(&k.dir.join("icon.png")), "mine");
        assert_eq!(read(&k.file), before);
    }
}

#[test]
fn a_failed_write_leaves_every_file_as_it_was() {
    let e = Env::serving();
    let pid = e.serve.as_ref().unwrap().id();
    for k in both(&e) {
        std::fs::write(e.root().join("p.png"), PNG).unwrap();
        let before = read(&k.file);
        // A folder where the new text would be written first makes writing it fail.
        let block = k.file.with_extension(format!("tmp{pid}"));
        std::fs::create_dir(&block).unwrap();
        let out = icon(&e, &k, &["--image", "p.png"]);
        assert!(out.fails().stderr.contains("writing"), "{}", out.stderr);
        assert!(!k.dir.join("icon.png").exists(), "the copy is removed");
        assert_eq!(read(&k.file), before);

        // When it would have replaced the current image, that one is back.
        std::fs::remove_dir(&block).unwrap();
        icon(&e, &k, &["--image", "p.png"]).ok();
        let before = read(&k.file);
        std::fs::write(e.root().join("p.png"), [PNG, b"newer"].concat()).unwrap();
        std::fs::create_dir(&block).unwrap();
        icon(&e, &k, &["--image", "p.png"]).fails();
        assert_eq!(std::fs::read(k.dir.join("icon.png")).unwrap(), PNG);
        assert_eq!(read(&k.file), before);
        std::fs::remove_dir(&block).unwrap();
    }
}

#[test]
fn an_unknown_key_makes_a_project_unreadable_and_a_bot_nothing() {
    let e = Env::serving();
    let [bot, project] = both(&e);
    for k in [&bot, &project] {
        let text = format!(
            "{}\n[icon]\nshape = \"star\"\ntext = \"PO\"\n",
            read(&k.file)
        );
        std::fs::write(&k.file, text).unwrap();
    }
    let got = icon_in_snapshot(&e, &bot.dir);
    assert_eq!(
        (&got["text"], &got["problem"]),
        (&json!("PO"), &Value::Null)
    );
    // The project: unreadable, with its default icon, and icon_set says why.
    let ls = e.dk(&["project", "ls"]).ok().stdout.clone();
    assert!(ls.contains("unknown setting icon.shape"), "{ls}");
    let got = icon_in_snapshot(&e, &project.dir);
    assert_eq!((&got["text"], &got["problem"]), (&json!("A"), &Value::Null));
    assert_eq!(show(&e, &project)["settings"]["text"], Value::Null);
    let before = read(&project.file);
    let out = icon(&e, &project, &["--text", "X"]);
    assert!(
        out.fails().stderr.contains("unknown setting icon.shape"),
        "{}",
        out.stderr
    );
    assert_eq!(read(&project.file), before);
}

#[test]
fn unavailable_bots_and_projects_have_default_icons() {
    let e = Env::serving();
    let [bot, project] = both(&e);
    icon(&e, &bot, &["--text", "XX"]).ok();
    std::fs::write(&bot.file, "name = 3\n[icon]\ntext = \"XX\"\n").unwrap();
    std::fs::remove_dir_all(&project.dir).unwrap();
    let snap = snapshot(&e);
    assert_eq!(snap["bots"][0]["status"], "unavailable");
    assert_eq!(snap["bots"][0]["icon"]["text"], "P");
    assert_eq!(snap["projects"][0]["available"], false);
    assert_eq!(snap["projects"][0]["icon"]["text"], "A");
    // Two bots with one name.
    std::fs::write(&bot.file, "name = \"twin\"\n[icon]\ntext = \"XX\"\n").unwrap();
    let other = e.bot("zed");
    std::fs::write(other.join("bot.toml"), "name = \"twin\"\n").unwrap();
    let snap = snapshot(&e);
    assert_eq!(snap["bots"][0]["status"], "conflict");
    assert_eq!(snap["bots"][0]["icon"]["text"], "P");
    assert_eq!(snap["bots"][1]["icon"]["text"], "Z");
    // The requests fail as others on that space do.
    for op in ["icon_show", "icon_read", "icon_set"] {
        let r = ask(&e, json!({"op": op, "space": "bot:twin"}));
        assert!(r["error"].as_str().unwrap().contains("in conflict"), "{r}");
        let r = ask(&e, json!({"op": op, "space": "project:acme"}));
        assert!(r["error"].as_str().unwrap().contains("unavailable"), "{r}");
        let r = ask(&e, json!({"op": op, "space": "some-workspace"}));
        assert!(
            r["error"].as_str().unwrap().contains("bots and projects"),
            "{r}"
        );
    }
}

#[test]
fn icon_read_gives_the_bytes_and_the_token_follows_the_file() {
    use base64::Engine;
    let e = Env::serving();
    let [bot, _] = both(&e);
    let r = ask(&e, json!({"op": "icon_read", "space": "bot:po"}));
    assert_eq!(r["error"], "no icon image");
    std::fs::write(bot.dir.join("a.svg"), SVG).unwrap();
    icon(
        &e,
        &bot,
        &["--image", bot.dir.join("a.svg").to_str().unwrap()],
    )
    .ok();
    let r = ask(&e, json!({"op": "icon_read", "space": "bot:po"}))["data"].clone();
    assert_eq!(r["mime"], "image/svg+xml");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(r["data"].as_str().unwrap())
        .unwrap();
    assert_eq!(bytes, SVG.as_bytes());
    assert_eq!(r["v"], icon_in_snapshot(&e, &bot.dir)["image"]);
    std::fs::write(bot.dir.join("a.svg"), PNG).unwrap();
    let again = ask(&e, json!({"op": "icon_read", "space": "bot:po"}))["data"].clone();
    assert_eq!(again["mime"], "image/png");
    assert_ne!(again["v"], r["v"]);
    assert_eq!(again["v"], icon_in_snapshot(&e, &bot.dir)["image"]);
}

#[test]
fn a_new_bot_gets_the_icon_it_is_given_or_is_not_made() {
    let e = Env::serving();
    std::fs::write(e.root().join("p.png"), PNG).unwrap();
    let dir = e.root().join("bots/ada");
    let new = |args: &[&str]| {
        e.dk(&[
            &[
                "bot",
                "new",
                "ada",
                "--in",
                dir.parent().unwrap().to_str().unwrap(),
            ],
            args,
        ]
        .concat())
    };
    let out = new(&["--color", "red", "--image", "gone.png"]);
    assert!(
        out.fails()
            .stderr
            .contains("icon image gone.png: not found"),
        "{}",
        out.stderr
    );
    assert!(!dir.exists());
    new(&["--color", "red", "--text", "AD", "--image", "p.png"]).ok();
    let v = e.dk(&["bot", "icon", "ada", "--json"]).ok().json();
    assert_eq!(
        v["settings"],
        json!({"color": "red", "text": "AD", "image": "icon.png"})
    );
    assert_eq!(v["icon"]["problem"], Value::Null);
    assert_eq!(std::fs::read(dir.join("icon.png")).unwrap(), PNG);
}

#[test]
fn a_bot_sets_its_own_icon_and_a_snapshot_follows() {
    let e = Env::serving();
    let [bot, _] = both(&e);
    let id = Env::id(e.dk(&["bot", "start", "po"]).ok());
    let mut s = std::os::unix::net::UnixStream::connect(e.root().join("state/dk.sock")).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(15)))
        .unwrap();
    writeln!(s, "{}", json!({"op": "watch"})).unwrap();
    let mut lines = BufReader::new(s).lines();
    lines.next().unwrap().unwrap();
    let cmd = format!("sh {} bot icon po --color teal", dk_bin().display());
    e.dk(&["send", &id, &cmd]).ok();
    // Without asking again: the stream brings it.
    loop {
        let v: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        if v["snapshot"]["bots"][0]["icon"]["color"] == "#008478" {
            break;
        }
    }
    assert!(read(&bot.file).contains("color = \"teal\""));
}

#[test]
fn a_change_waits_for_the_lock_of_the_space() {
    use std::os::unix::io::AsRawFd;
    let e = Env::serving_with_short_timeouts();
    for k in both(&e) {
        std::fs::create_dir_all(k.dir.join(".docket")).unwrap();
        let f = std::fs::File::create(k.dir.join(".docket/lock")).unwrap();
        assert_eq!(unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) }, 0);
        let before = read(&k.file);
        icon(&e, &k, &["--color", "red"]).fails();
        assert_eq!(read(&k.file), before);
        drop(f);
        icon(&e, &k, &["--color", "red"]).ok();
    }
}
