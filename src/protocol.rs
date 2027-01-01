//! The requests `dk serve` takes on its socket, one JSON object per line: `{"op": …, "ctx": {…}, …fields}`.
//!
//! This is the one definition of every operation's fields. `dk`, `dk acp` and `dk serve` build and read requests
//! through these types; the GUI's page sends the same JSON, and a request with a field its operation does not have,
//! or without one it needs, is refused instead of read as a default.
//!
//! Replies are not typed here: they are `{"ok": true, "data": …}` or `{"ok": false, "error": …}`, with each
//! operation's `data` built in `server.rs`.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// Who asks and from where, sent with every request. Missing fields mean `/`, the owner and none.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Ctx {
    pub cwd: PathBuf,
    pub caller: String,
    pub session: Option<String>,
    pub dir: Option<PathBuf>,
    /// `DOCKET_FOR` of a terminal, setup, hook or handler: whom it asks for, empty for nobody.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#for: Option<String>,
    /// The session that asks, as its own machine describes it, when the request goes to another machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sender: Option<RemoteSender>,
    /// The machine the request came from over a link; set by the daemon that receives it, never read from the request
    /// (docs/specs/machines.md, "Who asks").
    #[serde(skip)]
    pub machine: Option<String>,
    /// The person that link belongs to.
    #[serde(skip)]
    pub person: Option<String>,
    /// Whom what is asked is for, as the daemon finds it (docs/specs/identities.md, "By and for").
    #[serde(skip)]
    pub whom: Option<String>,
}

impl Ctx {
    pub fn asker(&self) -> crate::people::Asker {
        crate::people::Asker::new(self.caller.clone(), self.whom.clone())
    }
}

/// A session on another machine that asks for something here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteSender {
    /// Its address on its own machine: a session ID, or `bot:<name>`.
    pub address: String,
    /// What the header of a message calls it.
    pub who: String,
}

impl Default for Ctx {
    fn default() -> Self {
        Ctx {
            cwd: PathBuf::from("/"),
            caller: String::new(),
            session: None,
            dir: None,
            r#for: None,
            sender: None,
            machine: None,
            person: None,
            whom: None,
        }
    }
}

/// The operations whose connection stays open after the request: `dk-web` sends them over `/api/stream`.
pub const STREAMING: &[&str] = &[
    "attach",
    "watch",
    "term_attach",
    "ws_new",
    "ws_add",
    "ws_setup",
    "project_new",
];

/// The streaming requests that end with one `result` line (docs/specs/projects.md, "The requests").
pub const RESULT_STREAMING: &[&str] = &["ws_new", "ws_add", "ws_setup", "project_new"];

/// A repository named for a workspace: a new branch, or an existing one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepoArg {
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

impl RepoArg {
    /// `<repo>` or `<repo>=<branch>`, split at the first `=`.
    pub fn parse(s: &str) -> RepoArg {
        match s.split_once('=') {
            Some((r, b)) => RepoArg {
                repo: r.into(),
                branch: Some(b.into()),
            },
            None => RepoArg {
                repo: s.into(),
                branch: None,
            },
        }
    }
}

pub fn is_streaming(op: &str) -> bool {
    STREAMING.contains(&op)
}

fn yes() -> bool {
    true
}

