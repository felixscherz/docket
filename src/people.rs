//! The people of a docket (docs/specs/identities.md): its owner, and those in `[people]`.
//!
//! A person is the identity `user:<name>`, as a bot is `bot:<name>`. What is done for a person has the name alone.

use crate::config::{self, UserConfig};
use anyhow::{bail, Result};
use serde_json::{json, Value};

/// Who did something, and whom it is for: a person's name, or nobody, which means everyone.
#[derive(Clone, Debug, PartialEq)]
pub struct Asker {
    pub by: String,
    pub whom: Option<String>,
}

impl Asker {
    pub fn new(by: impl Into<String>, whom: Option<String>) -> Asker {
        Asker {
            by: by.into(),
            whom,
        }
    }
}

/// A person's name follows the rule for bots' names.
pub fn check_name(name: &str) -> Result<()> {
    crate::names::check_name("person's name", name)?;
    if matches!(name, "all" | "nobody") {
        bail!("a person cannot be called {name}");
    }
    Ok(())
}

/// The name of the account `dk serve` runs in.
fn account() -> Option<String> {
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: getpwuid_r fills `pwd`, whose strings are in `buf`, and `found` is null when there is no entry.
    unsafe {
        let mut pwd: libc::passwd = std::mem::zeroed();
        let mut found = std::ptr::null_mut();
        let rc = libc::getpwuid_r(
            libc::getuid(),
            &mut pwd,
            buf.as_mut_ptr(),
            buf.len(),
            &mut found,
        );
        if rc != 0 || found.is_null() {
            return None;
        }
        Some(
            std::ffi::CStr::from_ptr(pwd.pw_name)
                .to_string_lossy()
                .to_string(),
        )
    }
}

fn owner_in(cfg: &UserConfig) -> String {
    if let Some(n) = cfg.machine.owner.as_ref().filter(|n| check_name(n).is_ok()) {
        return n.clone();
    }
    let name = crate::names::slug(&account().unwrap_or_default());
    if check_name(&name).is_ok() {
        name
    } else {
        "owner".into()
    }
}

/// Whose docket this is: `[machine] owner`, else made from the account's name.
pub fn owner() -> String {
    owner_in(&config::load_user().unwrap_or_default())
}

/// Everybody's name, the owner's first.
fn names(cfg: &UserConfig) -> Vec<String> {
    let owner = owner_in(cfg);
    let others = cfg
        .people
        .keys()
        .filter(|n| **n != owner && check_name(n).is_ok())
        .cloned();
    std::iter::once(owner.clone())
        .chain(others.collect::<Vec<_>>())
        .collect()
}

pub fn known(name: &str) -> bool {
    names(&config::load_user().unwrap_or_default()).contains(&name.to_string())
}

/// Whether there are people besides the owner.
pub fn shared_in(cfg: &UserConfig) -> bool {
    names(cfg).len() > 1
}

pub fn shared() -> bool {
    shared_in(&config::load_user().unwrap_or_default())
}

/// The owner and everybody's names, as links depend on them.
pub fn state(cfg: &UserConfig) -> (String, Vec<String>) {
    (owner_in(cfg), names(cfg))
}

/// Everybody's names.
pub fn everybody() -> Vec<String> {
    names(&config::load_user().unwrap_or_default())
}

/// Everybody, with the name the page shows.
pub fn list(cfg: &UserConfig) -> Vec<Value> {
    names(cfg)
        .into_iter()
        .map(|n| {
            let shown = cfg.people.get(&n).and_then(|p| p.name.clone());
            json!({"name": n, "shown": shown.unwrap_or_else(|| n.clone())})
        })
        .collect()
}

/// `person_ls`: everybody, with the machines each is linked from.
pub fn ls() -> Result<Value> {
    let cfg = config::load_user()?;
    let owner = owner_in(&cfg);
    let mut out = list(&cfg);
    for p in &mut out {
        let name = p["name"].as_str().unwrap_or("").to_string();
        p["owner"] = json!(name == owner);
        p["machines"] = json!(crate::machines::of_person(&name));
    }
    Ok(json!(out))
}

