//! "Open in Session": start a T3 Code thread about one email and open T3 on it.
//!
//! The desktop twin of `remote/server.py::start_t3_thread`, which the phone's
//! Open in Session uses. Threads start on the Mac that takes handoffs (the
//! Herdr host setting, so the mini when this runs on the laptop), which keeps
//! every mail session in one T3, whichever device started it.
//!
//! T3's desktop app maps `t3code://threads/<environment>/<thread>` to that
//! thread, so the link opens the session itself rather than T3's home screen.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use tauri::{AppHandle, State};

use super::claude_handoff::{herdr_host, shell_quote};
use crate::db;
use crate::db::claude_repos::ResolvedRepo;
use crate::db::messages::MessageRow;
use crate::error::AppError;
use crate::{AppState, LockExt};

#[derive(Debug, Clone, serde::Serialize)]
pub struct T3Handoff {
    pub thread_id: String,
    /// The `t3code://` link that was opened.
    pub url: String,
    /// The T3 project path the thread started in.
    pub project: String,
    /// True when it started in the repo CXMail maps this email to.
    pub mapped: bool,
    /// The SSH target it ran on, or `None` for this Mac.
    pub host: Option<String>,
}

/// Resolves the `t3` that matches the running T3 server, then starts a thread
/// and prints the environment id. Same lookup as `server.py::t3_cli`: the boot
/// service can run a different version from `~/.t3/bin/t3`, and a mismatched
/// CLI refuses with `ServerOwnsDatabaseError`. `$1` title, `$2` project
/// (`~/…` is expanded on the host, empty means the home folder), prompt on stdin.
const START_SCRIPT: &str = r#"home=${T3CODE_HOME:-$HOME/.t3}
v=$(sed -n 's/.*"activeVersion"[[:space:]]*:[[:space:]]*"\([0-9A-Za-z.+-]*\)".*/\1/p' "$home/runtime/service-state.json" 2>/dev/null | head -n 1)
bin="$home/runtime/versions/$v/t3"
[ -n "$v" ] && [ -x "$bin" ] || bin="$home/bin/t3"
[ -x "$bin" ] || bin=/opt/homebrew/bin/t3
[ -x "$bin" ] || bin=t3
case "$2" in
  "") project=$HOME ;;
  "~/"*) project="$HOME/${2#\~/}" ;;
  *) project=$2 ;;
esac
"$bin" thread start --json --title "$1" "$project" - || exit $?
printf 'CXMAIL_T3_ENV=%s\nCXMAIL_T3_PROJECT=%s\n' "$(cat "$home/userdata/environment-id" 2>/dev/null)" "$project"
"#;

const NO_PROJECT: &str = "No T3 Code project matches '";