/// One request to `dk serve`, without its `ctx`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Ping,
    Stop,
    /// The daemon itself, for `dk serve status`.
    Status,
    /// Another machine's end of a link (docs/specs/machines.md): from here on the connection is the link's.
    /// `as` is the person it belongs to, the owner without one (docs/specs/identities.md).
    Link {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        r#as: Option<String>,
    },
    PersonLs,
    /// With `key`, a public key, also the line for `authorized_keys`.
    PersonAdd {
        name: String,
        #[serde(default)]
        key: Option<String>,
    },
    PersonRm {
        name: String,
    },
    /// The owner's name; with `name`, set it first.
    PersonOwner {
        #[serde(default)]
        name: Option<String>,
    },
    /// This machine and those it is linked to.
    MachineLs,
    MachineAdd {
        name: String,
        ssh: String,
        #[serde(default)]
        dk: Option<String>,
    },
    MachineRm {
        name: String,
    },
    /// This machine's name; with `name`, set it first.
    MachineName {
        #[serde(default)]
        name: Option<String>,
    },
    /// Make an existing folder a project (`dk project add`, `dk init`).
    ProjectAdd {
        path: String,
        #[serde(default)]
        no_repo: bool,
    },
    /// Streaming: `out` lines, then one `result`. `in` is the parent folder, instead of `projects_dir`.
    ProjectNew {
        name: String,
        #[serde(default)]
        sources: Vec<String>,
        #[serde(default)]
        r#in: Option<String>,
        #[serde(default)]
        harness: Option<String>,
    },
    RepoAdd {
        sources: Vec<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        project: Option<String>,
    },
    RepoClone {
        #[serde(default)]
        repos: Vec<String>,
        #[serde(default)]
        project: Option<String>,
    },
    /// Streaming: `out` lines, then one `result`.
    WsNew {
        #[serde(default)]
        slug: Option<String>,
        #[serde(default)]
        repos: Vec<RepoArg>,
        #[serde(default)]
        branch: Option<String>,
        #[serde(default)]
        pr: Option<String>,
        #[serde(default)]
        new_branch: Option<String>,
        #[serde(default)]
        base: Option<String>,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        r#ref: Option<String>,
        #[serde(default)]
        no_wait: bool,
    },
    /// Streaming: `out` lines, then one `result`.
    WsAdd {
        slug: String,
        repos: Vec<RepoArg>,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        no_wait: bool,
    },
    /// Streaming: `out` lines, then one `result`.
    WsSetup {
        slug: String,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        no_wait: bool,
    },
    WsShow {
        slug: String,
        #[serde(default)]
        project: Option<String>,
    },
    /// `for` keeps what is for that person.
    WsLs {
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        r#for: Option<String>,
    },
    /// `slug` or `path`.
    WsRm {
        #[serde(default)]
        slug: Option<String>,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        force: bool,
        /// Also when it is for another person.
        #[serde(default)]
        theirs: bool,
    },
    /// `in` is the parent folder, instead of `bots_dir`.
    BotNew {
        name: String,
        #[serde(default)]
        role: Option<String>,
        #[serde(default)]
        r#in: Option<String>,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        harness: Option<String>,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        image: Option<String>,
    },
    /// The icon of `bot:<name>` or `project:<name|path>` (docs/specs/icons.md).
    IconShow {
        space: String,
    },
    /// Its image: content type, bytes and token.
    IconRead {
        space: String,
    },
    /// `clear` names the settings to remove: `color`, `text`, `image`.
    IconSet {
        space: String,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        image: Option<String>,
        #[serde(default)]
        clear: Vec<String>,
    },
    BotAdd {
        path: String,
    },
    BotLs,
    BotRm {
        name: String,
        #[serde(default)]
        delete: bool,
        #[serde(default)]
        force: bool,
    },
    BotStart {
        name: String,
        #[serde(default)]
        prompt: Option<String>,
        /// Where the prompt's reply goes; needs `prompt`.
        #[serde(default)]
        reply_to: Option<String>,
        /// Tell the sender what becomes of the turn this starts (docs/specs/follow.md).
        #[serde(default)]
        follow: bool,
    },
    BotClear {
        name: String,
    },
    ProjectLs,
    ProjectShow {
        #[serde(default)]
        project: Option<String>,
    },
    /// `user` alone: the user configuration's harnesses and the built-in ones.
    HarnessLs {
        #[serde(default)]
        space: Option<String>,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        user: bool,
    },
    SessionNew {
        space: String,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        harness: Option<String>,
        #[serde(default)]
        fork: Option<String>,
        #[serde(default)]
        prompt: Option<String>,
        #[serde(default)]
        reply_to: Option<String>,
        /// Tell the sender what becomes of the turn this starts (docs/specs/follow.md).
        #[serde(default)]
        follow: bool,
    },
    SessionLs {
        #[serde(default)]
        space: Option<String>,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        all: bool,
        #[serde(default)]
        r#for: Option<String>,
    },
    /// A session with its space and the space's other sessions; `current` when it is the one in `ctx`.
    SessionShow {
        id: String,
    },
    SessionRead {
        id: String,
        #[serde(default)]
        all: bool,
    },
    /// A message to a session (an ID or handle) or to `bot:<name>` (docs/specs/messages.md), or an entry in
    /// `group:<name>` (docs/specs/groups.md).
    Send {
        to: String,
        text: String,
        #[serde(default)]
        reply_to: Option<String>,
        /// Tell the sender what becomes of the turn this starts (docs/specs/follow.md).
        #[serde(default)]
        follow: bool,
    },
    /// A group chat with these bots (docs/specs/groups.md).
    GroupNew {
        name: String,
        members: Vec<String>,
    },
    /// `all`: closed ones too.
    GroupLs {
        #[serde(default)]
        all: bool,
    },
    GroupShow {
        name: String,
    },
    /// Its entries after `since`.
    GroupRead {
        name: String,
        #[serde(default)]
        since: u64,
    },
    /// Whom a text would wake and tell if the caller posted it; posts nothing.
    GroupWakes {
        name: String,
        text: String,
    },
    GroupAdd {
        name: String,
        members: Vec<String>,
    },
    /// These bots are no longer members; their sessions for the group end.
    GroupDrop {
        name: String,
        members: Vec<String>,
    },
    GroupClose {
        name: String,
        /// Also when it is for another person.
        #[serde(default)]
        theirs: bool,
    },
    GroupReopen {
        name: String,
    },
    GroupRm {
        name: String,
        #[serde(default)]
        theirs: bool,
    },
    /// Wake the calling session once: `in` a duration, `at` a time, or `after` a command has ended
    /// (docs/specs/triggers.md, "Wake-ups"). Exactly one of the three.
    Wake {
        #[serde(default)]
        r#in: Option<String>,
        #[serde(default)]
        at: Option<String>,
        #[serde(default)]
        after: Option<String>,
        text: String,
    },
    /// The calling session's wake-ups; outside a session, every one.
    WakeLs,
    WakeRm {
        id: String,
    },
    SessionWait {
        id: String,
        #[serde(default)]
        timeout: Option<f64>,
    },
    /// `rid` names the request answered; without it, the session's open request.
    SessionAnswer {
        id: String,
        #[serde(default)]
        rid: Option<u64>,
        answer: String,
    },
    SessionStop {
        id: String,
        /// Also when it is for another person.
        #[serde(default)]
        theirs: bool,
    },
    SessionOpen {
        id: String,
    },
    SessionExport {
        id: String,
    },
    Notify {
        text: String,
        /// The person to tell, or `all`; whom the caller works for when left out.
        #[serde(default)]
        to: Option<String>,
    },
    PrLs {
        #[serde(default)]
        workspace: Option<String>,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        refresh: bool,
    },
    /// Until the checks of a workspace's PRs, or of the one with this URL, are done (docs/specs/prs.md, "Commands").
    PrWait {
        /// A workspace or a URL; the workspace of the current folder when left out.
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        project: Option<String>,
    },
    /// Spike (docs/spikes/terminal.md). The size defaults to 80x24 until a client attaches and resizes it.
    TermNew {
        space: String,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        cols: Option<u16>,
        #[serde(default)]
        rows: Option<u16>,
    },
    TermLs,
    TermKill {
        id: String,
    },
    AcpNew {
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        project: Option<String>,
    },
    AcpList {
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        project: Option<String>,
    },
    AcpCheck {
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        project: Option<String>,
    },
    /// Streaming: a client attached to a session; then [`AttachMsg`]s from the client.
    /// `check_space` refuses a session outside the space `target` names.
    Attach {
        id: String,
        #[serde(default = "yes")]
        replay: bool,
        #[serde(default)]
        check_space: bool,
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        project: Option<String>,
    },
    /// Streaming: snapshots and events (docs/specs/gui.md).
    /// With `machines`, those of the linked machines too, each line naming its machine (docs/specs/machines.md).
    Watch {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        machines: bool,
    },
    /// Streaming, spike (docs/spikes/terminal.md): a client attached to a terminal; then [`TermMsg`]s.
    TermAttach {
        id: String,
    },
}