/// The line for `~/.ssh/authorized_keys` that makes a key a person's.
fn key_line(name: &str, dk: &str, key: &str) -> Result<String> {
    let lines: Vec<&str> = key
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let [line] = lines[..] else {
        bail!("that is not one public key; use the .pub file");
    };
    let mut words = line.split_whitespace();
    let (kind, body) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let kinds = ["ssh-", "ecdsa-", "sk-ssh-", "sk-ecdsa-"];
    let base64 = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=');
    if !kinds.iter().any(|k| kind.starts_with(k))
        || body.len() < 32
        || !body.chars().all(base64)
        || line.chars().any(char::is_control)
    {
        bail!("that is not a public key; use the .pub file");
    }
    // Quoted for the shell sshd runs it with, then for authorized_keys.
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+".contains(c);
    let dk = if dk.chars().all(plain) {
        dk.to_string()
    } else {
        format!("'{}'", dk.replace('\'', r"'\''"))
    };
    let command = format!("{dk} __link --as {name}")
        .replace('\\', r"\\")
        .replace('"', "\\\"");
    Ok(format!("command=\"{command}\",restrict {line}"))
}

/// `person_add`. With a key also for somebody who is there: a person can have several machines.
pub fn add(name: &str, key: Option<&str>) -> Result<Value> {
    check_name(name)?;
    let dk = crate::host::bin_dir().join("dk");
    let line = key
        .map(|k| key_line(name, &dk.display().to_string(), k))
        .transpose()?;
    let mut said = Vec::new();
    if known(name) {
        if line.is_none() {
            bail!("there is a person {name} already");
        }
    } else {
        config::set_person(name, true)?;
        crate::machines::kick().notify_one();
        said.push(format!("added {name}"));
    }
    if let Some(l) = line {
        said.push(format!(
            "to let that key in as {name}, add this line to ~/.ssh/authorized_keys here:\n{l}"
        ));
    }
    crate::events::changed();
    Ok(json!(said.join("\n")))
}

pub fn rm(name: &str) -> Result<Value> {
    if name == owner() {
        bail!("{name} is the owner of this docket");
    }
    if !known(name) {
        bail!("no person {name} on {}", crate::machines::my_name());
    }
    config::set_person(name, false)?;
    crate::machines::kick().notify_one();
    crate::events::changed();
    Ok(json!(format!(
        "removed {name}; their work stays, and their keys are still in ~/.ssh/authorized_keys"
    )))
}

/// `person_owner`: the owner's name; with `new`, set it first.
pub fn set_owner(new: Option<&str>) -> Result<Value> {
    if let Some(n) = new {
        check_name(n)?;
        config::set_owner(&owner(), n)?;
        crate::machines::kick().notify_one();
        crate::events::changed();
    }
    Ok(json!(owner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";

    #[test]
    fn a_key_becomes_a_persons_and_nothing_else_does() {
        assert_eq!(
            key_line("anna", "/x/dk", &format!("{KEY} anna@laptop\n")).unwrap(),
            format!("command=\"/x/dk __link --as anna\",restrict {KEY} anna@laptop")
        );
        assert_eq!(
            key_line("anna", "/my \"x\"/dk", KEY).unwrap(),
            format!("command=\"'/my \\\"x\\\"/dk' __link --as anna\",restrict {KEY}")
        );
        for bad in [
            "",
            "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----",
            "ssh-ed25519",
            "command=\"sh\" ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6",
            &format!("{KEY}\n{KEY}"),
        ] {
            assert!(key_line("anna", "/x/dk", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn people_are_the_owner_and_the_list() {
        let cfg: UserConfig = toml::from_str(
            "[machine]\nowner = \"felix\"\n[people.felix]\nname = \"Felix\"\n[people.anna]\n[people.all]\n",
        )
        .unwrap();
        assert_eq!(names(&cfg), ["felix", "anna"]);
        assert!(shared_in(&cfg));
        assert_eq!(list(&cfg)[0], json!({"name": "felix", "shown": "Felix"}));
        let alone: UserConfig =
            toml::from_str("[machine]\nowner = \"felix\"\n[people.felix]\n").unwrap();
        assert!(!shared_in(&alone));
        assert!(check_name(&owner_in(&UserConfig::default())).is_ok());
    }
}