/// Reached through `claude_handoff::open_email_in_session` when the harness is T3.
pub(crate) async fn open_email_in_t3(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: String,
    folder_name: String,
    uid: u32,
) -> Result<T3Handoff, AppError> {
    let host = herdr_host(&app)?;
    let (row, account, mapped) = {
        let conn = state.db.safe_lock();
        let row = db::messages::get_by_uid(&conn, &account_id, &folder_name, uid)?
            .ok_or_else(|| AppError::NotFound(format!("Message uid {uid} not found in {folder_name}")))?;
        let account = db::accounts::get_by_id(&conn, &account_id)?
            .ok_or_else(|| AppError::NotFound("Account not found".into()))?;
        let repo = db::claude_repos::resolve_for_message(&conn, &account_id, &folder_name, uid)?;
        (row, account, repo)
    };
    // Locally a stale mapping is skipped; a host's disk isn't visible from
    // here, so there T3 itself says whether the project exists.
    let mapped = mapped.filter(|r| host.is_some() || Path::new(&r.repo_path).is_dir());
    let title: String = format!("Mail: {}", row.subject.as_deref().unwrap_or("(no subject)"))
        .chars()
        .take(80)
        .collect();
    let home = dirs::home_dir();
    let mapped_arg = mapped.as_ref().map(|r| portable_path(&r.repo_path, home.as_deref()));

    let mut attempts: Vec<(Option<&ResolvedRepo>, String)> = Vec::new();
    if let (Some(r), Some(arg)) = (mapped.as_ref(), mapped_arg) {
        attempts.push((Some(r), arg));
    }
    attempts.push((None, String::new()));

    for (repo, project_arg) in attempts {
        let mut prompt = t3_prompt(&account_id, &folder_name, uid, &row, repo);
        if let Some(h) = &host {
            prompt.push_str(&format!(
                "\nThis session runs on {h}, not the Mac that opened it. CXMail numbers accounts \
per Mac, so if account_id {account_id} isn't found here, call list_accounts, find {}, and use \
that account's id with the same folder and uid.\n",
                account.email
            ));
        }
        let host_for_run = host.clone();
        let title_for_run = title.clone();
        let output = tauri::async_runtime::spawn_blocking(move || {
            run_start(host_for_run.as_deref(), &title_for_run, &project_arg, &prompt)
        })
        .await
        .map_err(|e| AppError::General(format!("T3 handoff task failed: {e}")))??;

        if output.status_ok {
            let started = parse_start_output(&output.stdout).ok_or_else(|| {
                log::warn!("t3_handoff: no thread id in T3's reply");
                AppError::General("T3 Code didn't return a session confirmation. Check T3 before trying again.".into())
            })?;
            let url = thread_link(&started.environment_id, &started.thread_id).ok_or_else(|| {
                AppError::General(
                    "The session started in T3, but CXMail couldn't build a link to it. Find it in T3 under its Mail: title."
                        .into(),
                )
            })?;
            open_link(&url)?;
            log::info!("t3_handoff: started thread {} in {}", started.thread_id, started.project);
            return Ok(T3Handoff {
                thread_id: started.thread_id,
                url,
                project: started.project,
                mapped: repo.is_some(),
                host,
            });
        }
        let diagnostic = format!("{}{}", output.stderr, output.stdout);
        if diagnostic.contains(NO_PROJECT) {
            continue;
        }
        return Err(AppError::General(failure_message(&diagnostic, output.code, host.as_deref())));
    }
    Err(AppError::General(
        "T3 Code couldn't find the mail project. Add your home folder as a project in T3 Code and try again.".into(),
    ))
}