impl Request {
    /// The request as one line's JSON object, with `ctx`.
    pub fn to_line(&self, ctx: &Ctx) -> Value {
        let mut v = serde_json::to_value(self).expect("a request serializes");
        v["ctx"] = serde_json::to_value(ctx).expect("ctx serializes");
        v
    }

    /// The names, IDs and addresses in a request that can say which machine they are on, as `<name>@<machine>`.
    pub fn names_mut(&mut self) -> Vec<&mut String> {
        use Request::*;
        match self {
            Ping
            | Stop
            | Status
            | Link { .. }
            | MachineLs
            | PersonLs
            | BotLs
            | ProjectLs
            | WakeLs
            | TermLs => vec![],
            GroupLs { .. } => vec![],
            // A session wakes itself.
            Wake { .. } => vec![],
            MachineAdd { .. } | MachineRm { .. } | MachineName { .. } | Watch { .. } => vec![],
            PersonAdd { .. } | PersonRm { .. } | PersonOwner { .. } => vec![],
            // New things: `--on` says where. A path or URL is not a name.
            ProjectAdd { .. } | ProjectNew { .. } | BotAdd { .. } | Notify { .. } => vec![],
            BotNew { name, project, .. } => [Some(name), project.as_mut()]
                .into_iter()
                .flatten()
                .collect(),
            RepoAdd { project, .. }
            | RepoClone { project, .. }
            | WsLs { project, .. }
            | ProjectShow { project } => project.iter_mut().collect(),
            WsNew { slug, project, .. } | WsRm { slug, project, .. } => {
                [slug.as_mut(), project.as_mut()]
                    .into_iter()
                    .flatten()
                    .collect()
            }
            WsAdd { slug, project, .. }
            | WsSetup { slug, project, .. }
            | WsShow { slug, project } => [Some(slug), project.as_mut()]
                .into_iter()
                .flatten()
                .collect(),
            IconShow { space } | IconRead { space } | IconSet { space, .. } => vec![space],
            BotRm { name, .. }
            | BotStart { name, .. }
            | BotClear { name }
            | GroupShow { name }
            | GroupRead { name, .. }
            | GroupWakes { name, .. }
            | GroupClose { name, .. }
            | GroupReopen { name }
            | GroupRm { name, .. } => vec![name],
            // Members are bots on the group's machine.
            GroupNew { name, members }
            | GroupAdd { name, members }
            | GroupDrop { name, members } => {
                std::iter::once(name).chain(members.iter_mut()).collect()
            }
            HarnessLs { space, project, .. } | SessionLs { space, project, .. } => {
                [space.as_mut(), project.as_mut()]
                    .into_iter()
                    .flatten()
                    .collect()
            }
            SessionNew {
                space,
                project,
                fork,
                ..
            } => [Some(space), project.as_mut(), fork.as_mut()]
                .into_iter()
                .flatten()
                .collect(),
            SessionShow { id }
            | SessionRead { id, .. }
            | SessionWait { id, .. }
            | SessionAnswer { id, .. }
            | SessionStop { id, .. }
            | SessionOpen { id }
            | SessionExport { id }
            | WakeRm { id }
            | TermKill { id }
            | TermAttach { id } => vec![id],
            // Where the reply goes is for the receiver, and says nothing about where the message goes.
            Send { to, .. } => vec![to],
            PrLs {
                workspace, project, ..
            } => [workspace.as_mut(), project.as_mut()]
                .into_iter()
                .flatten()
                .collect(),
            // An `@` in a URL is no machine's.
            PrWait { target, project } => [
                target.as_mut().filter(|t| !t.contains("://")),
                project.as_mut(),
            ]
            .into_iter()
            .flatten()
            .collect(),
            TermNew { space, project, .. } => [Some(space), project.as_mut()]
                .into_iter()
                .flatten()
                .collect(),
            AcpNew { target, project }
            | AcpList { target, project }
            | AcpCheck { target, project } => [target.as_mut(), project.as_mut()]
                .into_iter()
                .flatten()
                .collect(),
            Attach {
                id,
                target,
                project,
                ..
            } => [Some(id), target.as_mut(), project.as_mut()]
                .into_iter()
                .flatten()
                .collect(),
        }
    }

