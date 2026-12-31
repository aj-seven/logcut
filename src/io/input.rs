use anyhow::{Context, Result, bail};
use std::fs;
use std::io::{self, IsTerminal, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Instant;

#[derive(Debug)]
pub struct LoadedInput {
    pub content: String,
    pub source_label: String,
    pub command: Option<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u128>,
}

pub fn read_path_or_stdin(path: Option<&Path>) -> Result<LoadedInput> {
    match path {
        Some(p) if p != Path::new("-") => {
            let content = fs::read_to_string(p)
                .with_context(|| format!("reading log file `{}`", p.display()))?;
            Ok(LoadedInput {
                content,
                source_label: p.display().to_string(),
                command: None,
                exit_code: None,
                duration_ms: None,
            })
        }
        _ => {
            if io::stdin().is_terminal() && path.is_none() {
                bail!(
                    "no input provided on stdin or as a file path.\n\
                     Examples:\n  \
                       cargo test 2>&1 | logcut\n  \
                       logcut build.log --tui\n  \
                       logcut exec -- cargo test\n  \
                       logcut gh"
                );
            }
            let mut content = String::new();
            io::stdin()
                .read_to_string(&mut content)
                .context("reading log stream from stdin")?;
            Ok(LoadedInput {
                content,
                source_label: "stdin".into(),
                command: None,
                exit_code: None,
                duration_ms: None,
            })
        }
    }
}

/// Runs a command capturing stdout + stderr concurrently (deadlock-free for large outputs).
pub fn exec_command(cmd: &[String]) -> Result<LoadedInput> {
    let Some((prog, args)) = cmd.split_first() else {
        bail!("exec requires a command after `--`");
    };
    let display_cmd = cmd.join(" ");
    let started = Instant::now();

    let mut child = Command::new(prog)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to spawn command `{prog}`"))?;

    let mut stdout = child.stdout.take().context("missing stdout pipe")?;
    let mut stderr = child.stderr.take().context("missing stderr pipe")?;

    let out_handle = thread::spawn(move || -> io::Result<String> {
        let mut buf = Vec::new();
        stdout.read_to_end(&mut buf)?;
        Ok(String::from_utf8_lossy(&buf).into_owned())
    });
    let err_handle = thread::spawn(move || -> io::Result<String> {
        let mut buf = Vec::new();
        stderr.read_to_end(&mut buf)?;
        Ok(String::from_utf8_lossy(&buf).into_owned())
    });

    let status = child
        .wait()
        .with_context(|| format!("waiting for command `{prog}`"))?;
    let duration_ms = started.elapsed().as_millis();

    let stdout_text = out_handle
        .join()
        .map_err(|_| anyhow::anyhow!("stdout reader thread panicked"))??;
    let stderr_text = err_handle
        .join()
        .map_err(|_| anyhow::anyhow!("stderr reader thread panicked"))??;

    let mut combined = String::with_capacity(stdout_text.len() + stderr_text.len() + 1);
    combined.push_str(&stdout_text);
    if !stdout_text.is_empty() && !stdout_text.ends_with('\n') && !stderr_text.is_empty() {
        combined.push('\n');
    }
    combined.push_str(&stderr_text);

    Ok(LoadedInput {
        content: combined,
        source_label: format!("exec: {display_cmd}"),
        command: Some(display_cmd),
        exit_code: status.code(),
        duration_ms: Some(duration_ms),
    })
}

/// Fetches failed GitHub Actions logs via the `gh` CLI without adding network dependencies.
pub fn fetch_gh_failed_logs(run_id: Option<&str>, repo: Option<&str>) -> Result<LoadedInput> {
    let resolved_id = match run_id {
        Some(id) => id.trim().to_string(),
        None => {
            let mut list_cmd = Command::new("gh");
            list_cmd.args([
                "run",
                "list",
                "--status",
                "failure",
                "--limit",
                "1",
                "--json",
                "databaseId",
                "--jq",
                ".[0].databaseId",
            ]);
            if let Some(r) = repo {
                list_cmd.args(["-R", r]);
            }
            let out = list_cmd
                .output()
                .context("failed to run `gh` (is GitHub CLI installed and in PATH?)")?;
            if !out.status.success() {
                bail!(
                    "`gh run list` failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if id.is_empty() || id == "null" {
                bail!("no failed GitHub Actions runs found");
            }
            id
        }
    };

    let mut view_cmd = Command::new("gh");
    view_cmd.args(["run", "view", &resolved_id, "--log-failed"]);
    if let Some(r) = repo {
        view_cmd.args(["-R", r]);
    }
    let out = view_cmd
        .output()
        .with_context(|| format!("failed to fetch logs for run `{resolved_id}` via `gh`"))?;
    if !out.status.success() {
        bail!(
            "`gh run view {resolved_id} --log-failed` failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }

    let label = match repo {
        Some(r) => format!("gh:{r}#{resolved_id}"),
        None => format!("gh:#{resolved_id}"),
    };
    Ok(LoadedInput {
        content: String::from_utf8_lossy(&out.stdout).into_owned(),
        source_label: label,
        command: Some(format!("gh run view {resolved_id} --log-failed")),
        exit_code: None,
        duration_ms: None,
    })
}