struct RunOutput {
    status_ok: bool,
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn start_command(host: Option<&str>, title: &str, project: &str) -> Command {
    match host {
        // ssh joins its arguments into one remote command line, so each is quoted.
        Some(h) => {
            let mut c = Command::new("/usr/bin/ssh");
            c.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", h])
                .arg(format!(
                    "/bin/sh -c {} sh {} {}",
                    shell_quote(START_SCRIPT),
                    shell_quote(title),
                    shell_quote(project)
                ));
            c
        }
        None => {
            let mut c = Command::new("/bin/sh");
            c.arg("-c").arg(START_SCRIPT).arg("sh").arg(title).arg(project);
            c
        }
    }
}

fn run_start(host: Option<&str>, title: &str, project: &str, prompt: &str) -> Result<RunOutput, AppError> {
    let mut child = start_command(host, title, project)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::General(format!("Couldn't start the T3 handoff: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        // A write error surfaces as the child's own failure below.
        let _ = stdin.write_all(prompt.as_bytes());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let out = rx
        .recv_timeout(Duration::from_secs(75))
        .map_err(|_| AppError::General("T3 Code took too long to respond. Check T3 before trying again.".into()))?
        .map_err(|e| AppError::General(format!("The T3 handoff failed: {e}")))?;
    Ok(RunOutput {
        status_ok: out.status.success(),
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

fn failure_message(diagnostic: &str, code: Option<i32>, host: Option<&str>) -> String {
    log::warn!("t3_handoff: T3 failed (exit {code:?})");
    let place = host.map(|h| format!("on {h}")).unwrap_or_else(|| "on this Mac".into());
    if diagnostic.contains("ServerOwnsDatabaseError") {
        format!("T3 Code {place} is running a different version. Open T3 Code there and check for an update.")
    } else if host.is_some() && code == Some(255) {
        format!("Couldn't reach {} over SSH. Check that it's awake and on the tailnet.", host.unwrap_or_default())
    } else if code == Some(127) {
        format!("T3 Code isn't installed {place}.")
    } else {
        format!("T3 Code {place} reported an error opening the session. Check T3 before trying again.")
    }
}

#[derive(Debug, PartialEq)]
struct Started {
    thread_id: String,
    environment_id: String,
    project: String,
}

fn parse_start_output(stdout: &str) -> Option<Started> {
    let mut thread_id = None;
    let mut environment_id = None;
    let mut project = None;
    for line in stdout.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("CXMAIL_T3_ENV=") {
            environment_id = Some(v.to_string());
        } else if let Some(v) = line.strip_prefix("CXMAIL_T3_PROJECT=") {
            project = Some(v.to_string());
        } else if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
            if let Some(id) = value.get("threadId").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                thread_id = Some(id.to_string());
                if let Some(env) = value.get("environmentId").and_then(|v| v.as_str()) {
                    environment_id.get_or_insert_with(|| env.to_string());
                }
            }
        }
    }
    Some(Started {
        thread_id: thread_id?,
        environment_id: environment_id.unwrap_or_default(),
        project: project.unwrap_or_default(),
    })
}

/// Only ids that can't change the link's shape: no `/`, `?`, `#` or `%`.
fn link_safe(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '.' | '_' | '-'))
}

fn thread_link(environment_id: &str, thread_id: &str) -> Option<String> {
    (link_safe(environment_id) && link_safe(thread_id))
        .then(|| format!("t3code://threads/{environment_id}/{thread_id}"))
}

fn open_link(url: &str) -> Result<(), AppError> {
    let status = Command::new("/usr/bin/open")
        .arg(url)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| AppError::General(format!("Couldn't open T3 Code: {e}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(AppError::General(
            "The session started, but T3 Code didn't open. Is the T3 Code app installed on this Mac?".into(),
        ))
    }
}

/// A repo under this Mac's home folder, as `~/…`, so it resolves on a host
/// whose home folder has a different name (the laptop and the mini do).
fn portable_path(path: &str, home: Option<&Path>) -> String {
    if let Some(rest) = home.and_then(|h| Path::new(path).strip_prefix(h).ok()) {
        if !rest.as_os_str().is_empty() {
            return format!("~/{}", rest.to_string_lossy());
        }
    }
    path.to_string()
}