    /// The paths in a request that are taken from the caller's folder when they are relative.
    pub fn paths(&self) -> Vec<&str> {
        use Request::*;
        match self {
            ProjectAdd { path, .. } | BotAdd { path } => vec![path],
            ProjectNew { sources, r#in, .. } => {
                sources.iter().chain(r#in).map(String::as_str).collect()
            }
            RepoAdd { sources, .. } => sources.iter().map(String::as_str).collect(),
            WsRm { path, .. } => path.iter().map(String::as_str).collect(),
            BotNew { r#in, image, .. } => r#in.iter().chain(image).map(String::as_str).collect(),
            IconSet { image, .. } => image.iter().map(String::as_str).collect(),
            _ => vec![],
        }
    }

    /// Read a request line's JSON object: its `ctx` (defaults when missing) and the request.
    pub fn parse(mut v: Value) -> Result<(Ctx, Request)> {
        let obj = v
            .as_object_mut()
            .ok_or_else(|| anyhow!("a request is a JSON object"))?;
        let ctx = match obj.remove("ctx") {
            Some(c) if !c.is_null() => {
                serde_json::from_value(c).map_err(|e| anyhow!("bad ctx: {e}"))?
            }
            _ => Ctx::default(),
        };
        let op = match obj.get("op") {
            Some(Value::String(op)) => op.clone(),
            _ => return Err(anyhow!("a request needs op")),
        };
        let req = serde_json::from_value(v).map_err(|e| {
            if e.to_string().starts_with("unknown variant") {
                anyhow!("unknown request {op}")
            } else {
                anyhow!("bad request {op}: {e}")
            }
        })?;
        Ok((ctx, req))
    }
}

/// What a client attached to a session (`attach`) sends after the request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum AttachMsg {
    /// A prompt; `pid` comes back in its `end` line.
    Prompt {
        pid: Value,
        blocks: Value,
    },
    /// An answer to the request `rid` (or the open one), as the raw ACP result.
    Answer {
        #[serde(default)]
        rid: Option<u64>,
        result: Value,
        #[serde(default)]
        by: Option<String>,
    },
    Cancel,
}

/// What a client attached to a terminal (`term_attach`) sends after the request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TermMsg {
    Input { data: String },
    Resize { cols: u16, rows: u16 },
}

impl AttachMsg {
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("a message serializes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(v: Value) -> Result<Request> {
        Request::parse(v).map(|(_, r)| r)
    }

    #[test]
    fn a_request_reads_its_fields_and_ctx() {
        let (ctx, r) = Request::parse(json!({"op": "ws_new", "slug": "s",
            "repos": [{"repo": "a"}, {"repo": "b", "branch": "feat/x"}], "ref": "main",
            "project": null, "no_wait": true, "ctx": {"cwd": "/x", "caller": "bot:b"}}))
        .unwrap();
        assert_eq!(ctx.caller, "bot:b");
        assert_eq!(ctx.cwd, PathBuf::from("/x"));
        assert_eq!(
            r,
            Request::WsNew {
                slug: Some("s".into()),
                repos: vec![
                    RepoArg {
                        repo: "a".into(),
                        branch: None
                    },
                    RepoArg {
                        repo: "b".into(),
                        branch: Some("feat/x".into())
                    }
                ],
                branch: None,
                pr: None,
                new_branch: None,
                base: None,
                project: None,
                title: None,
                r#ref: Some("main".into()),
                no_wait: true,
            }
        );
    }

    #[test]
    fn the_new_request_shapes_parse_and_the_old_repos_shape_is_refused() {
        let e = parse(json!({"op": "ws_new", "slug": "s", "repos": ["a"]})).unwrap_err();
        assert!(e.to_string().starts_with("bad request ws_new"), "{e}");
        let e =
            parse(json!({"op": "ws_new", "repos": [{"repo": "a", "brunch": "x"}]})).unwrap_err();
        assert!(e.to_string().contains("brunch"), "{e}");
        assert!(matches!(
            parse(json!({"op": "ws_add", "slug": "s", "repos": [{"repo": "a", "branch": "b"}], "no_wait": true})).unwrap(),
            Request::WsAdd { no_wait: true, .. }
        ));
        assert!(matches!(
            parse(json!({"op": "ws_setup", "slug": "s", "project": "p"})).unwrap(),
            Request::WsSetup { .. }
        ));
        assert!(matches!(
            parse(json!({"op": "ws_rm", "path": "/w", "force": true})).unwrap(),
            Request::WsRm { slug: None, .. }
        ));
        assert!(matches!(
            parse(json!({"op": "repo_add", "sources": ["a", "b"], "name": null})).unwrap(),
            Request::RepoAdd { .. }
        ));
        assert!(matches!(
            parse(json!({"op": "repo_clone", "repos": ["a"]})).unwrap(),
            Request::RepoClone { .. }
        ));
        assert_eq!(
            parse(json!({"op": "project_add", "path": ".", "no_repo": true})).unwrap(),
            Request::ProjectAdd {
                path: ".".into(),
                no_repo: true
            }
        );
        assert!(parse(json!({"op": "bot_new", "name": "po", "in": "/x", "role": "r"})).is_ok());
        assert!(parse(json!({"op": "bot_new", "name": "po", "path": "/x"})).is_err());
        assert!(matches!(
            parse(json!({"op": "ws_show", "slug": "s"})).unwrap(),
            Request::WsShow { .. }
        ));
        assert!(parse(json!({"op": "ws_setup", "slug": "s", "wait": false})).is_err());
        assert_eq!(
            RepoArg::parse("a=b=c"),
            RepoArg {
                repo: "a".into(),
                branch: Some("b=c".into())
            }
        );
    }