/// The phone's prompt (`server.py::claude_prompt`), opened from the Mac.
fn t3_prompt(account_id: &str, folder: &str, uid: u32, row: &MessageRow, repo: Option<&ResolvedRepo>) -> String {
    let mut lines = vec![
        "I'm in a CXMail-spawned Claude session scoped to one specific email, opened from CXMail on \
my Mac. Help me think through it: summarize, draft replies, whatever I ask."
            .to_string(),
        String::new(),
    ];
    match repo {
        Some(r) => lines.push(format!(
            "You are in {} -- the repo CXMail maps this email to ({} {}). Its CLAUDE.md and code apply.",
            r.repo_path,
            r.scope.as_str(),
            r.source
        )),
        None => lines.push(
            "CXMail has no repo mapped for this correspondent, so this started in the home folder. \
If it belongs to a project, ask me which."
                .into(),
        ),
    }
    lines.extend([
        String::new(),
        "Email reference:".into(),
        format!("  account_id: {account_id}"),
        format!("  folder:     {folder}"),
        format!("  uid:        {uid}"),
        format!("  subject:    {}", row.subject.as_deref().unwrap_or("")),
        format!(
            "  from:       {} <{}>",
            row.from_name.as_deref().unwrap_or(""),
            row.from_email.as_deref().unwrap_or("")
        ),
        String::new(),
        "Use the `cxmail` MCP server (tool: read_email) with those account_id / folder / uid values \
to load the full body before responding."
            .into(),
    ]);
    if row.has_attachments {
        lines.extend([
            String::new(),
            "This email has attachments. If I ask about them, use the cxmail MCP's \
list_attachments / download_attachment."
                .into(),
        ]);
    }
    lines.extend([
        String::new(),
        "Please do NOT take write actions (send_email, delete, move, flag, archive, compose_draft) \
unless I explicitly ask for them."
            .into(),
    ]);
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_thread_environment_and_project() {
        let out = "{\"threadId\":\"mcp:1a92\"}\nCXMAIL_T3_ENV=118c3bea-db79\nCXMAIL_T3_PROJECT=/Users/cx/Projects/x\n";
        assert_eq!(
            parse_start_output(out),
            Some(Started {
                thread_id: "mcp:1a92".into(),
                environment_id: "118c3bea-db79".into(),
                project: "/Users/cx/Projects/x".into(),
            })
        );
        assert_eq!(parse_start_output("CXMAIL_T3_ENV=e\n"), None);
    }

    #[test]
    fn link_is_t3s_thread_route_and_refuses_odd_ids() {
        assert_eq!(thread_link("env-1", "mcp:t-1").as_deref(), Some("t3code://threads/env-1/mcp:t-1"));
        assert_eq!(thread_link("", "t-1"), None);
        assert_eq!(thread_link("env", "../x"), None);
        assert_eq!(thread_link("env", "a/b"), None);
        assert_eq!(thread_link("env", "a?b"), None);
    }

    #[test]
    fn home_relative_repos_travel_between_macs() {
        let home = Path::new("/Users/christopherrobinson");
        assert_eq!(portable_path("/Users/christopherrobinson/Projects/x", Some(home)), "~/Projects/x");
        assert_eq!(portable_path("/Volumes/cxb/x", Some(home)), "/Volumes/cxb/x");
        assert_eq!(portable_path("/Users/christopherrobinson", Some(home)), "/Users/christopherrobinson");
    }

    /// The script is the contract with T3's CLI, so run it against a fake `t3`.
    #[test]
    fn start_script_uses_the_running_version_and_expands_home_paths() {
        let root = std::env::temp_dir().join(format!("cxmail-t3-script-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let t3home = root.join(".t3");
        let bin = t3home.join("runtime/versions/0.1.7");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(t3home.join("userdata")).unwrap();
        std::fs::write(t3home.join("runtime/service-state.json"), "{\n  \"protocol\": 3,\n  \"activeVersion\": \"0.1.7\"\n}").unwrap();
        std::fs::write(t3home.join("userdata/environment-id"), "env-9\n").unwrap();
        let fake = bin.join("t3");
        std::fs::write(&fake, "#!/bin/sh\ncat > \"$T3CODE_HOME/prompt\"\necho \"$@\" > \"$T3CODE_HOME/args\"\necho '{\"threadId\":\"t-1\"}'\n").unwrap();
        std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();

        let mut cmd = start_command(None, "Mail: it's here", "~/Projects/x");
        cmd.env("T3CODE_HOME", &t3home).env("HOME", &root);
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(b"the prompt").unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        let started = parse_start_output(&String::from_utf8_lossy(&out.stdout)).unwrap();
        let project = format!("{}/Projects/x", root.display());
        assert_eq!(started, Started { thread_id: "t-1".into(), environment_id: "env-9".into(), project: project.clone() });
        assert_eq!(std::fs::read_to_string(t3home.join("prompt")).unwrap(), "the prompt");
        assert_eq!(
            std::fs::read_to_string(t3home.join("args")).unwrap().trim(),
            format!("thread start --json --title Mail: it's here {project} -")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ssh_form_quotes_every_argument() {
        let cmd = start_command(Some("mini"), "Mail: a 'b' $c", "");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(&args[..5], ["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "mini"]);
        assert!(args[5].ends_with(&format!(" sh {} ''", shell_quote("Mail: a 'b' $c"))));
    }
}