    #[test]
    fn an_unknown_field_is_refused() {
        let e = parse(json!({"op": "ws_rm", "slug": "s", "forse": true})).unwrap_err();
        assert!(e.to_string().contains("bad request ws_rm"), "{e}");
        assert!(e.to_string().contains("forse"), "{e}");
    }

    #[test]
    fn a_missing_field_is_refused() {
        let e = parse(json!({"op": "send", "to": "x"})).unwrap_err();
        assert!(e.to_string().contains("missing field `text`"), "{e}");
    }

    #[test]
    fn an_unknown_op_is_named() {
        let e = parse(json!({"op": "frobnicate"})).unwrap_err();
        assert_eq!(e.to_string(), "unknown request frobnicate");
    }

    #[test]
    fn a_request_round_trips_with_ctx() {
        let r = Request::Attach {
            id: "x".into(),
            replay: false,
            check_space: true,
            target: None,
            project: Some("p".into()),
        };
        let (_, back) = Request::parse(r.to_line(&Ctx::default())).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn attach_replays_by_default() {
        assert!(matches!(
            parse(json!({"op": "attach", "id": "x"})).unwrap(),
            Request::Attach { replay: true, .. }
        ));
    }

    #[test]
    fn the_streaming_list_names_the_streaming_requests() {
        for op in STREAMING {
            let r = parse(json!({"op": op, "id": "x"}))
                .or_else(|_| parse(json!({"op": op})))
                .or_else(|_| parse(json!({"op": op, "slug": "s", "repos": []})))
                .or_else(|_| parse(json!({"op": op, "slug": "s"})))
                .or_else(|_| parse(json!({"op": op, "name": "n"})))
                .unwrap();
            assert!(matches!(
                r,
                Request::Attach { .. }
                    | Request::Watch { .. }
                    | Request::TermAttach { .. }
                    | Request::WsNew { .. }
                    | Request::WsAdd { .. }
                    | Request::ProjectNew { .. }
                    | Request::WsSetup { .. }
            ));
        }
        for op in RESULT_STREAMING {
            assert!(is_streaming(op));
        }
    }

    #[test]
    fn stream_messages_are_typed() {
        let m: AttachMsg = serde_json::from_value(json!({"op": "cancel"})).unwrap();
        assert_eq!(m, AttachMsg::Cancel);
        let t: TermMsg =
            serde_json::from_value(json!({"type": "resize", "cols": 80, "rows": 24})).unwrap();
        assert_eq!(t, TermMsg::Resize { cols: 80, rows: 24 });
        assert!(serde_json::from_value::<TermMsg>(json!({"type": "input", "text": "x"})).is_err());
    }
}
